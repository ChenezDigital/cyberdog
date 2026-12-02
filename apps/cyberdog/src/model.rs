//! What a pane lists: entries of the local disk (read directly) or of an rclone remote.

use chrono::{DateTime, Local};
use cyberdog_rclone::{Entry, Location};
use std::cmp::Ordering;

/// The name of the row that leads to the parent folder.
pub const PARENT: &str = "..";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileEntry {
    pub name: String,
    pub is_dir: bool,
    /// Bytes; `None` when unknown (folders, some cloud documents).
    pub size: Option<u64>,
    pub modified: Option<DateTime<Local>>,
    /// The permission bits, where the disk has them (a local disk on Unix).
    pub mode: Option<u32>,
    /// The owning user's and group's names, where the disk has them.
    pub owner: Option<String>,
    pub group: Option<String>,
}

impl FileEntry {
    pub fn parent() -> Self {
        Self { name: PARENT.into(), is_dir: true, ..Self::default() }
    }

    pub fn is_parent(&self) -> bool {
        self.name == PARENT
    }

    /// A dot name, or (a search's find, named by its path) one inside a dot folder.
    pub fn is_hidden(&self) -> bool {
        !self.is_parent() && self.name.split('/').any(|part| part.starts_with('.'))
    }

    pub fn from_rclone(e: Entry) -> Self {
        // A back end without times sends none, Go's zero time or the Unix epoch: none of them is a real time.
        let modified = DateTime::parse_from_rfc3339(&e.mod_time).ok().filter(|t| t.timestamp() > 0).map(|t| t.with_timezone(&Local));
        let size = (!e.is_dir && e.size >= 0).then_some(e.size as u64);
        Self { name: e.name, is_dir: e.is_dir, size, modified, ..Self::default() }
    }

    pub fn modified_text(&self) -> String {
        self.modified.map(|t| crate::datetime::short(&t)).unwrap_or_default()
    }

    /// `rwxr-xr-x`, or nothing where the disk has no permission bits.
    pub fn mode_text(&self) -> String {
        self.mode.map(crate::owners::mode_text).unwrap_or_default()
    }

    /// `user:group`, as `chown` takes them; nothing where the disk has no owners.
    pub fn owner_text(&self) -> String {
        match (&self.owner, &self.group) {
            (Some(user), Some(group)) => format!("{user}:{group}"),
            (Some(one), None) | (None, Some(one)) => one.clone(),
            (None, None) => String::new(),
        }
    }

    pub fn kind_text(&self) -> String {
        if self.is_dir {
            return "Folder".into();
        }
        match self.name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.len() <= 8 => ext.to_uppercase(),
            _ => "File".into(),
        }
    }
}

/// Lists a local folder with `std::fs`: works without rclone and is faster than a round trip.
pub fn list_local(at: &Location) -> Result<Vec<FileEntry>, String> {
    let dir = std::path::Path::new(&at.fs).join(&at.path);
    let read = std::fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut out = Vec::new();
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().into_owned();
        // Follows symlinks, so a link to a folder opens like one; a dangling link shows as a file.
        let meta = std::fs::metadata(item.path()).or_else(|_| item.metadata());
        let mut entry = FileEntry { name, ..FileEntry::default() };
        if let Ok(m) = meta {
            entry.is_dir = m.is_dir();
            entry.size = m.is_file().then_some(m.len());
            entry.modified = m.modified().ok().map(DateTime::<Local>::from);
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt as _;
                entry.mode = Some(m.mode() & 0o7777);
                entry.owner = Some(crate::owners::user(m.uid()));
                entry.group = Some(crate::owners::group(m.gid()));
            }
        }
        out.push(entry);
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SortBy {
    #[default]
    Name,
    Kind,
    Size,
    Modified,
    Permissions,
    /// By owner, then by group.
    Owner,
}

/// Folders first, then the chosen order; `..` always leads.
///
/// Every back end lists in its own order (the disk's, the API's, by upload) and leaves out what it does not know, so
/// the order is made here the same for all: `..` first, then folders, then files. An entry without the value sorted
/// by (no size from Google Docs, no time on a bucket's folders) comes after those with one in either direction, and
/// entries that tie are in name order.
pub fn sort(entries: &mut [FileEntry], by: SortBy, descending: bool) {
    fn known<T: Ord>(a: Option<T>, b: Option<T>, descending: bool) -> Ordering {
        match (a, b) {
            (Some(a), Some(b)) if descending => b.cmp(&a),
            (Some(a), Some(b)) => a.cmp(&b),
            (a, b) => b.is_none().cmp(&a.is_none()).reverse(),
        }
    }
    entries.sort_by(|a, b| {
        b.is_parent().cmp(&a.is_parent()).then(b.is_dir.cmp(&a.is_dir)).then_with(|| {
            let name = || {
                let o = natural(&a.name, &b.name);
                if descending && by == SortBy::Name { o.reverse() } else { o }
            };
            match by {
                SortBy::Name => Ordering::Equal,
                SortBy::Kind => {
                    let o = a.kind_text().cmp(&b.kind_text());
                    if descending { o.reverse() } else { o }
                }
                SortBy::Size => known(a.size, b.size, descending),
                SortBy::Modified => known(a.modified, b.modified, descending),
                SortBy::Permissions => known(a.mode, b.mode, descending),
                SortBy::Owner => known(a.owner.as_ref(), b.owner.as_ref(), descending).then_with(|| known(a.group.as_ref(), b.group.as_ref(), descending)),
            }
            .then_with(name)
        })
    });
}

/// Case-insensitive order in which `file2` comes before `file10`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let n = take_number(&mut x);
                let m = take_number(&mut y);
                let o = n.len().cmp(&m.len()).then_with(|| n.cmp(&m));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

fn take_number(it: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut s = String::new();
    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
        s.push(c);
        it.next();
    }
    let t = s.trim_start_matches('0');
    if t.is_empty() { "0".into() } else { t.into() }
}

/// `1.5 MB`-style sizes in binary units.
/// `bytes` with a comma between each three digits: `1,234,567`.
pub fn grouped(bytes: u64) -> String {
    let digits = bytes.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `1.2 MB (1,234,567 bytes)`: the size as the panes show it, and exactly.
pub fn size_and_bytes(bytes: u64) -> String {
    crate::i18n::tr(&format!("{} ({} bytes)", human_size(bytes), grouped(bytes)))
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if v < 10.0 { format!("{v:.1} {}", UNITS[u]) } else { format!("{v:.0} {}", UNITS[u]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, dir: bool, size: u64) -> FileEntry {
        FileEntry { name: name.into(), is_dir: dir, size: (!dir).then_some(size), modified: None, ..Default::default() }
    }

    #[test]
    fn sorting() {
        let mut v = vec![e("b10.txt", false, 5), e("B2.txt", false, 9), e("zdir", true, 0), FileEntry::parent(), e("adir", true, 0)];
        sort(&mut v, SortBy::Name, false);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["..", "adir", "zdir", "B2.txt", "b10.txt"]);
        sort(&mut v, SortBy::Size, true);
        assert_eq!(v[3].name, "B2.txt");
        sort(&mut v, SortBy::Name, true);
        assert_eq!(v[0].name, "..");
        assert_eq!(v[1].name, "zdir");
    }

    #[test]
    fn unknown_values_sort_last_both_ways() {
        let doc = FileEntry { name: "doc".into(), is_dir: false, size: None, modified: None, ..Default::default() };
        let mut v = vec![doc, e("big", false, 9), e("small", false, 1)];
        sort(&mut v, SortBy::Size, false);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["small", "big", "doc"]);
        sort(&mut v, SortBy::Size, true);
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["big", "small", "doc"]);
    }

    #[test]
    fn placeholder_times_are_unknown() {
        let entry = |t: &str| Entry { path: "x".into(), name: "x".into(), size: 1, mime_type: String::new(), mod_time: t.into(), is_dir: false };
        assert!(FileEntry::from_rclone(entry("0001-01-01T00:00:00Z")).modified.is_none());
        assert!(FileEntry::from_rclone(entry("1970-01-01T00:00:00Z")).modified.is_none());
        assert!(FileEntry::from_rclone(entry("")).modified.is_none());
        assert!(FileEntry::from_rclone(entry("2024-05-01T10:00:00.123456789+02:00")).modified.is_some());
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(10), "10 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(50 * 1024 * 1024), "50 MB");
    }

    #[test]
    fn kinds() {
        assert_eq!(e("a.tar.gz", false, 0).kind_text(), "GZ");
        assert_eq!(e(".bashrc", false, 0).kind_text(), "File");
        assert_eq!(e("x", true, 0).kind_text(), "Folder");
    }
}
