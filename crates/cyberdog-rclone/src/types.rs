use serde::{Deserialize, Serialize};

/// One entry of `operations/list`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "PascalCase")]
pub struct Entry {
    pub path: String,
    pub name: String,
    /// Bytes; -1 when the back end does not know (Google Docs, some directories).
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub mime_type: String,
    /// RFC 3339 time.
    #[serde(default)]
    pub mod_time: String,
    #[serde(default)]
    pub is_dir: bool,
}

/// `job/status`.
#[derive(Clone, Debug, Deserialize, Default)]
pub struct JobStatus {
    pub id: i64,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub success: bool,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub duration: f64,
}

/// `core/stats`, for all transfers or one job's group.
#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    #[serde(default)]
    pub bytes: i64,
    #[serde(default)]
    pub total_bytes: i64,
    #[serde(default)]
    pub speed: f64,
    #[serde(default)]
    pub eta: Option<f64>,
    #[serde(default)]
    pub errors: i64,
    #[serde(default)]
    pub transfers: i64,
    #[serde(default)]
    pub total_transfers: i64,
    #[serde(default)]
    pub transferring: Vec<Transferring>,
}

#[derive(Clone, Debug, Deserialize, Default)]
pub struct Transferring {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub bytes: i64,
    #[serde(default)]
    pub percentage: i64,
    #[serde(default)]
    pub speed: f64,
}

/// A back end rclone supports (`config/providers`).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Provider {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub options: Vec<ProviderOption>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct ProviderOption {
    pub name: String,
    #[serde(default)]
    pub help: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub is_password: bool,
    #[serde(default)]
    pub advanced: bool,
    #[serde(default)]
    pub sensitive: bool,
    #[serde(default)]
    pub default_str: String,
    #[serde(default)]
    pub examples: Option<Vec<OptionExample>>,
    /// The `provider` settings this option applies to (s3 back ends): `AWS,Minio`, `!AWS` for all but these, empty
    /// for all.
    #[serde(default)]
    pub provider: String,
}

impl ProviderOption {
    /// Whether the option applies when the remote's `provider` setting is `provider`.
    pub fn applies_to(&self, provider: &str) -> bool {
        provider_matches(&self.provider, provider)
    }

    /// The examples that apply for the remote's `provider` setting.
    pub fn examples_for(&self, provider: &str) -> Vec<&OptionExample> {
        self.examples.iter().flatten().filter(|e| provider_matches(&e.provider, provider)).collect()
    }
}

/// Whether rclone's provider filter `filter` (`AWS,Minio`, `!AWS`, empty for all) admits `provider`.
fn provider_matches(filter: &str, provider: &str) -> bool {
    let (negated, list) = match filter.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, filter),
    };
    list.is_empty() || list.split(',').any(|p| p.trim() == provider) != negated
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OptionExample {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub help: String,
    /// The `provider` settings this example applies to, as for [`ProviderOption::provider`].
    #[serde(default)]
    pub provider: String,
}

/// A configured remote: its name and back-end type (`config/dump`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    pub kind: String,
}

/// `operations/about`.
#[derive(Clone, Debug, Deserialize, Default)]
pub struct Usage {
    pub total: Option<i64>,
    pub used: Option<i64>,
    pub free: Option<i64>,
}

/// What a sync of one folder onto another would change: paths relative to the folders, from `operations/check`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncPlan {
    /// Only in the source: copied.
    pub add: Vec<String>,
    /// In both but different: copied over.
    pub replace: Vec<String>,
    /// Only in the destination: deleted.
    pub delete: Vec<String>,
    /// In both and the same: left alone.
    pub same: usize,
    /// Could not be compared.
    pub errors: Vec<String>,
    /// The size of each file listed above, where known: in the source for what is copied or replaced, in the
    /// destination for what is deleted.
    pub sizes: std::collections::HashMap<String, u64>,
}

impl SyncPlan {
    /// The plan in a check's output: its `combined` lines, `+ path` only in the source, `- path` only in the
    /// destination, `* path` different, `= path` the same, `! path` an error.
    pub fn from_check(output: &serde_json::Value) -> Self {
        let mut plan = SyncPlan::default();
        let lines = output.get("combined").and_then(serde_json::Value::as_array).into_iter().flatten().filter_map(serde_json::Value::as_str);
        for line in lines {
            let Some((mark, path)) = line.split_once(' ') else { continue };
            let path = path.to_string();
            match mark {
                "+" => plan.add.push(path),
                "*" => plan.replace.push(path),
                "-" => plan.delete.push(path),
                "=" => plan.same += 1,
                _ => plan.errors.push(path),
            }
        }
        for list in [&mut plan.add, &mut plan.replace, &mut plan.delete, &mut plan.errors] {
            list.sort_by(|a, b| natural(a, b));
        }
        plan
    }

    /// Whether the sync would change nothing.
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.replace.is_empty() && self.delete.is_empty()
    }

    /// Every change, marked as rclone marks them (`+`, `*`, `-`), sorted by path.
    pub fn changes(&self) -> Vec<(char, &str)> {
        let mut all: Vec<(char, &str)> = self.add.iter().map(|p| ('+', p.as_str())).chain(self.replace.iter().map(|p| ('*', p.as_str()))).chain(self.delete.iter().map(|p| ('-', p.as_str()))).collect();
        all.sort_by(|a, b| natural(a.1, b.1));
        all
    }
}

/// Paths in the order a person reads them: runs of digits by their number (`file2` before `file10`), the rest
/// without regard to case, then as written.
pub fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut n = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        n.push(c);
                        it.next();
                    }
                    n
                };
                let (m, n) = (take(&mut x), take(&mut y));
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let by_number = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
                if by_number != Ordering::Equal {
                    return by_number;
                }
            }
            (Some(p), Some(q)) => {
                let by_letter = p.to_lowercase().cmp(q.to_lowercase());
                if by_letter != Ordering::Equal {
                    return by_letter;
                }
                x.next();
                y.next();
            }
        }
    }
}

#[cfg(test)]
mod sync_plan_tests {
    use super::*;

    #[test]
    fn reads_a_check() {
        let out = serde_json::json!({ "combined": ["+ new.txt", "- old/x.txt", "* b.txt", "= same.txt", "= s2", "! bad"] });
        let plan = SyncPlan::from_check(&out);
        assert_eq!(plan.add, ["new.txt"]);
        assert_eq!(plan.replace, ["b.txt"]);
        assert_eq!(plan.delete, ["old/x.txt"]);
        assert_eq!((plan.same, plan.errors.as_slice()), (2, ["bad".to_string()].as_slice()));
        assert_eq!(plan.changes(), [('*', "b.txt"), ('+', "new.txt"), ('-', "old/x.txt")]);
        assert!(!plan.is_empty() && SyncPlan::default().is_empty());
        let mut names = vec!["f10.txt", "f2.txt", "F1.txt", "a/b", "f02.txt"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["a/b", "F1.txt", "f02.txt", "f2.txt", "f10.txt"]);
    }
}
