//! JSON files: which kind a file is (plain, with comments, one value a line), checking one
//! (what the first problem is, and where, as a line and column), and writing one compact or
//! pretty. Neither changes what's written: keys stay in their order, numbers as they were.

use std::path::Path;

/// The kinds of JSON file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// JSON as RFC 8259 has it (`.json`, `.geojson`, `.webmanifest`, `.har`, `.ipynb`…).
    Plain,
    /// With `//` and `/* */` comments and trailing commas, as VS Code's settings, `tsconfig.json`,
    /// `.jsonc` and `.babelrc` have them. JSON5 is read this way too.
    Comments,
    /// One value a line (`.jsonl`, `.ndjson`).
    Lines,
}

/// Configuration read with comments allowed, by their names (`tsconfig.base.json` too).
const COMMENTED: &[&str] = &[
    "devcontainer.json",
    ".devcontainer.json",
    "deno.json",
    ".eslintrc.json",
    "babel.config.json",
    "tslint.json",
    "turbo.json",
    "biome.json",
    "settings.json",
    "launch.json",
    "tasks.json",
    "extensions.json",
    "keybindings.json",
];

/// Configuration files of JSON with comments that have no extension.
const COMMENTED_DOTFILES: &[&str] = &[".babelrc", ".eslintrc", ".prettierrc", ".jshintrc", ".swcrc", ".stylelintrc", ".jscsrc"];

/// The JSON kind of the file at `path`, or `None` when it isn't JSON.
pub fn kind_of(path: &Path) -> Option<Kind> {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if COMMENTED_DOTFILES.contains(&name.as_str()) {
        return Some(Kind::Comments);
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jsonl" | "ndjson" => Some(Kind::Lines),
        "jsonc" | "json5" | "code-workspace" => Some(Kind::Comments),
        "json" => {
            let vscode = path.parent().and_then(Path::file_name).is_some_and(|d| d.eq_ignore_ascii_case(".vscode"));
            let config = name.starts_with("tsconfig") || name.starts_with("jsconfig") || COMMENTED.contains(&name.as_str());
            Some(if vscode || config { Kind::Comments } else { Kind::Plain })
        }
        "geojson" | "topojson" | "webmanifest" | "har" | "ipynb" => Some(Kind::Plain),
        _ => None,
    }
}

/// Where a file stops being JSON: what's wrong, at a line and column (from 1), and the
/// character there (for the caret).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub message: String,
    pub line: usize,
    pub column: usize,
    pub index: usize,
}

/// What a file that is JSON holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Values at the top: one, or a line each.
    pub values: usize,
    pub objects: usize,
    pub arrays: usize,
    /// How far objects and arrays go inside each other.
    pub depth: usize,
}

/// Whether `text` is JSON of `kind`: what it holds, or its first problem.
pub fn check(text: &str, kind: Kind) -> Result<Summary, Problem> {
    let mut summary = Summary::default();
    match kind {
        Kind::Lines => {
            let mut start = 0;
            for line in text.split('\n') {
                if !line.trim().is_empty() {
                    let value = parse(line).map_err(|e| problem(text, start, &e))?;
                    summary.add(&value);
                }
                start += line.len() + 1;
            }
        }
        Kind::Plain => summary.add(&parse(text).map_err(|e| problem(text, 0, &e))?),
        Kind::Comments => summary.add(&parse(&blank_comments(text)).map_err(|e| problem(text, 0, &e))?),
    }
    Ok(summary)
}

fn parse(text: &str) -> serde_json::Result<serde_json::Value> {
    serde_json::from_str(text)
}

impl Summary {
    fn add(&mut self, value: &serde_json::Value) {
        self.values += 1;
        let mut stack = vec![(value, 0)];
        while let Some((value, depth)) = stack.pop() {
            match value {
                serde_json::Value::Object(map) => {
                    self.objects += 1;
                    self.depth = self.depth.max(depth + 1);
                    stack.extend(map.values().map(|v| (v, depth + 1)));
                }
                serde_json::Value::Array(items) => {
                    self.arrays += 1;
                    self.depth = self.depth.max(depth + 1);
                    stack.extend(items.iter().map(|v| (v, depth + 1)));
                }
                _ => {}
            }
        }
    }
}

/// serde's error in `text` (read from byte `from`) as a problem: its message without the place,
/// which becomes the line, column and character.
fn problem(text: &str, from: usize, error: &serde_json::Error) -> Problem {
    let message = error.to_string();
    let message = message.split(" at line ").next().unwrap_or(&message).to_owned();
    // serde counts lines from 1 and columns in bytes from 1 (0 for an empty line's end).
    let line_start = text[from..].split_inclusive('\n').take(error.line().saturating_sub(1)).map(str::len).sum::<usize>() + from;
    let line_text = text[line_start..].split('\n').next().unwrap_or("");
    let mut at = line_start + error.column().saturating_sub(1).min(line_text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let line = text[..at].matches('\n').count() + 1;
    let column = text[line_start..at].chars().count() + 1;
    Problem { message, line, column, index: text[..at].chars().count() }
}

/// `text` with its comments and trailing commas turned to spaces (lines and places kept), for a
/// reader of plain JSON. Comments inside strings stay.
pub fn blank_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = bytes.to_vec();
    let mut i = 0;
    // The last comma outside strings, until something other than space or a comment follows it.
    let mut comma: Option<usize> = None;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                comma = None;
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    out[i] = b' ';
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let end = text[i + 2..].find("*/").map_or(bytes.len(), |at| i + 2 + at + 2);
                for b in &mut out[i..end] {
                    if *b != b'\n' {
                        *b = b' ';
                    }
                }
                i = end;
            }
            b',' => {
                comma = Some(i);
                i += 1;
            }
            b'}' | b']' => {
                if let Some(at) = comma.take() {
                    out[at] = b' ';
                }
                i += 1;
            }
            b if b.is_ascii_whitespace() => i += 1,
            _ => {
                comma = None;
                i += 1;
            }
        }
    }
    // Only ASCII bytes were changed, each to a space: still UTF-8.
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Whether `text` has comments (outside strings).
pub fn has_comments(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i += 1;
            }
            b'/' if matches!(bytes.get(i + 1), Some(b'/' | b'*')) => return true,
            _ => i += 1,
        }
    }
    false
}

/// JSON on one line: the space between tokens taken out, nothing else changed. `None` when
/// it isn't JSON, or has comments (which a line would lose).
pub fn compact(text: &str, kind: Kind) -> Option<String> {
    if kind == Kind::Lines || check(text, kind).is_err() || has_comments(text) {
        return None;
    }
    let text = if kind == Kind::Comments { blank_comments(text) } else { text.to_owned() };
    let mut out = String::with_capacity(text.len());
    let mut in_string = false;
    let mut escape = false;
    for c in text.chars() {
        if in_string {
            out.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c);
        }
    }
    Some(out)
}

/// JSON laid out over lines, indented by `tab_size` spaces or a tab, keys in their order (with
/// comments, by its brackets). `None` when it isn't JSON.
pub fn pretty(text: &str, kind: Kind, tab_size: u8, spaces: bool) -> Option<String> {
    check(text, kind).ok()?;
    Some(super::format::document(text, Some(super::syntax::Language::Json), kind != Kind::Lines, tab_size, spaces))
}

/// Whether `text` is laid out over lines (pretty) rather than on one.
pub fn is_pretty(text: &str) -> bool {
    text.trim().contains('\n')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_by_name_and_extension() {
        assert_eq!(kind_of(Path::new("data.json")), Some(Kind::Plain));
        assert_eq!(kind_of(Path::new("tsconfig.app.json")), Some(Kind::Comments));
        assert_eq!(kind_of(Path::new("proj/.vscode/whatever.json")), Some(Kind::Comments));
        assert_eq!(kind_of(Path::new(".babelrc")), Some(Kind::Comments));
        assert_eq!(kind_of(Path::new("a.json5")), Some(Kind::Comments));
        assert_eq!(kind_of(Path::new("log.ndjson")), Some(Kind::Lines));
        assert_eq!(kind_of(Path::new("map.geojson")), Some(Kind::Plain));
        assert_eq!(kind_of(Path::new("notes.txt")), None);
    }

    #[test]
    fn problems_have_their_place() {
        let text = "{\n  \"a\": 1,\n  \"b\": [1, 2,, 3]\n}\n";
        let p = check(text, Kind::Plain).unwrap_err();
        assert_eq!((p.line, p.column), (3, 14));
        assert_eq!(text.chars().nth(p.index), Some(','));
        assert!(p.message.starts_with("expected value"), "{}", p.message);
        let text = "{\"é\": \"ü\" \"x\"}";
        let p = check(text, Kind::Plain).unwrap_err();
        assert_eq!((p.line, p.column), (1, 11), "columns in characters");
        assert_eq!(check("", Kind::Plain).unwrap_err().line, 1);
    }

    #[test]
    fn lines_are_checked_each_on_its_own() {
        let text = "{\"a\":1}\n\n[1,2]\n{\"b\":}\n";
        let p = check(text, Kind::Lines).unwrap_err();
        assert_eq!((p.line, p.column), (4, 6));
        assert_eq!(check("{\"a\":1}\n[[1]]\n", Kind::Lines), Ok(Summary { values: 2, objects: 1, arrays: 2, depth: 2 }));
    }

    #[test]
    fn comments_and_trailing_commas_where_allowed() {
        let text = "{\n  // the port\n  \"port\": 80, /* http */\n  \"url\": \"http://x//y\",\n}\n";
        assert!(check(text, Kind::Plain).is_err());
        assert_eq!(check(text, Kind::Comments), Ok(Summary { values: 1, objects: 1, arrays: 0, depth: 1 }));
        assert!(has_comments(text));
        assert!(!has_comments("{\"a\": [1, 2,],}"), "trailing commas aren't comments");
        assert_eq!(compact(text, Kind::Comments), None, "comments would be lost");
        assert_eq!(compact("{\"a\": [1, 2,],}", Kind::Comments).as_deref(), Some("{\"a\":[1,2]}"));
    }

    #[test]
    fn compact_keeps_order_and_strings() {
        let text = "{\n  \"z\": \"a b\",\n  \"a\": [1.50, true]\n}\n";
        assert_eq!(compact(text, Kind::Plain).as_deref(), Some("{\"z\":\"a b\",\"a\":[1.50,true]}"));
        assert!(is_pretty(text));
        assert!(!is_pretty("{\"a\":1}\n"));
        assert_eq!(compact("{\"a\":", Kind::Plain), None);
    }
}
