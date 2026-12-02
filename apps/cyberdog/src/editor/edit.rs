//! Text helpers the editor and the formatter share: the indent unit, trimming trailing spaces,
//! and pretty-printing JSON with its keys in the order they were written.

/// What Tab inserts: `tab_size` spaces, or one tab character.
pub fn indent_unit(tab_size: u8, spaces: bool) -> String {
    if spaces { " ".repeat(tab_size.max(1) as usize) } else { "\t".to_owned() }
}

/// Drop trailing spaces and tabs. Whether the file ends in a newline stays as it was.
pub fn trim_trailing(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(line.trim_end());
    }
    out
}

/// Pretty-print by scanning the original text, so object keys stay in the order they were written.
pub(crate) fn pretty_json(text: &str, unit: &str) -> Option<String> {
    serde_json::from_str::<serde_json::Value>(text).ok()?;
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut depth: usize = 0;
    let mut in_string = false;
    let mut escape = false;
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
                i += 1;
            }
            '{' | '[' => {
                out.push(c);
                let close = if c == '{' { '}' } else { ']' };
                let next = skip_ws(&chars, i + 1);
                if chars.get(next) == Some(&close) {
                    out.push(close);
                    i = next + 1;
                } else {
                    depth += 1;
                    out.push('\n');
                    push_indent(&mut out, unit, depth);
                    i = next;
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                out.push('\n');
                push_indent(&mut out, unit, depth);
                out.push(c);
                i += 1;
            }
            ',' => {
                out.push_str(",\n");
                push_indent(&mut out, unit, depth);
                i = skip_ws(&chars, i + 1);
            }
            ':' => {
                out.push_str(": ");
                i = skip_ws(&chars, i + 1);
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

fn push_indent(out: &mut String, unit: &str, depth: usize) {
    for _ in 0..depth {
        out.push_str(unit);
    }
}

fn skip_ws(chars: &[char], mut i: usize) -> usize {
    while chars.get(i).is_some_and(char::is_ascii_whitespace) {
        i += 1;
    }
    i
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_trims_expands_tabs_and_pretty_prints_json_without_sorting_keys() {
        assert_eq!(super::super::format::document("a  \n\tb", None, false, 4, true), "a\n    b\n");
        assert_eq!(trim_trailing("a  \nb\n"), "a\nb\n");
        let pretty = super::super::format::document("{\"b\":1,\"a\":[1,2]}", None, true, 2, true);
        assert!(pretty.find("\"b\"").unwrap() < pretty.find("\"a\"").unwrap());
        assert_eq!(pretty, "{\n  \"b\": 1,\n  \"a\": [\n    1,\n    2\n  ]\n}\n");
        assert_eq!(super::super::format::document("{ }", None, true, 2, true), "{}\n");
    }
}
