//! Getting rclone when it is missing: through winget on Windows, or as the official release zip from rclone.org,
//! checked against the SHA256 sum the release publishes beside it.
//!
//! The download is checked for integrity (the zip matches the release's `SHA256SUMS`), both fetched over HTTPS from
//! rclone.org. The PGP signature on `SHA256SUMS` is not checked.

use crate::Error;
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Where rclone publishes its releases.
pub const DOWNLOADS: &str = "https://downloads.rclone.org";

/// The largest zip accepted (a release is about 25 MB).
const MAX_ZIP: u64 = 256 * 1024 * 1024;

/// How far a download has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Reading the current version and its checksums.
    Checking,
    /// Bytes of the zip received, and its size when the server gave one.
    Downloading { done: u64, total: Option<u64> },
    /// Checking the sum and unpacking.
    Verifying,
}

/// The release name of this platform (`windows-amd64`), or `None` where rclone publishes no build.
pub fn platform() -> Option<String> {
    let os = match std::env::consts::OS {
        "windows" => "windows",
        "linux" => "linux",
        "macos" => "osx",
        "freebsd" => "freebsd",
        _ => return None,
    };
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        "x86" => "386",
        _ => return None,
    };
    Some(format!("{os}-{arch}"))
}

/// The executable's file name on this platform.
pub fn exe_name() -> &'static str {
    if cfg!(windows) { "rclone.exe" } else { "rclone" }
}

/// Downloads the current rclone release for this platform into `dir`, checks it against the release's SHA256SUMS
/// and unpacks the executable there. Returns the executable's path.
pub fn download(dir: &Path, progress: &mut dyn FnMut(Progress)) -> Result<PathBuf, Error> {
    let platform = platform().ok_or_else(|| Error::Install(format!("rclone has no build for {}", std::env::consts::OS)))?;
    progress(Progress::Checking);
    let version = get_text(&format!("{DOWNLOADS}/version.txt"))?;
    let tag = parse_version(&version).ok_or_else(|| Error::Install(format!("unexpected version file: {version:?}")))?;
    let zip_name = format!("rclone-{tag}-{platform}.zip");
    let sums = get_text(&format!("{DOWNLOADS}/{tag}/SHA256SUMS"))?;
    let expected = sum_for(&sums, &zip_name).ok_or_else(|| Error::Install(format!("{zip_name} is not in the release's SHA256SUMS")))?;

    let zip = get_bytes(&format!("{DOWNLOADS}/{tag}/{zip_name}"), progress)?;
    progress(Progress::Verifying);
    let actual = sha256_hex(&zip);
    if actual != expected {
        return Err(Error::Install(format!("checksum mismatch for {zip_name}: expected {expected}, got {actual}")));
    }
    unpack(&zip, dir)
}

/// The tag in rclone's `version.txt` (`rclone v1.76.0` → `v1.76.0`).
fn parse_version(text: &str) -> Option<String> {
    let tag = text.split_whitespace().nth(1)?;
    let ok = tag.starts_with('v') && tag[1..].split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    ok.then(|| tag.to_owned())
}

/// The lowercase hex SHA256 that `sums` (a `SHA256SUMS` file, signed or not) gives for `file`.
fn sum_for(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        let name = name.trim_start().trim_start_matches('*');
        (name == file && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then(|| hash.to_ascii_lowercase())
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Writes the zip's rclone executable to `dir` (through a temporary file, so a half-written one is never found).
fn unpack(zip: &[u8], dir: &Path) -> Result<PathBuf, Error> {
    let bad = |e: &dyn std::fmt::Display| Error::Install(format!("cannot unpack rclone: {e}"));
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).map_err(|e| bad(&e))?;
    let exe = exe_name();
    let index = (0..archive.len())
        .find(|&i| archive.name_for_index(i).is_some_and(|n| n.is_ok_and(|n| n.rsplit('/').next() == Some(exe))))
        .ok_or_else(|| bad(&format!("no {exe} in the zip")))?;
    let mut entry = archive.by_index(index).map_err(|e| bad(&e))?;
    std::fs::create_dir_all(dir).map_err(|e| bad(&e))?;
    let target = dir.join(exe);
    let partial = dir.join(format!("{exe}.part"));
    let mut out = std::fs::File::create(&partial).map_err(|e| bad(&e))?;
    std::io::copy(&mut entry, &mut out).map_err(|e| bad(&e))?;
    drop(out);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755)).map_err(|e| bad(&e))?;
    }
    std::fs::rename(&partial, &target).map_err(|e| bad(&e))?;
    Ok(target)
}

fn get_text(url: &str) -> Result<String, Error> {
    let mut resp = ureq::get(url).call().map_err(|e| Error::Install(format!("{url}: {e}")))?;
    resp.body_mut().read_to_string().map_err(|e| Error::Install(format!("{url}: {e}")))
}

fn get_bytes(url: &str, progress: &mut dyn FnMut(Progress)) -> Result<Vec<u8>, Error> {
    let fail = |e: &dyn std::fmt::Display| Error::Install(format!("{url}: {e}"));
    let mut resp = ureq::get(url).call().map_err(|e| fail(&e))?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if total.is_some_and(|t| t > MAX_ZIP) {
        return Err(fail(&"the file is larger than expected"));
    }
    let mut reader = resp.body_mut().as_reader();
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut chunk).map_err(|e| fail(&e))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
        if bytes.len() as u64 > MAX_ZIP {
            return Err(fail(&"the file is larger than expected"));
        }
        progress(Progress::Downloading { done: bytes.len() as u64, total });
    }
    Ok(bytes)
}

/// Whether winget (Windows Package Manager) can be run.
pub fn winget_available() -> bool {
    cfg!(windows) && quiet(Command::new("winget").arg("--version")).output().is_ok_and(|o| o.status.success())
}

/// winget's id of the rclone package.
pub const WINGET_ID: &str = "Rclone.Rclone";

/// Installs rclone's winget package for the current user, without prompts. Accepting the package and source
/// agreements is part of the call, so ask the user before making it.
pub fn install_with_winget() -> Result<(), Error> {
    winget(&["install", "--accept-package-agreements", "--accept-source-agreements"])
}

/// Upgrades the winget package to the current release (an rclone already current is no error).
pub fn upgrade_with_winget() -> Result<(), Error> {
    match winget(&["upgrade", "--accept-package-agreements", "--accept-source-agreements"]) {
        // winget exits with an error when there is nothing newer.
        Err(Error::Install(m)) if m.contains("No available upgrade") || m.contains("No newer package") => Ok(()),
        other => other,
    }
}

/// Removes the winget package.
pub fn uninstall_with_winget() -> Result<(), Error> {
    winget(&["uninstall"])
}

/// Whether `binary` is the copy winget installed (its link or the package folder).
pub fn is_winget_copy(binary: &Path) -> bool {
    let text = binary.to_string_lossy().to_ascii_lowercase().replace('/', "\\");
    text.contains("\\microsoft\\winget\\links\\") || text.contains("\\microsoft\\winget\\packages\\rclone.rclone")
}

/// Runs `winget <verb> --id Rclone.Rclone …` silently; the error carries winget's last line.
fn winget(args: &[&str]) -> Result<(), Error> {
    let (verb, rest) = args.split_first().ok_or_else(|| Error::Install("no winget command".into()))?;
    let out = quiet(Command::new("winget").arg(verb).args(["--id", WINGET_ID, "--exact", "--source", "winget", "--silent", "--disable-interactivity"]).args(rest))
        .output()
        .map_err(|e| Error::Install(format!("cannot run winget: {e}")))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let last = text.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("");
    Err(Error::Install(format!("winget {verb} failed ({}): {last}", out.status)))
}

/// A console program run with no console window of its own on Windows.
fn quiet(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("rclone v1.76.0\n").as_deref(), Some("v1.76.0"));
        assert_eq!(parse_version("rclone 1.76.0"), None);
        assert_eq!(parse_version("rclone v1.76.0/../x"), None);
        assert_eq!(parse_version(""), None);
    }

    #[test]
    fn sums_from_a_signed_file() {
        let sums = "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA1\n\n\
                    B00F00B3266C3764413AFE599D3EC316F6F43B3E0EA8A0BC1D186D2133E46DF7  rclone-v1.76.0-linux-amd64.zip\n\
                    8b4fd2737ade4e70c057ef4a49deb7cffe94b0fb9d7587c189d149823f21a1dc  rclone-v1.76.0-windows-amd64.zip\n";
        assert_eq!(
            sum_for(sums, "rclone-v1.76.0-windows-amd64.zip").as_deref(),
            Some("8b4fd2737ade4e70c057ef4a49deb7cffe94b0fb9d7587c189d149823f21a1dc")
        );
        assert_eq!(
            sum_for(sums, "rclone-v1.76.0-linux-amd64.zip").as_deref(),
            Some("b00f00b3266c3764413afe599d3ec316f6f43b3e0ea8a0bc1d186d2133e46df7")
        );
        assert_eq!(sum_for(sums, "rclone-v1.76.0-windows-amd64.zip.sig"), None);
        assert_eq!(sum_for(sums, "rclone-v1.76.0-osx-arm64.zip"), None);
    }

    #[test]
    fn winget_copies() {
        assert!(is_winget_copy(Path::new(r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links\rclone.exe")));
        assert!(is_winget_copy(Path::new(
            r"C:\Users\me\AppData\Local\Microsoft\WinGet\Packages\Rclone.Rclone_Microsoft.Winget.Source_8wekyb3d8bbwe\rclone-v1.76.0-windows-amd64\rclone.exe"
        )));
        assert!(!is_winget_copy(Path::new(r"C:\Users\me\AppData\Roaming\cyberdog\rclone\rclone.exe")));
    }

    #[test]
    fn sha256_of_known_input() {
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn unpacks_the_executable_from_a_release_layout() {
        use std::io::Write;
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            w.start_file("rclone-v1.0.0-x/README.txt", opts).unwrap();
            w.write_all(b"readme").unwrap();
            w.start_file(format!("rclone-v1.0.0-x/{}", exe_name()), opts).unwrap();
            w.write_all(b"binary").unwrap();
            w.finish().unwrap();
        }
        let dir = std::env::temp_dir().join(format!("cyberdog-unpack-{}", std::process::id()));
        let path = unpack(buf.get_ref(), &dir).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"binary");
        assert!(!dir.join(format!("{}.part", exe_name())).exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
