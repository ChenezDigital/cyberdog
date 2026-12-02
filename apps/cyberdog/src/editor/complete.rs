//! Suggestions while typing: the language's own words, then words already in the file.
//!
//! The list is the prefix at the caret. A word the user has finished, or dismissed with Escape,
//! is not offered again until the prefix changes.

use super::syntax::Language;

const MAX_SUGGESTIONS: usize = 8;
/// How much of a large file is scanned for words already written.
const SCAN_CHARS: usize = 200_000;

const RUST: &[&str] = &[
    "fn", "let", "mut", "if", "else", "for", "while", "loop", "match", "return", "struct", "enum", "impl", "trait", "pub", "use", "mod", "const",
    "static", "type", "where", "async", "await", "break", "continue", "crate", "self", "super", "Self", "true", "false", "as", "in", "ref", "move",
    "dyn", "unsafe", "extern",
];
const PYTHON: &[&str] = &[
    "def", "class", "if", "elif", "else", "for", "while", "return", "import", "from", "as", "with", "try", "except", "finally", "raise", "pass",
    "break", "continue", "lambda", "yield", "async", "await", "global", "nonlocal", "assert", "del", "in", "is", "not", "and", "or", "True", "False",
    "None",
];
const JS: &[&str] = &[
    "function",
    "const",
    "let",
    "var",
    "if",
    "else",
    "for",
    "while",
    "return",
    "class",
    "extends",
    "new",
    "this",
    "import",
    "export",
    "from",
    "async",
    "await",
    "try",
    "catch",
    "finally",
    "throw",
    "switch",
    "case",
    "break",
    "continue",
    "default",
    "typeof",
    "instanceof",
    "of",
    "in",
    "true",
    "false",
    "null",
    "undefined",
    "yield",
];
const TS_EXTRA: &[&str] = &[
    "interface",
    "type",
    "enum",
    "namespace",
    "implements",
    "private",
    "public",
    "protected",
    "readonly",
    "abstract",
    "declare",
    "keyof",
    "infer",
    "satisfies",
    "as",
    "is",
];
const JAVA: &[&str] = &[
    "class",
    "interface",
    "enum",
    "public",
    "private",
    "protected",
    "static",
    "final",
    "void",
    "int",
    "long",
    "boolean",
    "double",
    "float",
    "char",
    "byte",
    "short",
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "break",
    "continue",
    "return",
    "new",
    "this",
    "super",
    "import",
    "package",
    "try",
    "catch",
    "finally",
    "throw",
    "throws",
    "extends",
    "implements",
    "abstract",
    "null",
    "true",
    "false",
];
const CPP: &[&str] = &[
    "if",
    "else",
    "for",
    "while",
    "do",
    "switch",
    "case",
    "break",
    "continue",
    "return",
    "class",
    "struct",
    "enum",
    "namespace",
    "public",
    "private",
    "protected",
    "virtual",
    "override",
    "const",
    "static",
    "void",
    "int",
    "long",
    "bool",
    "char",
    "float",
    "double",
    "auto",
    "new",
    "delete",
    "this",
    "true",
    "false",
    "nullptr",
    "template",
    "typename",
    "using",
    "include",
    "define",
];
const KOTLIN: &[&str] = &[
    "fun",
    "val",
    "var",
    "class",
    "object",
    "interface",
    "if",
    "else",
    "when",
    "for",
    "while",
    "return",
    "package",
    "import",
    "override",
    "private",
    "public",
    "internal",
    "protected",
    "open",
    "abstract",
    "data",
    "sealed",
    "companion",
    "this",
    "super",
    "null",
    "true",
    "false",
    "in",
    "is",
];
const SWIFT: &[&str] = &[
    "func",
    "let",
    "var",
    "class",
    "struct",
    "enum",
    "protocol",
    "if",
    "else",
    "guard",
    "for",
    "while",
    "switch",
    "case",
    "return",
    "import",
    "public",
    "private",
    "internal",
    "fileprivate",
    "open",
    "static",
    "self",
    "Self",
    "nil",
    "true",
    "false",
    "in",
    "as",
    "is",
    "try",
    "catch",
    "throw",
    "async",
    "await",
];
const PHP: &[&str] = &[
    "function",
    "class",
    "interface",
    "trait",
    "public",
    "private",
    "protected",
    "static",
    "if",
    "else",
    "elseif",
    "foreach",
    "for",
    "while",
    "return",
    "new",
    "echo",
    "namespace",
    "use",
    "extends",
    "implements",
    "try",
    "catch",
    "finally",
    "throw",
    "true",
    "false",
    "null",
    "as",
    "match",
];
const CSHARP: &[&str] = &[
    "class",
    "interface",
    "enum",
    "struct",
    "namespace",
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "void",
    "int",
    "string",
    "bool",
    "var",
    "if",
    "else",
    "for",
    "foreach",
    "while",
    "switch",
    "case",
    "break",
    "continue",
    "return",
    "new",
    "this",
    "base",
    "using",
    "async",
    "await",
    "try",
    "catch",
    "finally",
    "throw",
    "true",
    "false",
    "null",
    "override",
    "virtual",
];
const POWERSHELL: &[&str] = &[
    "function", "param", "if", "else", "elseif", "foreach", "for", "while", "switch", "return", "try", "catch", "finally", "throw", "class",
    "filter", "begin", "process", "end", "true", "false",
];
const CSS: &[&str] = &[
    "@media",
    "@import",
    "@keyframes",
    "@font-face",
    "@supports",
    "@charset",
    "color",
    "background",
    "background-color",
    "margin",
    "padding",
    "border",
    "display",
    "position",
    "width",
    "height",
    "font-size",
    "font-family",
    "font-weight",
    "line-height",
    "text-align",
    "flex",
    "grid",
    "gap",
    "top",
    "right",
    "bottom",
    "left",
    "overflow",
    "opacity",
    "z-index",
    "content",
    "cursor",
    "transition",
    "transform",
    "animation",
    "justify-content",
    "align-items",
    "flex-direction",
    "box-sizing",
    "min-width",
    "max-width",
    "min-height",
    "max-height",
];
const SASS: &[&str] = &[
    "@use",
    "@forward",
    "@import",
    "@mixin",
    "@include",
    "@function",
    "@return",
    "@extend",
    "@if",
    "@else",
    "@each",
    "@for",
    "@while",
    "@error",
    "@warn",
    "@debug",
    "@at-root",
];
const VUE: &[&str] = &["template", "script", "style", "div", "span", "button", "input", "img", "slot", "component", "router-link"];
const DOCKERFILE: &[&str] = &[
    "FROM",
    "RUN",
    "CMD",
    "LABEL",
    "EXPOSE",
    "ENV",
    "ADD",
    "COPY",
    "ENTRYPOINT",
    "VOLUME",
    "USER",
    "WORKDIR",
    "ARG",
    "ONBUILD",
    "STOPSIGNAL",
    "HEALTHCHECK",
    "SHELL",
];
const MAKE: &[&str] = &["include", "ifeq", "ifneq", "ifdef", "ifndef", "else", "endif", "define", "endef", "export", "unexport", "override"];
const BATCH: &[&str] = &["@echo", "echo", "set", "if", "else", "goto", "call", "for", "in", "do", "exist", "not", "defined", "rem", "exit", "pause"];
const JSON: &[&str] = &["true", "false", "null"];
const TOML: &[&str] = &["true", "false"];
const YAML: &[&str] = &["true", "false", "null", "yes", "no"];

/// The word being typed, when the caret is at its end and it can start a suggestion.
pub fn prefix(language: Language, text: &str, caret: usize) -> Option<&str> {
    let byte = char_to_byte(text, caret);
    if text[byte..].chars().next().is_some_and(|c| word_char(language, c)) {
        return None;
    }
    let mut start = byte;
    for (index, c) in text[..byte].char_indices().rev() {
        if !word_char(language, c) {
            break;
        }
        start = index;
    }
    if start == byte {
        return None;
    }
    let word = &text[start..byte];
    let first = word.chars().next()?;
    (first.is_ascii_alphabetic() || matches!(first, '_' | '$' | '@')).then_some(word)
}

/// Up to [`MAX_SUGGESTIONS`] words that continue `prefix`. Language words come first.
pub fn suggest(language: Language, file_words: &[String], prefix: &str) -> Vec<String> {
    let mut out = Vec::new();
    each_keyword(language, |word| push_match(&mut out, word, prefix));
    for word in file_words {
        push_match(&mut out, word, prefix);
        if out.len() == MAX_SUGGESTIONS {
            break;
        }
    }
    out
}

/// Words already written in `text`, in the order they appear.
pub fn file_words(language: Language, text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut word = String::new();
    for (n, c) in text.chars().enumerate() {
        if n >= SCAN_CHARS {
            break;
        }
        if word_char(language, c) {
            word.push(c);
            continue;
        }
        keep_word(&mut out, &mut seen, &word);
        word.clear();
    }
    keep_word(&mut out, &mut seen, &word);
    out
}

fn keep_word(out: &mut Vec<String>, seen: &mut std::collections::HashSet<String>, word: &str) {
    if word.chars().count() < 2 || word.chars().all(|c| c.is_ascii_digit()) || !seen.insert(word.to_owned()) {
        return;
    }
    out.push(word.to_owned());
}

fn push_match(out: &mut Vec<String>, word: &str, prefix: &str) {
    if out.len() == MAX_SUGGESTIONS || out.iter().any(|have| have == word) || !continues(word, prefix) {
        return;
    }
    out.push(word.to_owned());
}

/// `word` is longer than `prefix` and starts with it, ignoring ASCII case.
fn continues(word: &str, prefix: &str) -> bool {
    let mut rest = word.chars();
    for c in prefix.chars() {
        let Some(next) = rest.next() else { return false };
        if !next.eq_ignore_ascii_case(&c) {
            return false;
        }
    }
    rest.next().is_some()
}

fn word_char(language: Language, c: char) -> bool {
    c.is_ascii_alphanumeric()
        || c == '_'
        || c == '$'
        || (matches!(language, Language::Css | Language::Scss | Language::Batch) && c == '@')
        || (matches!(language, Language::Css | Language::Scss) && c == '-')
}

fn char_to_byte(text: &str, chars: usize) -> usize {
    text.char_indices().nth(chars).map_or(text.len(), |(index, _)| index)
}

fn each_keyword(language: Language, mut push: impl FnMut(&str)) {
    match language {
        Language::Rust => RUST.iter().for_each(|word| push(word)),
        Language::Python => PYTHON.iter().for_each(|word| push(word)),
        Language::JavaScript => JS.iter().for_each(|word| push(word)),
        Language::TypeScript | Language::Tsx => {
            JS.iter().for_each(|word| push(word));
            TS_EXTRA.iter().for_each(|word| push(word));
        }
        Language::Java => JAVA.iter().for_each(|word| push(word)),
        Language::Cpp => CPP.iter().for_each(|word| push(word)),
        Language::Kotlin => KOTLIN.iter().for_each(|word| push(word)),
        Language::Swift => SWIFT.iter().for_each(|word| push(word)),
        Language::Php => PHP.iter().for_each(|word| push(word)),
        Language::CSharp => CSHARP.iter().for_each(|word| push(word)),
        Language::Powershell => POWERSHELL.iter().for_each(|word| push(word)),
        Language::Css => CSS.iter().for_each(|word| push(word)),
        Language::Scss => {
            CSS.iter().for_each(|word| push(word));
            SASS.iter().for_each(|word| push(word));
        }
        Language::Vue => {
            JS.iter().for_each(|word| push(word));
            VUE.iter().for_each(|word| push(word));
        }
        Language::Dockerfile => DOCKERFILE.iter().for_each(|word| push(word)),
        Language::Make => MAKE.iter().for_each(|word| push(word)),
        Language::Batch => BATCH.iter().for_each(|word| push(word)),
        Language::Json => JSON.iter().for_each(|word| push(word)),
        Language::Toml => TOML.iter().for_each(|word| push(word)),
        Language::Yaml => YAML.iter().for_each(|word| push(word)),
        Language::Bash | Language::Zsh | Language::Fish => SHELL.iter().for_each(|word| push(word)),
        Language::Go => GO.iter().for_each(|word| push(word)),
        Language::Ruby => RUBY.iter().for_each(|word| push(word)),
        Language::Lua => LUA.iter().for_each(|word| push(word)),
        Language::Sql => SQL.iter().for_each(|word| push(word)),
        Language::C | Language::ObjC => CPP.iter().for_each(|word| push(word)),
        // The rest offer the words already in the file.
        _ => {}
    }
}

const SHELL: &[&str] = &[
    "if", "then", "else", "elif", "fi", "case", "esac", "for", "while", "until", "do", "done", "function", "return", "local", "export", "readonly",
    "declare", "source", "echo", "printf", "read", "shift", "exit", "trap", "eval", "exec", "set", "unset", "test", "true", "false", "break",
    "continue", "select", "in",
];

const GO: &[&str] = &[
    "break",
    "case",
    "chan",
    "const",
    "continue",
    "default",
    "defer",
    "else",
    "fallthrough",
    "for",
    "func",
    "go",
    "goto",
    "if",
    "import",
    "interface",
    "map",
    "package",
    "range",
    "return",
    "select",
    "struct",
    "switch",
    "type",
    "var",
    "nil",
    "true",
    "false",
    "string",
    "int",
    "error",
    "bool",
    "byte",
    "rune",
    "float64",
    "append",
    "make",
    "len",
    "cap",
    "panic",
    "recover",
];

const RUBY: &[&str] = &[
    "alias",
    "and",
    "begin",
    "break",
    "case",
    "class",
    "def",
    "defined?",
    "do",
    "else",
    "elsif",
    "end",
    "ensure",
    "false",
    "for",
    "if",
    "in",
    "module",
    "next",
    "nil",
    "not",
    "or",
    "redo",
    "rescue",
    "retry",
    "return",
    "self",
    "super",
    "then",
    "true",
    "undef",
    "unless",
    "until",
    "when",
    "while",
    "yield",
    "require",
    "require_relative",
    "attr_accessor",
    "attr_reader",
    "puts",
];

const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if", "in", "local", "nil", "not", "or", "repeat", "return",
    "then", "true", "until", "while", "require", "print", "pairs", "ipairs", "table", "string",
];

const SQL: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "INSERT",
    "INTO",
    "VALUES",
    "UPDATE",
    "SET",
    "DELETE",
    "CREATE",
    "TABLE",
    "VIEW",
    "INDEX",
    "DROP",
    "ALTER",
    "JOIN",
    "LEFT",
    "RIGHT",
    "INNER",
    "OUTER",
    "ON",
    "GROUP",
    "BY",
    "ORDER",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "DISTINCT",
    "UNION",
    "AS",
    "AND",
    "OR",
    "NOT",
    "NULL",
    "IS",
    "IN",
    "LIKE",
    "BETWEEN",
    "EXISTS",
    "PRIMARY",
    "KEY",
    "FOREIGN",
    "REFERENCES",
    "DEFAULT",
    "COUNT",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_is_the_word_ending_at_the_caret() {
        let text = "fn main() {\n";
        assert_eq!(prefix(Language::Rust, text, 2), Some("fn"));
        assert_eq!(prefix(Language::Rust, "f", 1), Some("f"));
        assert!(prefix(Language::Rust, text, 1).is_none());
        assert!(prefix(Language::Rust, text, 0).is_none());
        assert_eq!(prefix(Language::Rust, "foo bar", 3), Some("foo"));
    }

    #[test]
    fn rust_keywords_and_file_words_continue_the_prefix() {
        let words = file_words(Language::Rust, "fn widget() { widget }\n");
        assert_eq!(suggest(Language::Rust, &words, "f"), ["fn", "for", "false"]);
        assert!(suggest(Language::Rust, &words, "fn").is_empty());
        assert_eq!(suggest(Language::Rust, &words, "wi"), ["widget"]);
    }

    #[test]
    fn scss_at_rules_and_hyphenated_properties_are_words() {
        assert_eq!(prefix(Language::Scss, "@imp", 4), Some("@imp"));
        assert!(suggest(Language::Scss, &[], "@imp").contains(&"@import".to_string()));
        assert_eq!(prefix(Language::Scss, "font-si", 7), Some("font-si"));
        assert!(suggest(Language::Scss, &[], "font-si").contains(&"font-size".to_string()));
    }
}
