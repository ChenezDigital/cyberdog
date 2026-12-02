//! The local disks the local tab's drive picker offers: every drive letter on Windows; the root, the home folder and
//! mounted volumes elsewhere.

use cyberdog_rclone::Location;
use std::path::{Path, PathBuf};

/// One entry of the drive picker.
#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    /// What the picker shows: `C:`, `/`, `Home`, `USB stick`.
    pub label: String,
    /// The drive's top folder.
    pub root: Location,
}

impl Drive {
    /// The picker's value for this drive: its root as rclone writes it.
    pub fn key(&self) -> String {
        self.root.display()
    }
}

/// The local disks there are now, in picker order.
pub fn local(home: &Path) -> Vec<Drive> {
    if cfg!(windows) {
        // A letter whose root answers is a drive; an empty card reader or DVD drive answers no and is left out.
        (b'A'..=b'Z')
            .map(|letter| format!("{}:\\", letter as char))
            .filter(|root| Path::new(root).metadata().is_ok())
            .map(|root| Drive { label: root.trim_end_matches('\\').to_string(), root: Location::local(Path::new(&root)) })
            .collect()
    } else {
        let mut drives = vec![Drive { label: "/".into(), root: Location::local(Path::new("/")) }];
        if home != Path::new("/") {
            drives.push(Drive { label: "Home".into(), root: Location::local(home) });
        }
        let user = home.file_name().map(PathBuf::from).unwrap_or_default();
        let mounts = [PathBuf::from("/media").join(&user), PathBuf::from("/run/media").join(&user), PathBuf::from("/Volumes"), PathBuf::from("/mnt")];
        for dir in mounts {
            let Ok(read) = std::fs::read_dir(&dir) else { continue };
            let mut found: Vec<PathBuf> = read.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            found.sort();
            for path in found {
                let label = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                drives.push(Drive { label, root: Location::local(&path) });
            }
        }
        drives
    }
}

/// The Linux distributions of WSL (Windows only), as `\\wsl.localhost\<name>` shares: `wsl.exe --list --quiet` names
/// them, Docker Desktop's included. None where WSL is missing or lists nothing. Runs a program, so call it off the UI
/// thread.
pub fn wsl() -> Vec<Drive> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut cmd = std::process::Command::new("wsl.exe");
    cmd.args(["--list", "--quiet"]).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(out) if out.status.success() => distros(&out.stdout)
            .into_iter()
            .map(|name| Drive { label: format!("{name} (WSL)"), root: Location::local(Path::new(&format!(r"\\wsl.localhost\{name}"))) })
            .collect(),
        _ => Vec::new(),
    }
}

/// The drive picker's entries: the local drives, then the WSL distributions.
pub fn with_wsl(mut drives: Vec<Drive>, wsl: &[Drive]) -> Vec<Drive> {
    drives.extend(wsl.iter().cloned());
    drives
}

/// The distribution names in `wsl.exe --list --quiet`'s output: UTF-16 text, one name a line.
fn distros(out: &[u8]) -> Vec<String> {
    let utf16: Vec<u16> = out.as_chunks::<2>().0.iter().map(|&b| u16::from_le_bytes(b)).collect();
    let text = String::from_utf16_lossy(&utf16);
    text.lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}' || c == '\0'))
        .filter(|name| !name.is_empty() && !name.contains(['\\', '/', ':']))
        .map(str::to_string)
        .collect()
}

/// The drive `at` is on: the one whose root is the longest folder prefix of `at`.
pub fn of<'a>(drives: &'a [Drive], at: &Location) -> Option<&'a Drive> {
    let shown = at.display();
    drives.iter().filter(|d| is_inside(&shown, &d.key())).max_by_key(|d| d.key().len())
}

/// Whether `path` is `root` or a folder inside it, both as rclone writes local paths. Drive letters compare
/// case-insensitively.
fn is_inside(path: &str, root: &str) -> bool {
    let (path, root) = if cfg!(windows) { (path.to_ascii_lowercase(), root.to_ascii_lowercase()) } else { (path.to_owned(), root.to_owned()) };
    let root = root.trim_end_matches(['/', '\\']);
    path == root || path.strip_prefix(root).is_some_and(|rest| rest.starts_with(['/', '\\'])) || root.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(label: &str, root: &str) -> Drive {
        Drive { label: label.into(), root: Location::local(Path::new(root)) }
    }

    #[test]
    fn the_longest_root_wins() {
        let drives = [drive("/", "/"), drive("Home", "/home/me"), drive("Stick", "/home/me-stick")];
        let at = |p: &str| Location::local(Path::new(p));
        assert_eq!(of(&drives, &at("/home/me/docs")).map(|d| d.label.as_str()), Some("Home"));
        assert_eq!(of(&drives, &at("/home/me")).map(|d| d.label.as_str()), Some("Home"));
        assert_eq!(of(&drives, &at("/home/me-stick/a")).map(|d| d.label.as_str()), Some("Stick"));
        assert_eq!(of(&drives, &at("/etc")).map(|d| d.label.as_str()), Some("/"));
    }

    #[test]
    fn wsl_list_output() {
        let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
        assert_eq!(distros(&utf16("Ubuntu\r\ndocker-desktop\r\n\r\n")), vec!["Ubuntu", "docker-desktop"]);
        assert_eq!(distros(&utf16("\u{feff}Ubuntu-24.04\r\n")), vec!["Ubuntu-24.04"]);
        assert!(distros(&[]).is_empty());
    }

    /// The WSL distributions follow the local drives in the picker, and a path in one is on it.
    #[test]
    fn wsl_drives_follow_the_local_ones() {
        let ubuntu = Drive { label: "Ubuntu (WSL)".into(), root: Location::new(r"\\wsl.localhost\Ubuntu\", "") };
        let all = with_wsl(vec![drive("C:", "/c"), drive("D:", "/d")], std::slice::from_ref(&ubuntu));
        assert_eq!(all.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(), vec!["C:", "D:", "Ubuntu (WSL)"]);
        assert_eq!(with_wsl(vec![drive("C:", "/c")], &[]).len(), 1);
        assert_eq!(of(&all, &Location::new(r"\\wsl.localhost\Ubuntu\", "home/me")).map(|d| d.label.as_str()), Some("Ubuntu (WSL)"));
    }

    #[cfg(windows)]
    #[test]
    fn a_wsl_share_is_its_own_drive() {
        let drives = [drive("C:", r"C:\"), Drive { label: "Ubuntu (WSL)".into(), root: Location::local(Path::new(r"\\wsl.localhost\Ubuntu")) }];
        let home = Location::local(Path::new(r"\\wsl.localhost\Ubuntu\home\me"));
        assert_eq!(of(&drives, &home).map(|d| d.label.as_str()), Some("Ubuntu (WSL)"));
    }

    #[cfg(windows)]
    #[test]
    fn drive_letters() {
        let drives = [drive("C:", r"C:\"), drive("D:", r"D:\")];
        assert_eq!(of(&drives, &Location::local(Path::new(r"d:\Games\x"))).map(|d| d.label.as_str()), Some("D:"));
        assert_eq!(of(&drives, &Location::local(Path::new(r"C:\"))).map(|d| d.label.as_str()), Some("C:"));
        assert!(local(Path::new(r"C:\")).iter().any(|d| d.label == "C:"));
    }
}
