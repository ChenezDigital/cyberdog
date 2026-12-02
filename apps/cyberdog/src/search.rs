//! Search: the items under a folder, at any depth, whose names match what was typed.
//!
//! What is typed matches a part of the name, case ignored (`report` finds `Q3 Report.pdf`); with `*` or `?` in it, it
//! is a pattern for the whole name (`*.jpg`, `IMG_????.*`). Each item found is named by its path under the folder
//! searched (`photos/2024/IMG_0001.jpg`), so the pane opens, copies and deletes it as it does an item of its own.
//!
//! On the local disks the folders are read one by one here. On a connection rclone walks it in one recursive
//! listing (`operations/list` with `recurse`), narrowed by a filter rule on the server's side; a back end that lists
//! a whole bucket in one call (S3, B2, R2, GCS…) answers quickly, one that lists folder by folder (Drive, OneDrive,
//! WebDAV, SFTP) takes as long as walking it does. Inside an archive there is no search.

use crate::model::FileEntry;
use chrono::{DateTime, Local};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most items one search shows: past it the search stops and says so.
pub const MOST: usize = 5000;

/// What was typed, ready to match names with.
#[derive(Clone, Debug)]
pub struct Query {
    lower: String,
    pattern: bool,
}

impl Query {
    /// `None` for nothing typed.
    pub fn new(typed: &str) -> Option<Self> {
        let typed = typed.trim();
        (!typed.is_empty()).then(|| Self { lower: typed.to_lowercase(), pattern: typed.contains(['*', '?']) })
    }

    /// Whether the name `name` (a single name, no folders) matches.
    pub fn matches(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        if self.pattern { wildcard(&self.lower, &name) } else { name.contains(&self.lower) }
    }

    /// The rclone filter rule that keeps the same names: a part of the name becomes `*part*`, its special characters
    /// escaped; a pattern is used as typed. A rule without a leading `/` matches the last part of the path, at any
    /// depth.
    pub fn rclone_rule(&self) -> String {
        if self.pattern {
            return self.lower.replace(['[', ']', '{', '}'], "?");
        }
        let mut rule = String::from("*");
        for c in self.lower.chars() {
            if matches!(c, '[' | ']' | '{' | '}' | '\\') {
                rule.push('\\');
            }
            rule.push(c);
        }
        rule.push('*');
        rule
    }
}

/// `*` and `?` over a whole name.
fn wildcard(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    let (mut i, mut j) = (0, 0);
    // The last `*` seen and the name position it stood for, to try a longer run on a mismatch.
    let mut star: Option<(usize, usize)> = None;
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|&c| c == '*')
}

/// What a search found, and whether it stopped at [`MOST`].
pub struct Found {
    pub items: Vec<FileEntry>,
    pub capped: bool,
}

/// How often a local search hands over what it found so far, so the pane fills while it runs.
const BATCH_EVERY: std::time::Duration = std::time::Duration::from_millis(250);

/// Searches the local folder `dir`, folder by folder, until `stop` is set, handing what it finds to `found` every
/// quarter second; returns whether it stopped at [`MOST`]. Links to folders are not followed, so a link back up cannot
/// loop.
pub fn local(dir: &Path, query: &Query, stop: &Arc<AtomicBool>, found: &mut dyn FnMut(Vec<FileEntry>)) -> Result<bool, String> {
    std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut items = Vec::new();
    let mut count = 0;
    let mut handed = std::time::Instant::now();
    // Breadth first, so the finds near the top come first.
    let mut folders = std::collections::VecDeque::from([String::new()]);
    while let Some(rel) = folders.pop_front() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !items.is_empty() && handed.elapsed() >= BATCH_EVERY {
            found(std::mem::take(&mut items));
            handed = std::time::Instant::now();
        }
        let Ok(read) = std::fs::read_dir(dir.join(&rel)) else { continue };
        for item in read.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            let path = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let linked_folder = item.file_type().is_ok_and(|t| t.is_dir());
            if linked_folder {
                folders.push_back(path.clone());
            }
            if query.matches(&name) {
                let meta = std::fs::metadata(item.path()).or_else(|_| item.metadata());
                let (is_dir, size, modified) = match meta {
                    Ok(m) => (m.is_dir(), m.is_file().then_some(m.len()), m.modified().ok().map(DateTime::<Local>::from)),
                    Err(_) => (false, None, None),
                };
                items.push(FileEntry { name: path, is_dir, size, modified, ..Default::default() });
                count += 1;
                if count >= MOST {
                    found(items);
                    return Ok(true);
                }
            }
        }
    }
    if !items.is_empty() {
        found(items);
    }
    Ok(false)
}

/// The items rclone's recursive listing under a folder gave, those whose own names match (the filter rule keeps the
/// folders it walks through too), each named by its path under the folder.
pub fn keep_matches(entries: Vec<cyberdog_rclone::Entry>, query: &Query) -> Found {
    let mut items: Vec<FileEntry> = entries
        .into_iter()
        .filter(|e| query.matches(&e.name))
        .map(|e| {
            let path = e.path.clone();
            FileEntry { name: path, ..FileEntry::from_rclone(e) }
        })
        .collect();
    let capped = items.len() > MOST;
    items.truncate(MOST);
    Found { items, capped }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_the_name_matches_case_ignored() {
        let q = Query::new(" report ").unwrap();
        assert!(q.matches("Q3 Report.pdf"));
        assert!(!q.matches("notes.txt"));
        assert!(Query::new("  ").is_none());
    }

    #[test]
    fn a_pattern_matches_the_whole_name() {
        let q = Query::new("*.JPG").unwrap();
        assert!(q.matches("img_0001.jpg"));
        assert!(!q.matches("img_0001.jpg.txt"));
        let q = Query::new("IMG_????.*").unwrap();
        assert!(q.matches("IMG_0001.png"));
        assert!(!q.matches("IMG_01.png"));
        assert!(Query::new("a*b*c").unwrap().matches("aXXbYYc"));
        assert!(!Query::new("a*b*c").unwrap().matches("aXXbYY"));
    }

    #[test]
    fn rclone_rules_escape_what_is_special() {
        assert_eq!(Query::new("Report").unwrap().rclone_rule(), "*report*");
        assert_eq!(Query::new("a[1]").unwrap().rclone_rule(), "*a\\[1\\]*");
        assert_eq!(Query::new("*.jpg").unwrap().rclone_rule(), "*.jpg");
    }

    #[test]
    fn walks_the_folders_below() {
        let root = std::env::temp_dir().join(format!("cyberdog-search-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("a/b/Report.txt"), "x").unwrap();
        std::fs::write(root.join("a/other.txt"), "x").unwrap();
        std::fs::create_dir_all(root.join("reports")).unwrap();
        let mut names = Vec::new();
        let capped = local(&root, &Query::new("report").unwrap(), &Arc::default(), &mut |batch| names.extend(batch.into_iter().map(|e| e.name))).unwrap();
        names.sort();
        assert_eq!(names, ["a/b/Report.txt", "reports"]);
        assert!(!capped);
        std::fs::remove_dir_all(&root).ok();
    }
}
