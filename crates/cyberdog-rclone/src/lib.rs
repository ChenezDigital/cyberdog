//! The rclone back end of Cyberdog.
//!
//! [`Daemon`] starts `rclone rcd` bound to a random localhost port with a random password, and [`Rc`] calls its
//! remote-control API (<https://rclone.org/rc/>). Everything is blocking: call it from a background thread.

#![forbid(unsafe_code)]

pub mod authorize;
mod b64;
mod daemon;
mod error;
pub mod filen;
pub mod install;
mod rc;
mod types;

pub use daemon::{Daemon, find_rclone};
pub use error::Error;
pub use rc::{Rc, Secret};
pub use types::*;

/// An rclone file system string and a path inside it: `("gdrive:", "photos/2024")`, `("/", "home/me")`; with
/// `inner`, a folder inside the archive file at that path: `("/", "home/me/a.zip")` inside `"docs"`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Location {
    /// The rclone fs: `name:` for a configured remote, `/` (or `C:\` on Windows) for the local disk.
    pub fs: String,
    /// Path inside `fs`, without a leading slash; empty for its root.
    pub path: String,
    /// The path inside the archive file at `path`, without slashes at its ends, empty for the archive's root;
    /// `None` for a plain file or folder. rclone never sees such a location: the app reads and writes the archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner: Option<String>,
}

impl Location {
    pub fn new(fs: impl Into<String>, path: impl Into<String>) -> Self {
        Self { fs: fs.into(), path: path.into().trim_matches('/').to_owned(), inner: None }
    }

    /// The root of the archive file `file`, opened as a folder.
    pub fn archive_root(file: &Location) -> Self {
        Self { inner: Some(String::new()), ..file.archive_file() }
    }

    /// Whether this is a place inside an archive.
    pub fn is_archive(&self) -> bool {
        self.inner.is_some()
    }

    /// The archive file this lies inside, or this location itself when it is not inside one.
    pub fn archive_file(&self) -> Location {
        Location { fs: self.fs.clone(), path: self.path.clone(), inner: None }
    }

    /// Whether the archive file, or the place itself when not in an archive, is on this computer.
    pub fn outer_is_local(&self) -> bool {
        self.archive_file().is_local()
    }

    /// The local disk at an absolute path. On Windows a drive (`C:\Users\me`) and a network share
    /// (`\\wsl.localhost\Ubuntu\home`, `\\server\share\docs`) are each the root (`C:\`, `\\wsl.localhost\Ubuntu\`) and a
    /// path in it.
    pub fn local(abs: &std::path::Path) -> Self {
        let s = abs.to_string_lossy();
        if cfg!(windows) && s.len() >= 2 && s.as_bytes()[1] == b':' {
            return Self::new(format!("{}\\", &s[..2]), s[2..].replace('\\', "/"));
        }
        if cfg!(windows)
            && let Some(rest) = s.strip_prefix(r"\\").or_else(|| s.strip_prefix("//"))
        {
            let mut parts = rest.split(['\\', '/']).filter(|p| !p.is_empty());
            let server = parts.next().unwrap_or("");
            let share = parts.next().unwrap_or("");
            let path: Vec<&str> = parts.collect();
            let root = if share.is_empty() { format!(r"\\{server}\") } else { format!(r"\\{server}\{share}\") };
            return Self::new(root, path.join("/"));
        }
        Self::new("/", s.as_ref())
    }

    /// A plain place on this computer's disk. A place inside an archive is not, wherever the archive is: its files
    /// are read through the archive (`outer_is_local` tells where the archive is).
    pub fn is_local(&self) -> bool {
        self.inner.is_none() && (!self.fs.ends_with(':') || (cfg!(windows) && is_drive(&self.fs)))
    }

    /// The remote's name for a configured remote (`gdrive` of `gdrive:`).
    pub fn remote_name(&self) -> Option<&str> {
        if self.outer_is_local() { None } else { self.fs.strip_suffix(':') }
    }

    pub fn join(&self, name: &str) -> Self {
        if let Some(inner) = &self.inner {
            let inner = if inner.is_empty() { name.trim_matches('/').to_owned() } else { format!("{inner}/{}", name.trim_matches('/')) };
            return Location { inner: Some(inner), ..self.archive_file() };
        }
        if self.path.is_empty() { Self::new(&self.fs, name) } else { Self::new(&self.fs, format!("{}/{}", self.path, name)) }
    }

    /// The folder this lies in: the archive's folder above its root, the archive's root above its top-level items.
    pub fn parent(&self) -> Option<Self> {
        match &self.inner {
            Some(inner) if inner.is_empty() => self.archive_file().parent(),
            Some(inner) => Some(Location { inner: Some(inner.rsplit_once('/').map_or("", |(p, _)| p).to_owned()), ..self.archive_file() }),
            None if self.path.is_empty() => None,
            None => Some(Self::new(&self.fs, self.path.rsplit_once('/').map(|(p, _)| p).unwrap_or(""))),
        }
    }

    pub fn name(&self) -> &str {
        match &self.inner {
            Some(inner) if !inner.is_empty() => inner.rsplit('/').next().unwrap_or(""),
            _ => self.path.rsplit('/').next().unwrap_or(""),
        }
    }

    /// As one rclone path: `gdrive:photos/2024`, `/home/me`; inside an archive, the archive's path and then the
    /// place in it, as a path through the file: `/home/me/a.zip/docs`.
    pub fn display(&self) -> String {
        let outer = if self.outer_is_local() && self.fs == "/" { format!("/{}", self.path) } else { format!("{}{}", self.fs, self.path) };
        match &self.inner {
            Some(inner) if !inner.is_empty() => format!("{outer}/{inner}"),
            _ => outer,
        }
    }

    /// The place as the user reads it: as [`display`](Self::display), except that a place on a Windows drive or share
    /// is written with backslashes, as Windows writes paths (`C:\Users\me`, `\\wsl.localhost\Ubuntu\home`).
    /// [`Location::parse`] reads either form back.
    pub fn shown(&self) -> String {
        let text = self.display();
        if cfg!(windows) && self.outer_is_local() && (is_drive_root(&self.fs) || self.fs.starts_with(r"\\")) {
            text.replace('/', "\\")
        } else {
            text
        }
    }

    /// On Windows, a place under `/` (which names no drive there) moved to the same path on `home`'s drive, C: when
    /// `home` has none; anywhere else, and for any other place, unchanged.
    pub fn on_a_drive(mut self, home: &std::path::Path) -> Self {
        if cfg!(windows) && self.fs == "/" {
            let h = home.to_string_lossy();
            let drive = if h.len() >= 2 && h.as_bytes()[1] == b':' { h[..2].to_ascii_uppercase() } else { "C:".to_string() };
            self.fs = format!("{drive}\\");
        }
        self
    }

    /// Parses what a user typed in a path bar: `remote:path`, `/abs/path` or `~/path`; on Windows also `C:\path` and a
    /// share, `\\wsl.localhost\Ubuntu\home` (or with forward slashes).
    pub fn parse(text: &str, home: &std::path::Path) -> Option<Self> {
        let t = text.trim();
        if t.is_empty() {
            return None;
        }
        if let Some(rest) = t.strip_prefix('~') {
            return Some(Self::local(&home.join(rest.trim_start_matches('/'))));
        }
        if cfg!(windows) && (t.starts_with(r"\\") || t.starts_with("//")) {
            return Some(Self::local(std::path::Path::new(t)));
        }
        if t.starts_with('/') {
            return Some(Self::new("/", t).on_a_drive(home));
        }
        if cfg!(windows) && t.len() >= 2 && t.as_bytes()[1] == b':' {
            return Some(Self::local(std::path::Path::new(t)));
        }
        let (remote, path) = t.split_once(':')?;
        (!remote.is_empty()).then(|| Self::new(format!("{remote}:"), path))
    }
}

/// A Windows drive's root as a local place's `fs` holds it: `C:\`.
fn is_drive_root(fs: &str) -> bool {
    matches!(fs.as_bytes(), [letter, b':', b'\\'] if letter.is_ascii_alphabetic())
}

/// A Windows drive (`C:`): one ASCII letter and a colon, which rclone also reads as a drive, not a remote. Remotes
/// with longer names (`s3:`, `b2:`) are not drives.
fn is_drive(fs: &str) -> bool {
    matches!(fs.as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::Location;
    use std::path::Path;

    #[test]
    fn locations() {
        let l = Location::new("gdrive:", "/a/b/");
        assert_eq!(l.path, "a/b");
        assert_eq!(l.display(), "gdrive:a/b");
        assert_eq!(l.parent().unwrap().display(), "gdrive:a");
        assert_eq!(l.parent().unwrap().parent().unwrap().display(), "gdrive:");
        assert!(l.parent().unwrap().parent().unwrap().parent().is_none());
        assert_eq!(l.join("c").name(), "c");
        assert_eq!(l.remote_name(), Some("gdrive"));
        let h = Location::local(Path::new("/home/me"));
        assert!(h.is_local());
        assert_eq!(h.display(), "/home/me");
        assert_eq!(Location::parse("s3:bucket/k", Path::new("/")).unwrap(), Location::new("s3:", "bucket/k"));
        assert!(Location::parse("nocolon", Path::new("/")).is_none());
    }

    #[cfg(not(windows))]
    #[test]
    fn home_paths() {
        assert_eq!(Location::parse("~/x", Path::new("/home/me")).unwrap().display(), "/home/me/x");
    }

    #[cfg(windows)]
    #[test]
    fn home_paths() {
        let l = Location::parse("~/x", Path::new(r"C:\Users\me")).unwrap();
        assert_eq!(l, Location::new(r"C:\", "Users/me/x"));
        assert!(l.is_local());
        assert_eq!(l.display(), r"C:\Users/me/x");
    }

    #[test]
    fn shown_as_the_system_writes_paths() {
        let remote = Location::new("gdrive:", "a/b");
        assert_eq!(remote.shown(), "gdrive:a/b");
        if cfg!(windows) {
            let here = Location::local(Path::new(r"C:\Users\me"));
            assert_eq!(here.display(), r"C:\Users/me");
            assert_eq!(here.shown(), r"C:\Users\me");
            assert_eq!(Location::new(r"C:\", "").shown(), r"C:\");
            assert_eq!(Location::archive_root(&here.join("a.zip")).join("docs").shown(), r"C:\Users\me\a.zip\docs");
            assert_eq!(Location::parse(&here.shown(), Path::new(r"C:\")), Some(here));
        } else {
            assert_eq!(Location::local(Path::new("/home/me")).shown(), "/home/me");
        }
    }

    #[cfg(windows)]
    #[test]
    fn network_shares_and_wsl() {
        let home = Path::new(r"C:\Users\me");
        let wsl = Location::local(Path::new(r"\\wsl.localhost\Ubuntu\home\me"));
        assert_eq!(wsl, Location::new(r"\\wsl.localhost\Ubuntu\", "home/me"));
        assert!(wsl.is_local() && wsl.remote_name().is_none());
        assert_eq!(wsl.shown(), r"\\wsl.localhost\Ubuntu\home\me");
        assert_eq!(wsl.parent().unwrap().parent().unwrap(), Location::new(r"\\wsl.localhost\Ubuntu\", ""));
        assert!(wsl.parent().unwrap().parent().unwrap().parent().is_none(), "the share is the top");
        assert_eq!(Location::local(Path::new(r"\\wsl.localhost\docker-desktop")), Location::new(r"\\wsl.localhost\docker-desktop\", ""));
        assert_eq!(Location::parse(r"\\wsl$\Ubuntu\etc", home), Some(Location::new(r"\\wsl$\Ubuntu\", "etc")));
        assert_eq!(Location::parse("//wsl.localhost/Ubuntu/etc", home), Some(Location::new(r"\\wsl.localhost\Ubuntu\", "etc")));
        assert_eq!(Location::parse(&wsl.shown(), home), Some(wsl.clone()));
        // What the Delete prompt shows for a file there: its folder, with backslashes only.
        let file = wsl.join("notes.txt");
        assert_eq!(file.parent().unwrap().shown(), r"\\wsl.localhost\Ubuntu\home\me");
        assert_eq!(file.shown(), r"\\wsl.localhost\Ubuntu\home\me\notes.txt");
    }

    #[test]
    fn root_is_a_drive_on_windows() {
        let root = Location::new("/", "");
        let home = Path::new(r"d:\Users\me");
        if cfg!(windows) {
            assert_eq!(root.clone().on_a_drive(home), Location::new(r"D:\", ""));
            assert_eq!(Location::new("/", "tmp/x").on_a_drive(Path::new("/")), Location::new(r"C:\", "tmp/x"));
            assert_eq!(Location::parse("/tmp", home), Some(Location::new(r"D:\", "tmp")));
        } else {
            assert_eq!(root.clone().on_a_drive(home), root);
        }
        let remote = Location::new("s3:", "b");
        assert_eq!(remote.clone().on_a_drive(home), remote);
    }

    // Short remote names are remotes on every platform; only a bare drive letter is local on Windows.
    #[test]
    fn short_remote_names_are_remotes() {
        for fs in ["s3:", "b2:", "gd:", "box:"] {
            let l = Location::new(fs, "bucket/k");
            assert!(!l.is_local(), "{fs}");
            assert_eq!(l.remote_name(), fs.strip_suffix(':'));
            assert_eq!(l.display(), format!("{fs}bucket/k"));
        }
        assert_eq!(Location::new("x:", "").is_local(), cfg!(windows));
        assert!(Location::new(r"C:\", "Users").is_local());
        assert!(!super::is_drive("3:"));
    }

    #[test]
    fn places_inside_archives() {
        let file = Location::new("/", "home/me/a.zip");
        let root = Location::archive_root(&file);
        assert!(root.is_archive() && !root.is_local() && root.outer_is_local());
        assert_eq!(root.display(), "/home/me/a.zip");
        assert_eq!(root.name(), "a.zip");
        assert_eq!(root.parent().unwrap(), Location::new("/", "home/me"));
        let docs = root.join("docs").join("x.txt");
        assert_eq!(docs.inner.as_deref(), Some("docs/x.txt"));
        assert_eq!(docs.display(), "/home/me/a.zip/docs/x.txt");
        assert_eq!(docs.name(), "x.txt");
        assert_eq!(docs.parent().unwrap().parent().unwrap(), root);
        assert_eq!(docs.archive_file(), file);
        let remote = Location::archive_root(&Location::new("gdrive:", "b.7z"));
        assert!(!remote.outer_is_local());
        assert_eq!(remote.remote_name(), Some("gdrive"));
        assert_eq!(remote.join("y").display(), "gdrive:b.7z/y");
        // A saved state from before archives reads, and a plain place saves no inner path.
        let plain: Location = serde_json::from_str(r#"{"fs":"/","path":"home"}"#).unwrap();
        assert_eq!(plain, Location::new("/", "home"));
        assert!(!serde_json::to_string(&plain).unwrap().contains("inner"));
    }
}
