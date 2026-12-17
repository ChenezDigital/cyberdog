//! Updates from the GitHub releases of `REPO`: a check in the background when Cyberdog starts, and the install of a
//! release in place of the running copy.
//!
//! The same scheme as gg's `self-update`: a release `vX.Y.Z` carries `cyberdog-<target>.tar.gz` (`.zip` on Windows)
//! and its `.sha256`; the archive is checked against the sum, unpacked with the system `tar` (Windows 10 and later
//! ship one that reads `.zip`), the new binary must report the expected version, and it then replaces the running
//! one atomically. Downloads go through ureq (rustls), which Cyberdog already uses to fetch rclone.

use sha2::{Digest, Sha256};
use std::fmt;
use std::fs;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const REPO: &str = "ChenezDigital/cyberdog";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// The largest archive accepted.
const MAX_ARCHIVE: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u64, pub u64, pub u64);

impl Version {
    /// `1.2.3` or `v1.2.3`. Pre-releases and build metadata are rejected.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let mut parts = s.strip_prefix('v').unwrap_or(s).split('.').map(|p| if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) { None } else { p.parse().ok() });
        let v = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(v)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// Whether `latest` should replace `current` (a pre-release such as `0.2.0-rc.1` is older than `0.2.0`).
pub fn is_newer(latest: Version, current: &str) -> bool {
    let (base, pre) = current.split_once('-').unwrap_or((current, ""));
    match Version::parse(base) {
        Some(cur) => latest > cur || (latest == cur && !pre.is_empty()),
        None => false,
    }
}

/// A published release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    /// The release's page, with its notes.
    pub page: String,
}

/// The release in a GitHub "latest release" API response.
pub fn release_from_json(json: &str) -> Result<Release, String> {
    let value: serde_json::Value = serde_json::from_str(json).map_err(|_| "unexpected response from the GitHub API".to_string())?;
    let tag = value.get("tag_name").and_then(|t| t.as_str()).ok_or("unexpected response from the GitHub API")?;
    let version = Version::parse(tag).ok_or_else(|| format!("unexpected release tag “{tag}”"))?;
    let page = value.get("html_url").and_then(|t| t.as_str()).map_or_else(|| format!("https://github.com/{REPO}/releases/tag/{tag}"), str::to_string);
    Ok(Release { tag: tag.to_string(), version, page })
}

fn user_agent() -> String {
    format!("cyberdog/{CURRENT}")
}

/// The newest published release (the endpoint never returns a pre-release).
pub fn latest() -> Result<Release, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let mut resp = ureq::get(&url).header("Accept", "application/vnd.github+json").header("User-Agent", &user_agent()).call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => format!("no release of {REPO} has been published yet"),
        ureq::Error::StatusCode(403 | 429) => "GitHub API rate limit reached; try again later".to_string(),
        e => format!("cannot reach GitHub: {e}"),
    })?;
    let body = resp.body_mut().read_to_string().map_err(|e| format!("cannot read GitHub's answer: {e}"))?;
    release_from_json(&body)
}

/// The release archive target for this build, if one is published.
pub fn target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        ("windows", "aarch64") => Some("aarch64-pc-windows-msvc"),
        _ => None,
    }
}

/// Release archive name: `.zip` for Windows, `.tar.gz` elsewhere.
pub fn archive_name(target: &str) -> String {
    let ext = if target.contains("-windows-") { "zip" } else { "tar.gz" };
    format!("cyberdog-{target}.{ext}")
}

/// The tool that owns a copy of Cyberdog, which updates it in Cyberdog's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Cargo,
    Homebrew,
    Nix,
    Flatpak,
    /// A distribution's package (the AUR's cyberdog-bin, a .deb or .rpm): its files are the package manager's.
    System,
    /// A `cargo build` in a checkout.
    Build,
}

fn owner(exe: &Path) -> Option<Owner> {
    let s = exe.to_string_lossy().replace('\\', "/");
    if s.contains("/.cargo/bin/") {
        Some(Owner::Cargo)
    } else if s.contains("/Cellar/") || s.contains("/linuxbrew/") || s.contains("/homebrew/") {
        Some(Owner::Homebrew)
    } else if s.contains("/nix/store/") {
        Some(Owner::Nix)
    } else if s.starts_with("/app/") || std::env::var_os("FLATPAK_ID").is_some() {
        Some(Owner::Flatpak)
    } else if s.starts_with("/usr/bin/") || s.starts_with("/usr/lib/") {
        Some(Owner::System)
    } else if is_cargo_build_dir(exe) {
        Some(Owner::Build)
    } else {
        None
    }
}

fn cargo_install() -> String {
    format!("cargo install --locked --force --git https://github.com/{REPO} cyberdog")
}

/// For copies that another tool owns, how to update them instead (Cyberdog does not replace them).
pub fn managed_by(exe: &Path) -> Option<String> {
    Some(match owner(exe)? {
        Owner::Cargo => cargo_install(),
        Owner::Homebrew => "brew upgrade cyberdog".into(),
        Owner::Nix => "your Nix configuration".into(),
        // A bundle from the releases page has no repository for `flatpak update` to read.
        Owner::Flatpak => "flatpak install --user cyberdog-<arch>.flatpak from the releases page (or flatpak update, for one from a repository)".into(),
        Owner::System => "your system's package manager (for example: pacman -Syu, apt upgrade, dnf upgrade)".into(),
        Owner::Build => "git pull && cargo build (development build)".into(),
    })
}

/// The command that updates a copy another tool owns to `release`, for the user to copy into a terminal; `None` when
/// there is no one command (a distribution's package, Nix, a development build) or Cyberdog updates the copy itself.
pub fn update_command(exe: &Path, release: &Release) -> Option<String> {
    match owner(exe)? {
        Owner::Cargo => Some(cargo_install()),
        Owner::Homebrew => Some("brew upgrade cyberdog".into()),
        Owner::Flatpak => {
            let user = fs::read_to_string("/.flatpak-info").map_or(true, |info| flatpak_user_install(&info));
            Some(flatpak_command(release, std::env::consts::ARCH, user))
        }
        Owner::Nix | Owner::System | Owner::Build => None,
    }
}

/// Downloads `release`'s Flatpak bundle for `arch` and installs it over the installed one, in the user's installation
/// when `user`, else the system's. `--reinstall` replaces the copy a bundle installed, which has no repository to
/// update from; the app's data in ~/.var/app stays.
fn flatpak_command(release: &Release, arch: &str, user: bool) -> String {
    let file = format!("cyberdog-{arch}.flatpak");
    let scope = if user { "--user" } else { "--system" };
    format!("curl -fLo /tmp/{file} https://github.com/{REPO}/releases/download/{}/{file} && flatpak install {scope} --reinstall -y /tmp/{file}", release.tag)
}

/// Whether the Flatpak described by `info` (the sandbox's /.flatpak-info) is in a user's installation: its files are
/// under ~/.local/share/flatpak, where a system installation's are under /var/lib/flatpak.
fn flatpak_user_install(info: &str) -> bool {
    info.lines().find_map(|l| l.strip_prefix("app-path=")).is_none_or(|path| path.contains("/.local/share/flatpak/"))
}

/// `…/target/{debug,release}/cyberdog` or `…/target/<triple>/{debug,release}/cyberdog`.
fn is_cargo_build_dir(exe: &Path) -> bool {
    let mut dirs = exe.ancestors().skip(1).filter_map(|p| p.file_name()?.to_str());
    if !matches!(dirs.next(), Some("debug" | "release")) {
        return false;
    }
    dirs.take(2).any(|d| d == "target")
}

/// The running executable, links resolved.
pub fn current_exe() -> Result<PathBuf, String> {
    std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot locate the Cyberdog program: {e}"))
}

/// How far an update has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Downloading { done: u64, total: Option<u64> },
    Verifying,
}

/// Downloads `release` for this platform, checks it and puts it in place of the running copy, which keeps running
/// until it is restarted. Returns the path of the installed program.
pub fn install(release: &Release, progress: &mut dyn FnMut(Progress)) -> Result<PathBuf, String> {
    remove_leftover();
    let exe = current_exe()?;
    if let Some(how) = managed_by(&exe) {
        return Err(format!("this copy of Cyberdog is managed elsewhere; update it with: {how}"));
    }
    let target = target().ok_or("there is no prebuilt Cyberdog for this platform")?;
    let dir = TempDir::new()?;
    let base = format!("https://github.com/{REPO}/releases/download/{}", release.tag);
    let archive = archive_name(target);
    for name in [archive.clone(), format!("{archive}.sha256")] {
        let bytes = get_bytes(&format!("{base}/{name}"), progress)?;
        fs::write(dir.0.join(&name), bytes).map_err(|e| format!("saving {name}: {e}"))?;
    }
    progress(Progress::Verifying);
    install_archive(&dir.0, target, &exe, release.version)?;
    Ok(exe)
}

fn get_bytes(url: &str, progress: &mut dyn FnMut(Progress)) -> Result<Vec<u8>, String> {
    let fail = |e: &dyn fmt::Display| format!("downloading {url} failed: {e}");
    let mut resp = ureq::get(url).header("User-Agent", &user_agent()).call().map_err(|e| fail(&e))?;
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok());
    if total.is_some_and(|t| t > MAX_ARCHIVE) {
        return Err(fail(&"the file is larger than expected"));
    }
    let mut reader = resp.body_mut().with_config().limit(MAX_ARCHIVE).reader();
    let mut bytes = Vec::with_capacity(total.unwrap_or(0) as usize);
    let mut chunk = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut chunk).map_err(|e| fail(&e))?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&chunk[..n]);
        progress(Progress::Downloading { done: bytes.len() as u64, total });
    }
    Ok(bytes)
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        let p = std::env::temp_dir().join(format!("cyberdog-update-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).map_err(|e| format!("creating {}: {e}", p.display()))?;
        Ok(TempDir(p))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_in(dir: &Path, program: &std::ffi::OsStr, args: &[&str]) -> std::io::Result<bool> {
    Command::new(program).args(args).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::null()).status().map(|s| s.success())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `file` matches the first field of a `sha256sum`-style line in `sums`.
fn checksum_ok(file: &Path, sums: &Path) -> Result<bool, String> {
    let expected = fs::read_to_string(sums).map_err(|e| format!("reading {}: {e}", sums.display()))?;
    let expected = expected.split_whitespace().next().unwrap_or_default();
    let data = fs::read(file).map_err(|e| format!("reading {}: {e}", file.display()))?;
    Ok(expected.eq_ignore_ascii_case(&sha256_hex(&data)))
}

/// The system `tar`. On Windows that is `%SystemRoot%\System32\tar.exe` (bsdtar, which reads `.zip`), not a GNU tar
/// that Git for Windows or MSYS may put first on `PATH`.
fn tar() -> std::ffi::OsString {
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        let tar = Path::new(&root).join("System32").join("tar.exe");
        if tar.is_file() {
            return tar.into_os_string();
        }
    }
    "tar".into()
}

/// What `cyberdog --version` prints.
pub fn version_line() -> String {
    format!("cyberdog {CURRENT}")
}

/// Verifies the release archive in `dir` against its `.sha256`, unpacks it, checks that the new binary reports
/// version `expect`, then atomically replaces `exe`.
pub fn install_archive(dir: &Path, target: &str, exe: &Path, expect: Version) -> Result<(), String> {
    let archive = archive_name(target);
    if !checksum_ok(&dir.join(&archive), &dir.join(format!("{archive}.sha256")))? {
        return Err(format!("checksum mismatch for {archive}; nothing was changed"));
    }
    if !run_in(dir, &tar(), &["-xf", &archive]).map_err(|e| format!("running tar: {e}"))? {
        return Err(format!("could not unpack {archive}"));
    }
    let new = dir.join(format!("cyberdog-{target}")).join(format!("cyberdog{}", std::env::consts::EXE_SUFFIX));
    let out = Command::new(&new).arg("--version").stdin(Stdio::null()).output().map_err(|e| format!("running {}: {e}", new.display()))?;
    let reported = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if reported != format!("cyberdog {expect}") {
        return Err(format!("the downloaded program reports “{reported}”, expected “cyberdog {expect}”; nothing was changed"));
    }
    // Staged next to the old binary, so the final rename stays on one file system and is atomic.
    let staged = exe.with_file_name(format!(".cyberdog-update-{}", std::process::id()));
    let result = (|| {
        fs::copy(&new, &staged)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        }
        replace_exe(&staged, exe)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&staged);
        if e.kind() == ErrorKind::PermissionDenied {
            return Err(format!("no permission to replace {}; reinstall Cyberdog to a folder you own", exe.display()));
        }
        return Err(format!("replacing {}: {e}", exe.display()));
    }
    Ok(())
}

#[cfg(not(windows))]
fn replace_exe(staged: &Path, exe: &Path) -> std::io::Result<()> {
    fs::rename(staged, exe)
}

/// Windows cannot overwrite a running executable but can rename it, so the old one is moved aside to
/// `cyberdog.exe.old` (removed by `remove_leftover` on the next start) and the new one renamed into place.
#[cfg(windows)]
fn replace_exe(staged: &Path, exe: &Path) -> std::io::Result<()> {
    let old = old_exe_path(exe);
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old)?;
    if let Err(e) = fs::rename(staged, exe) {
        let _ = fs::rename(&old, exe);
        return Err(e);
    }
    let _ = fs::remove_file(&old);
    Ok(())
}

#[cfg(windows)]
fn old_exe_path(exe: &Path) -> PathBuf {
    let mut old = exe.as_os_str().to_owned();
    old.push(".old");
    old.into()
}

/// Deletes the program a previous update moved aside on Windows (it was still running then).
pub fn remove_leftover() {
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(old_exe_path(&exe));
    }
}

/// Whether the check at start-up may run: not in CI, and not when `CYBERDOG_NO_UPDATE_CHECK` is set.
pub fn startup_check_allowed() -> bool {
    std::env::var_os("CYBERDOG_NO_UPDATE_CHECK").is_none_or(|v| v.is_empty() || v == "0") && std::env::var_os("CI").is_none()
}

/// Starts `exe`, the newly installed copy, so the running one can close.
pub fn relaunch(exe: &Path) -> std::io::Result<()> {
    Command::new(exe).stdin(Stdio::null()).spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(Version::parse("v1.2.3"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("0.10.0"), Some(Version(0, 10, 0)));
        for bad in ["1.2", "1.2.3.4", "v1.2.3-rc.1", "1..3", "x.y.z", "", "+1.2.3"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version(0, 10, 0) > Version(0, 9, 9));
        assert!(is_newer(Version(0, 2, 0), "0.1.9"));
        assert!(!is_newer(Version(0, 2, 0), "0.2.0"));
        assert!(!is_newer(Version(0, 1, 0), "0.2.0"));
        assert!(is_newer(Version(0, 2, 0), "0.2.0-rc.1"));
    }

    #[test]
    fn release_json() {
        let json = r#"{"url":"x","tag_name" : "v0.3.1","html_url":"https://github.com/ChenezDigital/cyberdog/releases/tag/v0.3.1"}"#;
        let r = release_from_json(json).unwrap();
        assert_eq!((r.tag.as_str(), r.version), ("v0.3.1", Version(0, 3, 1)));
        assert!(r.page.ends_with("/v0.3.1"));
        assert!(release_from_json(r#"{"message":"Not Found"}"#).is_err());
        assert!(release_from_json(r#"{"tag_name": 1}"#).is_err());
        assert!(release_from_json(r#"{"tag_name": "nightly"}"#).is_err());
    }

    #[test]
    fn copied_update_commands() {
        let release = Release { tag: "v0.1.1".into(), version: Version(0, 1, 1), page: String::new() };
        assert_eq!(
            flatpak_command(&release, "x86_64", true),
            "curl -fLo /tmp/cyberdog-x86_64.flatpak https://github.com/ChenezDigital/cyberdog/releases/download/v0.1.1/cyberdog-x86_64.flatpak \
             && flatpak install --user --reinstall -y /tmp/cyberdog-x86_64.flatpak"
        );
        assert!(flatpak_command(&release, "aarch64", false).ends_with("flatpak install --system --reinstall -y /tmp/cyberdog-aarch64.flatpak"));
        let info = |path: &str| format!("[Application]\nname=io.github.ChenezDigital.Cyberdog\n\n[Instance]\napp-path={path}/app/io.github.ChenezDigital.Cyberdog/x86_64/master/0c8b/files\n");
        assert!(flatpak_user_install(&info("/home/a/.local/share/flatpak")));
        assert!(!flatpak_user_install(&info("/var/lib/flatpak")));
        assert!(update_command(Path::new("/home/a/.cargo/bin/cyberdog"), &release).unwrap().starts_with("cargo install"));
        assert_eq!(update_command(Path::new("/usr/bin/cyberdog"), &release), None);
        assert_eq!(update_command(Path::new("/home/a/.local/bin/cyberdog"), &release), None);
    }

    #[test]
    fn managed_installs() {
        assert!(managed_by(Path::new("/home/a/.cargo/bin/cyberdog")).unwrap().contains("cargo install"));
        assert!(managed_by(Path::new("/home/linuxbrew/.linuxbrew/Cellar/cyberdog/0.1.0/bin/cyberdog")).is_some());
        assert!(managed_by(Path::new("/src/cyberdog/target/release/cyberdog")).is_some());
        assert!(managed_by(Path::new("/src/cyberdog/target/x86_64-unknown-linux-gnu/debug/cyberdog")).is_some());
        assert!(managed_by(Path::new("/usr/bin/cyberdog")).unwrap().contains("package manager"));
        assert_eq!(managed_by(Path::new("/opt/release/bin/cyberdog")), None);
        assert_eq!(managed_by(Path::new("/home/a/.local/bin/cyberdog")), None);
        assert!(managed_by(Path::new(r"C:\Users\a\.cargo\bin\cyberdog.exe")).is_some());
        assert_eq!(managed_by(Path::new(r"C:\Users\a\AppData\Local\Programs\Cyberdog\cyberdog.exe")), None);
    }

    #[test]
    fn archives_and_checksums() {
        assert_eq!(archive_name("x86_64-pc-windows-msvc"), "cyberdog-x86_64-pc-windows-msvc.zip");
        assert_eq!(archive_name("aarch64-apple-darwin"), "cyberdog-aarch64-apple-darwin.tar.gz");
        if let Some(t) = target() {
            assert_eq!(archive_name(t).ends_with(".zip"), cfg!(windows));
        }
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let dir = std::env::temp_dir().join(format!("cyberdog-sum-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (file, sums) = (dir.join("a.zip"), dir.join("a.zip.sha256"));
        fs::write(&file, b"abc").unwrap();
        fs::write(&sums, "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD *a.zip\r\n").unwrap();
        assert!(checksum_ok(&file, &sums).unwrap());
        fs::write(&file, b"abd").unwrap();
        assert!(!checksum_ok(&file, &sums).unwrap());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn installs_only_verified_archives() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = std::env::temp_dir().join(format!("cyberdog-install-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let target = "test-target";
        let make_release = |version: &str| {
            let dl = tmp.join(format!("dl-{version}"));
            let pkg = dl.join(format!("cyberdog-{target}"));
            let _ = fs::remove_dir_all(&dl);
            fs::create_dir_all(&pkg).unwrap();
            let bin = pkg.join("cyberdog");
            fs::write(&bin, format!("#!/bin/sh\necho 'cyberdog {version}'\n")).unwrap();
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
            let archive = format!("cyberdog-{target}.tar.gz");
            assert!(run_in(&dl, "tar".as_ref(), &["-czf", &archive, &format!("cyberdog-{target}")]).unwrap());
            fs::remove_dir_all(&pkg).unwrap();
            let sum = sha256_hex(&fs::read(dl.join(&archive)).unwrap());
            fs::write(dl.join(format!("{archive}.sha256")), format!("{sum}  {archive}\n")).unwrap();
            dl
        };
        let bin_dir = tmp.join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let exe = bin_dir.join("cyberdog");
        fs::write(&exe, "old").unwrap();

        // Wrong version inside the archive.
        let dl = make_release("9.9.8");
        let err = install_archive(&dl, target, &exe, Version(9, 9, 9)).unwrap_err();
        assert!(err.contains("expected “cyberdog 9.9.9”"), "{err}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");

        // Tampered archive.
        let dl = make_release("9.9.9");
        let archive = dl.join(format!("cyberdog-{target}.tar.gz"));
        let mut bytes = fs::read(&archive).unwrap();
        bytes.push(0);
        fs::write(&archive, &bytes).unwrap();
        let err = install_archive(&dl, target, &exe, Version(9, 9, 9)).unwrap_err();
        assert!(err.contains("checksum mismatch"), "{err}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");

        // Good archive.
        let dl = make_release("9.9.9");
        install_archive(&dl, target, &exe, Version(9, 9, 9)).unwrap();
        assert!(fs::read_to_string(&exe).unwrap().contains("cyberdog 9.9.9"));
        assert_eq!(fs::metadata(&exe).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read_dir(&bin_dir).unwrap().count(), 1, "no staging file left behind");
        let _ = fs::remove_dir_all(&tmp);
    }
}
