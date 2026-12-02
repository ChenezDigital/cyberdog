//! The places a user goes to most: Home, Desktop, Documents, Downloads, Pictures, Music, Videos, where this system
//! keeps them. The address bar's first arrow offers them.
//!
//! Windows names where each one is in `HKCU\…\Explorer\Shell Folders` (Desktop on OneDrive included); Linux in
//! `~/.config/user-dirs.dirs` (`XDG_DESKTOP_DIR="$HOME/Desktop"`); macOS keeps them under the home folder. A place
//! that does not exist is left out.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The places, read once: each one's English name (translated where shown) and folder, Home first.
pub fn quick(home: &Path) -> &'static [(&'static str, PathBuf)] {
    static PLACES: OnceLock<Vec<(&'static str, PathBuf)>> = OnceLock::new();
    PLACES.get_or_init(|| {
        let mut out = vec![("Home", home.to_path_buf())];
        out.extend(system(home).into_iter().filter(|(_, p)| p.is_dir()));
        out
    })
}

#[cfg(windows)]
fn system(home: &Path) -> Vec<(&'static str, PathBuf)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let read = std::process::Command::new("reg")
        .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders"])
        .stdin(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let text = read.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let value = |name: &str| {
        text.lines().find_map(|line| {
            let (key, rest) = line.trim().split_once("REG_SZ")?;
            (key.trim() == name).then(|| PathBuf::from(rest.trim()))
        })
    };
    // Each place by its value's name, else where Windows puts it by default.
    [
        ("Desktop", "Desktop", "Desktop"),
        ("Documents", "Personal", "Documents"),
        ("Downloads", "{374DE290-123F-4565-9164-39C4925E467B}", "Downloads"),
        ("Pictures", "My Pictures", "Pictures"),
        ("Music", "My Music", "Music"),
        ("Videos", "My Video", "Videos"),
    ]
    .into_iter()
    .map(|(label, value_name, default)| (label, value(value_name).unwrap_or_else(|| home.join(default))))
    .collect()
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn system(home: &Path) -> Vec<(&'static str, PathBuf)> {
    let text = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    xdg_places(&text, home)
}

#[cfg(target_os = "macos")]
fn system(home: &Path) -> Vec<(&'static str, PathBuf)> {
    [("Desktop", "Desktop"), ("Documents", "Documents"), ("Downloads", "Downloads"), ("Pictures", "Pictures"), ("Music", "Music"), ("Videos", "Movies")]
        .into_iter()
        .map(|(label, dir)| (label, home.join(dir)))
        .collect()
}

/// The places `user-dirs.dirs` names (`XDG_DESKTOP_DIR="$HOME/Desktop"`), each one's default where it names none.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn xdg_places(text: &str, home: &Path) -> Vec<(&'static str, PathBuf)> {
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let (k, v) = line.trim().split_once('=')?;
            (k.trim() == key).then(|| {
                let v = v.trim().trim_matches('"');
                match v.strip_prefix("$HOME") {
                    Some(rest) => home.join(rest.trim_start_matches('/')),
                    None => PathBuf::from(v),
                }
            })
        })
    };
    [
        ("Desktop", "XDG_DESKTOP_DIR", "Desktop"),
        ("Documents", "XDG_DOCUMENTS_DIR", "Documents"),
        ("Downloads", "XDG_DOWNLOAD_DIR", "Downloads"),
        ("Pictures", "XDG_PICTURES_DIR", "Pictures"),
        ("Music", "XDG_MUSIC_DIR", "Music"),
        ("Videos", "XDG_VIDEOS_DIR", "Videos"),
    ]
    .into_iter()
    // A place set to the home folder itself means "none" (XDG's way to switch one off).
    .filter_map(|(label, key, default)| {
        let path = value(key).unwrap_or_else(|| home.join(default));
        (path != home).then_some((label, path))
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_user_dirs() {
        let home = Path::new("/home/me");
        let text = "# comment\nXDG_DESKTOP_DIR=\"$HOME/Plocha\"\nXDG_DOWNLOAD_DIR=\"$HOME/Stiahnuté\"\nXDG_MUSIC_DIR=\"$HOME/\"\nXDG_VIDEOS_DIR=\"/media/films\"\n";
        let places = xdg_places(text, home);
        assert!(places.contains(&("Desktop", home.join("Plocha"))));
        assert!(places.contains(&("Downloads", home.join("Stiahnuté"))));
        assert!(places.contains(&("Documents", home.join("Documents"))), "a place not named keeps its default");
        assert!(places.contains(&("Videos", PathBuf::from("/media/films"))));
        assert!(!places.iter().any(|(l, _)| *l == "Music"), "set to home: switched off");
    }
}
