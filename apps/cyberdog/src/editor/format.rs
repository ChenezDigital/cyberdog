//! Format Document: each line indented again by the code's own structure, with the user's indent
//! (spaces or tabs, and how many), trailing spaces dropped and a newline at the end. Only the
//! indentation changes, never the code itself; what must stay as it is (multi-line strings,
//! heredocs, `<pre>` and `<script>` content) does.
//!
//! - Brackets ([`Braces`]): C, C++, JavaScript, TypeScript, Java, C#, Rust, Go, Kotlin, Swift,
//!   PHP, CSS, Dart, Scala, Groovy, Zig, Solidity, Protocol Buffers, HCL, Nix, TOML…: the depth of
//!   `{ [ (`, with `case` labels, method chains and preprocessor lines placed as their styles do;
//!   in JavaScript and TSX, JSX elements nest too (their attributes one in, their children one in).
//! - Keyword blocks ([`Words`]): shell, Fish, Ruby, Lua, Elixir, Julia, CMake, Vim script, Meson,
//!   Verilog: `then … fi`, `do … done`, `case … esac`, `def … end`, `function … end`.
//! - Tags ([`markup`]): XML, HTML, Vue: element nesting (HTML's unclosed `<li>` and `<p>` too),
//!   and a `<style>` or `<script>` element's CSS or JavaScript by its brackets, under its tag.
//! - SQL ([`sql`]): clauses level with their statement and the rest of it one further in,
//!   subqueries and lists inside their brackets, `CASE … END`, and PL/pgSQL blocks in a function's
//!   `$tag$ … $tag$` body (`DECLARE`, `BEGIN … END`, `IF … END IF`, `LOOP … END LOOP`).
//! - Indentation that is the code ([`rescale`]): Python, YAML, Haskell, F#, Elm, Starlark…: the
//!   file's own step (2, 4, a tab) rescaled to the user's.
//! - Anything else: trailing spaces and leading tabs only. Patches and Markdown, where trailing
//!   spaces mean something, are left as they are.

use super::syntax::Language;

/// How one line comes out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    /// As it was, to the byte (inside a multi-line string or a heredoc).
    Keep,
    /// `depth` indents, then `extra` spaces (alignment kept), then the line's text.
    At { depth: usize, extra: usize },
    /// Kept where it was relative to the line it goes with (arguments aligned under a bracket, a
    /// comment's text), which was `from` columns in and is now `depth` indents; one indent further
    /// when it was less than `at_least` columns further in than that line.
    Relative { depth: usize, from: usize, at_least: usize },
}

/// A line's indentation in columns, a tab `tab` wide.
fn width(line: &str, tab: usize) -> usize {
    line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { tab } else { 1 }).sum()
}

/// The document formatted. `json` pretty-prints JSON that parses.
pub fn document(text: &str, language: Option<Language>, json: bool, tab_size: u8, spaces: bool) -> String {
    if json && let Some(pretty) = super::edit::pretty_json(text, &super::edit::indent_unit(tab_size, spaces)) {
        return pretty;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let tab = usize::from(tab_size.max(1));
    let plan = match language.map(style) {
        Some(Style::Untouched) => return text.to_owned(),
        Some(Style::Braces(braces)) => Some(braces.plan(&lines, tab)),
        Some(Style::Words(words)) => Some(words.plan(&lines, tab)),
        Some(Style::Markup) => Some(markup(&lines, tab)),
        Some(Style::Sql) => Some(sql(&lines, tab)),
        Some(Style::Rescale { python }) => rescale(&lines, tab, python),
        Some(Style::Plain) | None => None,
    };
    // YAML takes no tabs.
    let spaces = spaces || matches!(language, Some(Language::Yaml));
    let unit = super::edit::indent_unit(tab_size, spaces);
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        match plan.as_ref().map(|p| p[i]) {
            Some(Line::Keep) => out.push_str(line),
            Some(Line::At { depth, extra }) => {
                let content = line.trim();
                if !content.is_empty() {
                    for _ in 0..depth {
                        out.push_str(&unit);
                    }
                    out.extend(std::iter::repeat_n(' ', extra));
                    out.push_str(content);
                }
            }
            Some(Line::Relative { depth, from, at_least }) => {
                let content = line.trim();
                if !content.is_empty() {
                    let offset = width(line, tab).saturating_sub(from);
                    let (depth, extra) = if offset < at_least {
                        (depth + 1, 0)
                    } else {
                        // As far in as it was: whole indents, then spaces.
                        (depth + offset / tab, offset % tab)
                    };
                    for _ in 0..depth {
                        out.push_str(&unit);
                    }
                    out.extend(std::iter::repeat_n(' ', extra));
                    out.push_str(content);
                }
            }
            // Indentation left as written: trailing spaces, and leading tabs to spaces when asked.
            None => {
                let trimmed = line.trim_end();
                let indent = trimmed.len() - trimmed.trim_start().len();
                let (lead, rest) = trimmed.split_at(indent);
                if spaces {
                    let width = lead.chars().map(|c| if c == '\t' { tab } else { 1 }).sum::<usize>();
                    out.extend(std::iter::repeat_n(' ', width));
                } else {
                    out.push_str(lead);
                }
                out.push_str(rest);
            }
        }
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

enum Style {
    Braces(Braces),
    Words(Words),
    Markup,
    Sql,
    Rescale {
        /// Triple-quoted strings stay as they are.
        python: bool,
    },
    Plain,
    /// Trailing spaces mean something (a patch's context, Markdown's line break).
    Untouched,
}

fn style(language: Language) -> Style {
    use Language as L;
    let c = Braces { comments: &["//"], block: Some(("/*", "*/")), ..Braces::default() };
    match language {
        L::C | L::Cpp | L::ObjC | L::Glsl => Style::Braces(Braces { cases: Cases::Inside, preprocessor: true, chains: true, ..c }),
        L::JavaScript | L::Tsx => Style::Braces(Braces { cases: Cases::Inside, chains: true, multiline: &["`"], jsx: true, ..c }),
        L::Java | L::TypeScript | L::Dart | L::D | L::Groovy => {
            Style::Braces(Braces { cases: Cases::Inside, chains: true, multiline: &["`", "\"\"\"", "'''"], ..c })
        }
        L::CSharp => Style::Braces(Braces { cases: Cases::Inside, chains: true, preprocessor: true, ..c }),
        L::Kotlin | L::Scala => Style::Braces(Braces { chains: true, multiline: &["\"\"\""], ..c }),
        L::Swift => Style::Braces(Braces { cases: Cases::Aligned, chains: true, multiline: &["\"\"\""], ..c }),
        L::Go => Style::Braces(Braces { cases: Cases::Aligned, chains: true, multiline: &["`"], raw: &["`"], ..c }),
        L::Rust => Style::Braces(Braces { chains: true, multiline: &["\""], lifetimes: true, ..c }),
        L::Php => Style::Braces(Braces { comments: &["//", "#"], cases: Cases::Inside, chains: true, multiline: &["\"", "'"], ..c }),
        L::Css | L::Scss | L::Json | L::Proto | L::Thrift | L::Solidity | L::Zig | L::Kdl | L::Ron | L::Dot | L::DeviceTree => Style::Braces(c),
        L::Capnp | L::Hcl | L::Jq => Style::Braces(Braces { comments: &["#", "//"], ..c }),
        L::Nix => Style::Braces(Braces { comments: &["#"], multiline: &["''"], ..c }),
        L::Toml => Style::Braces(Braces { comments: &["#"], block: None, multiline: &["\"\"\"", "'''"], ..c }),
        L::R => Style::Braces(Braces { comments: &["#"], block: None, multiline: &["\"", "'"], ..c }),
        L::Perl => Style::Braces(Braces { comments: &["#"], block: None, ..c }),
        L::Powershell => Style::Braces(Braces { comments: &["#"], block: Some(("<#", "#>")), multiline: &["@\"", "@'"], ..c }),
        L::GraphQl => Style::Braces(Braces { comments: &["#"], block: None, multiline: &["\"\"\""], ..c }),
        L::Bash | L::Zsh => Style::Words(Words::SHELL),
        L::Fish => Style::Words(Words::FISH),
        L::Ruby => Style::Words(Words::RUBY),
        L::Lua => Style::Words(Words::LUA),
        L::Elixir => Style::Words(Words::ELIXIR),
        L::Julia => Style::Words(Words::JULIA),
        L::CMake => Style::Words(Words::CMAKE),
        L::Vim => Style::Words(Words::VIM),
        L::Meson => Style::Words(Words::MESON),
        L::Verilog => Style::Words(Words::VERILOG),
        L::Xml | L::Html | L::Vue => Style::Markup,
        L::Sql => Style::Sql,
        L::Python | L::Starlark => Style::Rescale { python: true },
        L::Yaml | L::Haskell | L::Elm | L::FSharp | L::SshConfig | L::Nginx => Style::Rescale { python: false },
        L::Diff | L::Markdown => Style::Untouched,
        _ => Style::Plain,
    }
}

// ---- brackets --------------------------------------------------------------------------------

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Cases {
    #[default]
    None,
    /// C, Java, JavaScript: `case` one in from `switch`, its statements one further.
    Inside,
    /// Go, Swift: `case` level with `switch`, its statements one in.
    Aligned,
}

#[derive(Clone, Copy, Default)]
struct Braces {
    comments: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    /// Strings that may run over lines (left as they are while they do).
    multiline: &'static [&'static str],
    /// Of those, the ones without escapes.
    raw: &'static [&'static str],
    cases: Cases,
    /// `#include`, `#if`… at the margin.
    preprocessor: bool,
    /// A line starting with `.` continues the call before it, one in.
    chains: bool,
    /// `'a` is a lifetime, not a character.
    lifetimes: bool,
    /// JSX: `<Tag …>` opens an element whose children are text, `{…}` and other elements.
    jsx: bool,
}

/// Where a scan is between lines.
#[derive(Clone, Default, PartialEq, Eq)]
enum Inside {
    #[default]
    Code,
    Comment,
    /// In a string closed by this.
    Str(&'static str),
}

impl Braces {
    fn plan(&self, lines: &[&str], tab: usize) -> Vec<Line> {
        let mut out: Vec<Line> = Vec::with_capacity(lines.len());
        // Each open bracket, by the level of the line it was opened on: a line inside is one in
        // from there, however many brackets that line opened (`f(|x| {` is one level).
        let mut open: Vec<Open> = Vec::new();
        let mut inside = Inside::Code;
        // Brackets open around a switch's `case` labels (Inside style), innermost last.
        let mut cases: Vec<usize> = Vec::new();
        // The line before ended mid-statement (`=`, `&&`, `=>`…).
        let mut continued = false;
        // Where the statement began: its level now and its width before.
        let mut statement = (0, 0);
        // The line before: a chain link (`.x()`), or one that started by closing (`})`).
        let (mut last_chain, mut last_closed): (Option<Line>, Option<usize>) = (None, None);
        // An `if (…)` without a brace: its one statement goes in.
        let mut single = false;
        // A block comment's first line: its level now and its width before.
        let mut comment = (0, 0);
        // A preprocessor line ended with `\`.
        let mut macro_continues = false;
        for line in lines {
            let trimmed = line.trim();
            let level = open.last().map_or(0, |o| o.level + 1);
            match inside {
                Inside::Str(_) => {
                    out.push(Line::Keep);
                    let (end, _) = self.scan(line, &mut open, level, &mut inside);
                    continued = inside == Inside::Code && end.is_some_and(continues);
                    continue;
                }
                Inside::Comment => {
                    // ` * ` lines one space in from `/*`; the comment's other text where it was.
                    let star = trimmed.starts_with('*') && width(line, tab) <= comment.1;
                    out.push(if star {
                        Line::At { depth: comment.0, extra: 1 }
                    } else {
                        Line::Relative { depth: comment.0, from: comment.1, at_least: 0 }
                    });
                    self.scan(line, &mut open, level, &mut inside);
                    continue;
                }
                Inside::Code => {}
            }
            if trimmed.is_empty() {
                out.push(Line::At { depth: 0, extra: 0 });
                continue;
            }
            if macro_continues {
                // A macro's lines after `\`: as written.
                out.push(Line::Keep);
                macro_continues = trimmed.ends_with('\\');
                continue;
            }
            if self.preprocessor && trimmed.starts_with('#') {
                out.push(Line::At { depth: 0, extra: 0 });
                macro_continues = trimmed.ends_with('\\');
                continue;
            }
            // A line that starts by closing goes back to the line its bracket was opened on: `)`,
            // and in JSX an end tag, or the `>` or `/>` that ends a tag's attributes.
            let kind = open.last().map(|o| o.kind);
            let closes = trimmed.starts_with([')', ']', '}'])
                || (self.jsx && kind == Some(Bracket::Element) && trimmed.starts_with("</"))
                || (self.jsx && kind == Some(Bracket::Tag) && trimmed.starts_with(['>', '/']));
            // JSX's attributes and children: one in from their tag, whatever the line says.
            let markup = self.jsx && kind.is_some_and(|k| k != Bracket::Code);
            let mut shown = if closes { open.last().map_or(0, |o| o.level) } else { level };
            while cases.last().is_some_and(|at| open.len() < *at) {
                cases.pop();
            }
            let label = trimmed.starts_with("case ") || trimmed.starts_with("default:") || trimmed.starts_with("default :");
            match self.cases {
                // Labels one in from `switch`, their statements one further.
                Cases::Inside if !closes => {
                    if label {
                        if cases.last() != Some(&open.len()) {
                            cases.push(open.len());
                        }
                    } else if cases.last() == Some(&open.len()) {
                        shown += 1;
                    }
                }
                Cases::Aligned if label => shown = shown.saturating_sub(1),
                _ => {}
            }
            let chain = self.chains && trimmed.starts_with('.') && !trimmed.starts_with("..");
            let aligned = open.last().and_then(|o| o.anchor).filter(|_| !closes);
            let placed = if markup {
                Line::At { depth: shown, extra: 0 }
            } else if chain {
                // Links of one chain line up; after `})` they start level with it.
                match (last_chain, last_closed) {
                    (Some(link), _) => link,
                    (None, Some(closed)) => Line::At { depth: closed, extra: 0 },
                    (None, None) => Line::At { depth: statement.0 + 1, extra: 0 },
                }
            } else if let Some((depth, from)) = aligned {
                Line::Relative { depth, from, at_least: 1 }
            } else if (continued || starts_with_operator(trimmed)) && !trimmed.starts_with('{') && !closes {
                // A statement's next line: one in from its first.
                Line::At { depth: statement.0 + 1, extra: 0 }
            } else if single && !trimmed.starts_with('{') && !closes {
                Line::At { depth: shown + 1, extra: 0 }
            } else {
                Line::At { depth: shown, extra: 0 }
            };
            out.push(placed);
            let here = match placed {
                Line::At { depth, .. } => depth,
                Line::Relative { depth, from, at_least } => {
                    let offset = width(line, tab).saturating_sub(from);
                    if offset < at_least { depth + 1 } else { depth + offset / tab }
                }
                Line::Keep => shown,
            };
            if !continued && !chain && !starts_with_operator(trimmed) {
                statement = (here, width(line, tab));
            }
            let (end, fewest) = self.scan(line, &mut open, here, &mut inside);
            // Brackets this line left open with code after them: what follows lines up under them.
            if let Some(code) = end {
                for o in open.iter_mut().skip(fewest) {
                    if o.at + 1 < code.len() && o.anchor.is_none() {
                        o.anchor = Some((here, width(line, tab)));
                    }
                }
            }
            if inside == Inside::Comment {
                comment = (here, width(line, tab));
            }
            last_chain = chain.then_some(placed);
            last_closed = closes.then_some(here);
            // Mid-statement at its end, with no bracket left open for the next line (never in
            // JSX's text).
            let markup = self.jsx && open.last().is_some_and(|o| o.kind != Bracket::Code);
            continued = open.len() <= fewest && inside == Inside::Code && end.is_some_and(continues) && !label && !markup;
            single = inside == Inside::Code && end.is_some_and(braceless) && !markup;
        }
        out
    }

    /// The brackets of one line (outside strings and comments) opened at `level` or closed, and a
    /// string or a comment that runs on to the next line. Returns the line's code, up to its end
    /// or a comment.
    fn scan<'a>(&self, line: &'a str, open: &mut Vec<Open>, level: usize, inside: &mut Inside) -> (Option<&'a str>, usize) {
        let bytes = line.as_bytes();
        let mut i = 0;
        let mut code_end = None;
        // The fewest brackets open during the line: those after it were opened on it.
        let mut fewest = open.len();
        // A bracket opened after the line closed one from an earlier line belongs with that one's
        // line (`if (a &&` … `b) {`: the block is the `if`'s).
        let mut level = level;
        while i < bytes.len() {
            let rest = &line[i..];
            match inside.clone() {
                Inside::Comment => {
                    let end = self.block.map_or("*/", |b| b.1);
                    match rest.find(end) {
                        Some(at) => {
                            *inside = Inside::Code;
                            i += at + end.len();
                        }
                        None => break,
                    }
                }
                Inside::Str(close) => {
                    if !self.raw.contains(&close) && bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if rest.starts_with(close) {
                        *inside = Inside::Code;
                        i += close.len();
                        code_end = Some(i);
                    } else {
                        i += rest.chars().next().map_or(1, char::len_utf8);
                    }
                }
                Inside::Code => {
                    if self.jsx
                        && let Some(step) = jsx(line, i, open, &mut level, &mut fewest)
                    {
                        if !rest[..step].trim().is_empty() {
                            code_end = Some(i + step);
                        }
                        i += step;
                        continue;
                    }
                    if self.comments.iter().any(|c| rest.starts_with(c)) {
                        break;
                    }
                    if let Some((start, _)) = self.block
                        && rest.starts_with(start)
                    {
                        *inside = Inside::Comment;
                        i += start.len();
                        continue;
                    }
                    if let Some(opening) = self.multiline.iter().filter(|m| rest.starts_with(**m)).max_by_key(|m| m.len()) {
                        // `@"` closes with `"@`; the others with themselves.
                        let close: &'static str = match *opening {
                            "@\"" => "\"@",
                            "@'" => "'@",
                            other => other,
                        };
                        *inside = Inside::Str(close);
                        i += opening.len();
                        code_end = Some(i);
                        continue;
                    }
                    match bytes[i] {
                        b'"' | b'`' => {
                            let close = if bytes[i] == b'"' { "\"" } else { "`" };
                            *inside = Inside::Str(close);
                        }
                        b'\'' => {
                            if !self.lifetimes || char_literal(rest) {
                                *inside = Inside::Str("'");
                            }
                        }
                        b'{' | b'[' | b'(' => open.push(Open { level, at: i, anchor: None, kind: Bracket::Code }),
                        b'}' | b']' | b')' => {
                            if let Some(closed) = open.pop() {
                                level = level.min(closed.level);
                            }
                            fewest = fewest.min(open.len());
                        }
                        _ => {}
                    }
                    let width = rest.chars().next().map_or(1, char::len_utf8);
                    if !bytes[i].is_ascii_whitespace() {
                        code_end = Some(i + width);
                    }
                    i += width;
                }
            }
        }
        // A one-line string not closed (a stray quote) ends with its line.
        if let Inside::Str(close) = inside
            && !self.multiline.contains(close)
        {
            *inside = Inside::Code;
        }
        (code_end.map(|end| &line[..end]), fewest)
    }
}

/// A bracket open: the level of the line it was opened on, where on that line, and when code
/// followed it there, that line (its level now, its width before) for the lines that follow to
/// line up under.
#[derive(Clone, Copy)]
struct Open {
    level: usize,
    at: usize,
    anchor: Option<(usize, usize)>,
    kind: Bracket,
}

/// What is open: a bracket, or in JSX a tag's attributes (`<a` … `>`) or an element's children
/// (`>` … `</a>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bracket {
    Code,
    Tag,
    Element,
}

/// JSX at `i` in `line`: a tag opened, its attributes ended, an end tag, or a child's text
/// (anything but `{`). How far it goes; `None` for code to read as code.
fn jsx(line: &str, i: usize, open: &mut Vec<Open>, level: &mut usize, fewest: &mut usize) -> Option<usize> {
    let rest = &line[i..];
    match open.last().map(|o| o.kind) {
        Some(Bracket::Element) => {
            if rest.starts_with("</") {
                if let Some(at) = open.iter().rposition(|o| o.kind == Bracket::Element) {
                    close(open, at, level, fewest);
                }
                return Some(rest.find('>').map_or(rest.len(), |at| at + 1));
            }
            if rest.starts_with('{') {
                return None;
            }
            if let Some(step) = tag(rest, open, *level, i) {
                return Some(step);
            }
            Some(rest.chars().next().map_or(1, char::len_utf8))
        }
        Some(Bracket::Tag) => {
            if rest.starts_with("/>") {
                close(open, open.len() - 1, level, fewest);
                return Some(2);
            }
            if rest.starts_with('>') {
                let tag_level = open.last().map_or(*level, |o| o.level);
                close(open, open.len() - 1, level, fewest);
                open.push(Open { level: tag_level, at: i, anchor: None, kind: Bracket::Element });
                return Some(1);
            }
            None
        }
        _ => {
            if !jsx_may_start(&line[..i]) {
                return None;
            }
            tag(rest, open, *level, i)
        }
    }
}

/// What's open from `at` on, closed: what opens after it on the line goes with the line it was opened on.
fn close(open: &mut Vec<Open>, at: usize, level: &mut usize, fewest: &mut usize) {
    if let Some(closed) = open.get(at) {
        *level = (*level).min(closed.level);
    }
    open.truncate(at);
    *fewest = (*fewest).min(open.len());
}

/// A tag starting `rest` (`<a`, `<Foo.Bar`, or a fragment's `<>`), opened; not a type's `<T,>`.
fn tag(rest: &str, open: &mut Vec<Open>, level: usize, at: usize) -> Option<usize> {
    if rest.starts_with("<>") {
        open.push(Open { level, at: at + 1, anchor: None, kind: Bracket::Element });
        return Some(2);
    }
    let name = rest.strip_prefix('<')?;
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_' || c == '$') {
        return None;
    }
    let len: usize = name.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | ':' | '-')).map(char::len_utf8).sum();
    let after = name[len..].trim_start();
    if after.starts_with(',') || after.starts_with("extends ") {
        return None;
    }
    open.push(Open { level, at, anchor: None, kind: Bracket::Tag });
    Some(1 + len)
}

/// Whether a `<` after `before` can start JSX rather than compare: at the start, after an
/// operator or bracket, or after `return`.
fn jsx_may_start(before: &str) -> bool {
    let before = before.trim_end();
    match before.chars().last() {
        None => true,
        Some(c) if c.is_alphanumeric() || c == '_' || c == '$' => {
            let word = before.rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).next().unwrap_or_default();
            matches!(word, "return" | "yield" | "await" | "default")
        }
        Some(c) => "([{,=:?&|!>;}".contains(c),
    }
}

/// A line that goes on with the statement before it by starting with an operator.
fn starts_with_operator(line: &str) -> bool {
    ["&&", "||", "+ ", "- ", "* ", "/ ", "% ", "? ", ": ", "| ", "^ ", "??", "== ", "!= ", "<= ", ">= ", "and ", "or "]
        .iter()
        .any(|op| line.starts_with(op))
}

/// `if (…)`, `for (…)`, `while (…)` or `else` with no brace: its statement is on the next line.
fn braceless(code: &str) -> bool {
    let code = code.trim();
    let control =
        ["if ", "if(", "for ", "for(", "while ", "while(", "else if ", "} else if "].iter().any(|k| code.starts_with(k)) && code.ends_with(')');
    control || code == "else" || code == "} else" || code == "do"
}

/// Whether code ending this way goes on on the next line: an assignment, a binary operator, an
/// arrow (not `++`, `--`, `;` or a closing bracket).
fn continues(code: &str) -> bool {
    let code = code.trim_end();
    if code.ends_with("++") || code.ends_with("--") {
        return false;
    }
    ["=", "&&", "||", "?", "=>", "->", " +", " -", " *", " /", " %", " |", " &", " ^", "??"].iter().any(|end| code.ends_with(end))
        && !code.ends_with("==")
}

/// `'x'` or `'\n'` at the start of `text`: a Rust character, not a lifetime.
fn char_literal(text: &str) -> bool {
    let mut chars = text.chars().skip(1);
    match chars.next() {
        Some('\\') => true,
        Some(_) => chars.next() == Some('\''),
        None => false,
    }
}

// ---- keyword blocks --------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Words {
    comment: &'static str,
    quotes: &'static [char],
    /// Open a block when the line starts with them.
    open_first: &'static [&'static str],
    /// Open a block wherever they are.
    open_any: &'static [&'static str],
    /// Close the innermost block (the line goes out with it when it starts with one).
    close: &'static [&'static str],
    /// A block's next part, level with its start (`else`).
    middle: &'static [&'static str],
    /// Like `middle`, but its block is opened again by a word after it (`elif … then`).
    reopen: &'static [&'static str],
    /// `( [ {` are blocks too.
    brackets: bool,
    ignore_case: bool,
    /// The shell's `case … in`, patterns `x)` and `;;`, heredocs and `\` continuations.
    shell: bool,
}

impl Words {
    const BASE: Self = Self {
        comment: "#",
        quotes: &['"', '\''],
        open_first: &[],
        open_any: &[],
        close: &["end"],
        middle: &[],
        reopen: &[],
        brackets: true,
        ignore_case: false,
        shell: false,
    };
    const SHELL: Self = Self {
        open_any: &["then", "do"],
        close: &["fi", "done"],
        middle: &["else"],
        reopen: &["elif"],
        quotes: &['"', '\'', '`'],
        shell: true,
        ..Self::BASE
    };
    const FISH: Self = Self { open_first: &["function", "if", "for", "while", "begin", "switch"], middle: &["else", "case"], ..Self::BASE };
    const RUBY: Self = Self {
        open_first: &["def", "class", "module", "if", "unless", "while", "until", "case", "begin", "for"],
        open_any: &["do"],
        middle: &["else", "elsif", "when", "in", "rescue", "ensure"],
        ..Self::BASE
    };
    const LUA: Self = Self {
        comment: "--",
        open_any: &["function", "do", "then", "repeat"],
        close: &["end", "until"],
        middle: &["else"],
        reopen: &["elseif"],
        ..Self::BASE
    };
    const ELIXIR: Self = Self { open_any: &["do", "fn"], middle: &["else", "rescue", "catch", "after"], ..Self::BASE };
    const JULIA: Self = Self {
        open_first: &["function", "if", "for", "while", "begin", "let", "module", "struct", "macro", "quote", "try", "mutable", "abstract"],
        open_any: &["do"],
        middle: &["else", "elseif", "catch", "finally"],
        ..Self::BASE
    };
    const CMAKE: Self = Self {
        open_first: &["if", "foreach", "while", "function", "macro", "block"],
        close: &["endif", "endforeach", "endwhile", "endfunction", "endmacro", "endblock"],
        middle: &["else", "elseif"],
        ignore_case: true,
        ..Self::BASE
    };
    const VIM: Self = Self {
        comment: "\"",
        quotes: &['\''],
        open_first: &["function", "function!", "if", "for", "while", "try", "augroup"],
        close: &["endfunction", "endfunc", "endif", "endfor", "endwhile", "endtry"],
        middle: &["else", "elseif", "catch", "finally"],
        brackets: false,
        ..Self::BASE
    };
    const MESON: Self = Self { open_first: &["if", "foreach"], close: &["endif", "endforeach"], middle: &["else", "elif"], ..Self::BASE };
    const VERILOG: Self = Self {
        comment: "//",
        quotes: &['"'],
        open_first: &["module", "function", "task", "generate", "case", "casez", "casex", "fork", "class", "interface", "package"],
        open_any: &["begin"],
        close: &["end", "endmodule", "endfunction", "endtask", "endgenerate", "endcase", "join", "endclass", "endinterface", "endpackage"],
        ..Self::BASE
    };

    fn is(&self, list: &[&str], word: &str) -> bool {
        if self.ignore_case { list.iter().any(|w| w.eq_ignore_ascii_case(word)) } else { list.contains(&word) }
    }

    fn plan(&self, lines: &[&str], tab: usize) -> Vec<Line> {
        // Open blocks: a word or a bracket; `case`, and a case pattern's body, for the shell.
        let mut blocks: Vec<Block> = Vec::new();
        // Where the statement began (its level now, its width before), for continuation lines.
        let mut statement = (0, 0);
        let mut out = Vec::with_capacity(lines.len());
        // A string or a heredoc running on, by what ends it.
        let mut quote: Option<char> = None;
        let mut heredoc: Option<(String, bool)> = None;
        let mut continued = false;
        for line in lines {
            if let Some((end, tabs)) = &heredoc {
                out.push(Line::Keep);
                let done = if *tabs { line.trim_start_matches('\t') == end } else { line == end };
                if done {
                    heredoc = None;
                }
                continue;
            }
            if quote.is_some() {
                out.push(Line::Keep);
                quote = self.tokens(line, quote, &mut |_, _| {}).0;
                continue;
            }
            let trimmed = line.trim();
            let mut words: Vec<(String, usize)> = Vec::new();
            let (after, heredoc_end, code_end) = self.tokens(line, None, &mut |w, at| words.push((w.to_owned(), at)));
            let first = words.first().map(|(w, _)| w.as_str()).unwrap_or_default();
            // How the line itself sits.
            let mut shown = blocks.len();
            let in_case = blocks.last().is_some_and(|b| b.kind == "case");
            let pattern = self.shell && in_case && trimmed != "esac" && !trimmed.starts_with(";;") && pattern_end(trimmed).is_some();
            if pattern {
                // At its `case`'s patterns level, `*)` included.
            } else if self.shell && first == "esac" {
                shown = blocks.iter().rposition(|b| b.kind == "case").unwrap_or(shown);
            } else if self.is(self.close, first) || matches!(first, ")" | "]" | "}") || self.is(self.middle, first) || self.is(self.reopen, first) {
                // A block's end, or its next part (`else`): out with its start.
                shown = shown.saturating_sub(1);
            }
            let closes = self.is(self.close, first) || matches!(first, ")" | "]" | "}");
            // A pipeline or a chain going on from the line before.
            let link = trimmed.starts_with("|>") || trimmed.starts_with('.') && !trimmed.starts_with("..") || trimmed.starts_with("&.");
            let aligned = blocks.last().and_then(|b| b.anchor).filter(|_| !closes);
            let placed = if let Some((depth, from)) = aligned {
                Line::Relative { depth, from, at_least: 1 }
            } else if (continued || link) && !closes && !trimmed.is_empty() {
                Line::At { depth: statement.0 + 1, extra: 0 }
            } else {
                Line::At { depth: shown, extra: 0 }
            };
            out.push(placed);
            let here = match placed {
                Line::At { depth, .. } => depth,
                Line::Relative { depth, from, at_least } => {
                    let offset = width(line, tab).saturating_sub(from);
                    if offset < at_least { depth + 1 } else { depth + offset / tab }
                }
                Line::Keep => shown,
            };
            if !continued && !link && !trimmed.is_empty() {
                statement = (here, width(line, tab));
            }
            // The blocks after it.
            let mut fewest = blocks.len();
            let mut skip_pattern = pattern;
            for (i, (word, at)) in words.iter().enumerate() {
                let (w, at) = (word.as_str(), *at);
                if skip_pattern {
                    // The pattern's own `)` (and the `(` some write before it) aren't brackets.
                    if w == ")" {
                        skip_pattern = false;
                        blocks.push(Block::new("pattern", at));
                    }
                    continue;
                }
                if self.shell {
                    match w {
                        "case" => {
                            blocks.push(Block::new("case", at));
                            continue;
                        }
                        "esac" => {
                            while let Some(b) = blocks.pop() {
                                if b.kind == "case" {
                                    break;
                                }
                            }
                            fewest = fewest.min(blocks.len());
                            continue;
                        }
                        ";;" | ";&" | ";;&" => {
                            if blocks.last().is_some_and(|b| b.kind == "pattern") {
                                blocks.pop();
                                fewest = fewest.min(blocks.len());
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                if self.brackets && matches!(w, "(" | "[" | "{") {
                    blocks.push(Block::new("bracket", at));
                } else if (self.brackets && matches!(w, ")" | "]" | "}")) || self.is(self.close, w) || self.is(self.reopen, w) {
                    blocks.pop();
                    fewest = fewest.min(blocks.len());
                } else if self.is(self.middle, w) {
                    // Level with its block's start: the block stays open.
                } else if self.is(self.open_any, w) || (i == 0 && self.is(self.open_first, w)) {
                    // (Elixir's one-line `do:` never gets here: a word before `:` is a key.)
                    blocks.push(Block::new("word", at));
                }
            }
            // Brackets left open with code after them on the line: what follows lines up under them.
            for b in blocks.iter_mut().skip(fewest) {
                if b.kind == "bracket" && b.at + 1 < code_end && b.anchor.is_none() {
                    b.anchor = Some((here, width(line, tab)));
                }
            }
            let code = line[..code_end].trim_end();
            continued = if self.shell {
                code.ends_with('\\') || code.ends_with("&&") || code.ends_with("||") || code.ends_with('|')
            } else {
                blocks.len() <= fewest
                    && ["..", "+", "-", "*", "/", "=", ",", "&&", "||", "\\", " and", " or", " not"].iter().any(|end| code.ends_with(end))
                    && !code.ends_with("--")
                    && !code.ends_with("->")
            };
            quote = after;
            if let Some(end) = heredoc_end {
                heredoc = Some(end);
            }
        }
        out
    }

    /// The words and brackets of a line, outside strings and comments, given to `each`. Returns the
    /// quote a string runs on to the next line in, and the end of a heredoc the line starts.
    fn tokens(&self, line: &str, mut quote: Option<char>, each: &mut dyn FnMut(&str, usize)) -> (Option<char>, Option<(String, bool)>, usize) {
        let chars: Vec<(usize, char)> = line.char_indices().collect();
        let mut heredoc = None;
        let mut i = 0;
        // Just after the last code on the line (before a comment).
        let mut code_end = 0;
        while i < chars.len() {
            let (at, c) = chars[i];
            let comment = quote.is_none()
                && line[at..].starts_with(self.comment)
                && !line[at..].starts_with("#{")
                && (at == 0 || line[..at].ends_with([' ', '\t', ';']));
            if comment {
                break;
            }
            if !c.is_whitespace() {
                code_end = at + c.len_utf8();
            }
            if let Some(q) = quote {
                if c == '\\' && q != '\'' {
                    i += 2;
                    continue;
                }
                if c == q {
                    quote = None;
                }
                i += 1;
                continue;
            }
            let rest = &line[at..];
            if self.shell && rest.starts_with("<<") && !rest.starts_with("<<<") {
                let spec = rest[2..].trim_start();
                let tabs = spec.starts_with('-');
                let word: String = spec
                    .trim_start_matches('-')
                    .trim_start()
                    .chars()
                    .filter(|c| !matches!(c, '\'' | '"' | '\\'))
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect();
                if !word.is_empty() {
                    heredoc = Some((word, tabs));
                }
            }
            if self.quotes.contains(&c) {
                quote = Some(c);
                i += 1;
                continue;
            }
            if matches!(c, '(' | ')' | '[' | ']' | '{' | '}') {
                // `${x}` and `$(…)` in the shell are words, not blocks: they close on the line.
                each(&line[at..at + 1], at);
                i += 1;
                continue;
            }
            if self.shell && c == ';' {
                let run: String = chars[i..].iter().map(|(_, c)| *c).take_while(|c| matches!(c, ';' | '&')).collect();
                if run.starts_with(";;") || run == ";&" {
                    each(&run, at);
                }
                i += run.chars().count().max(1);
                continue;
            }
            if c.is_alphanumeric() || c == '_' || (c == '!' && i > 0) {
                let start = at;
                let mut j = i + 1;
                while j < chars.len() && (chars[j].1.is_alphanumeric() || chars[j].1 == '_' || chars[j].1 == '!') {
                    j += 1;
                }
                let end = chars.get(j).map_or(line.len(), |(a, _)| *a);
                // A word only on its own: not `x.end`, `:do`, `do:` keys or `$do`.
                let before = line[..start].chars().next_back();
                let after = line[end..].chars().next();
                let keyword = !matches!(before, Some('.' | ':' | '$' | '@' | '-')) && !matches!(after, Some(':' | '=' | '-'));
                if keyword {
                    each(&line[start..end], start);
                }
                i = j;
                continue;
            }
            i += 1;
        }
        // A single-quoted shell string may run on; other quotes too. Elsewhere `'` closes on its line.
        if quote == Some('\'') && !self.shell {
            quote = None;
        }
        (quote, heredoc, code_end)
    }
}

/// An open block of [`Words`]: what opened it (`word`, `bracket`, the shell's `case` and
/// `pattern`), where on its line, and, for a bracket with code after it there, that line (its
/// level now, its width before) for the lines that follow to line up under.
#[derive(Clone, Copy)]
struct Block {
    kind: &'static str,
    at: usize,
    anchor: Option<(usize, usize)>,
}

impl Block {
    fn new(kind: &'static str, at: usize) -> Self {
        Self { kind, at, anchor: None }
    }
}

/// Where a shell `case` pattern's `)` is (`a|b)`, `(x)`, `*)`, `"a b")`), outside quotes; `None`
/// for a line that isn't a pattern (a command has words apart, not joined by `|`).
fn pattern_end(line: &str) -> Option<usize> {
    let body = line.strip_prefix('(').unwrap_or(line);
    let offset = line.len() - body.len();
    let mut quote = None;
    for (i, c) in body.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, ')') => return Some(offset + i),
            (None, ' ' | '\t') => {
                let (before, after) = (body[..i].trim_end(), body[i..].trim_start());
                if !(before.ends_with('|') || after.starts_with('|') || after.starts_with(')')) {
                    return None;
                }
            }
            (None, '(' | ';' | '=' | '$') => return None,
            _ => {}
        }
    }
    None
}

// ---- SQL -------------------------------------------------------------------------------------

/// Words that start a clause: such a line is level with its statement; the statement's other lines
/// are one indent further in. `ON` counts only before `CONFLICT`, `WHEN` only outside `CASE`.
const SQL_CLAUSES: &[&str] = &[
    "SELECT",
    "FROM",
    "WHERE",
    "GROUP",
    "HAVING",
    "ORDER",
    "LIMIT",
    "OFFSET",
    "FETCH",
    "UNION",
    "INTERSECT",
    "EXCEPT",
    "WINDOW",
    "RETURNING",
    "VALUES",
    "SET",
    "WITH",
    "INSERT",
    "UPDATE",
    "DELETE",
    "MERGE",
    "USING",
    "WHEN",
    "JOIN",
    "INNER",
    "LEFT",
    "RIGHT",
    "FULL",
    "CROSS",
    "NATURAL",
    "CREATE",
    "ALTER",
    "DROP",
    "GRANT",
    "REVOKE",
    "TRUNCATE",
    "COMMENT",
    "RETURNS",
    "LANGUAGE",
    "AS",
    "INTO",
    "BEGIN",
    "COMMIT",
    "ROLLBACK",
    "COPY",
    "EXPLAIN",
    "CALL",
    "DO",
];

/// Words that make a bracket's inside a query of its own rather than a list.
const SQL_QUERIES: &[&str] = &["SELECT", "WITH", "VALUES", "INSERT", "UPDATE", "DELETE"];

/// What a SQL line can be inside: the file itself, a bracket (a query in it, a list, or not known
/// until the next line), `CASE … END`, a function's `$tag$` body, and that body's PL/pgSQL blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SqlKind {
    File,
    Bracket(Option<bool>),
    Case,
    Dollar(String),
    Declare,
    Begin,
    If,
    Loop,
}

/// An open [`SqlKind`]: the indent of the line it opened on, and whether a statement inside it has
/// begun (its next lines, unless they start a clause, go one further in).
struct SqlFrame {
    kind: SqlKind,
    open: usize,
    started: bool,
}

impl SqlFrame {
    fn new(kind: SqlKind, open: usize) -> Self {
        Self { kind, open, started: false }
    }

    /// Where its statements' first lines go: a function's body level with the statement it is in.
    fn base(&self) -> usize {
        match self.kind {
            SqlKind::File => 0,
            SqlKind::Dollar(_) => self.open,
            _ => self.open + 1,
        }
    }
}

/// One piece of a SQL line outside strings and comments: a word (upper case), a bracket, `;`, or a
/// `$tag$` dollar quote.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SqlToken {
    Word(String),
    Open,
    Close,
    End,
    Dollar(String),
}

/// What runs on from one line to the next: a string, or a block comment (with the indent and the
/// width of the line it began on, for its other lines to keep their place against it).
#[derive(Clone, Copy, PartialEq, Eq)]
enum SqlCarry {
    None,
    String,
    Comment { depth: usize, from: usize },
}

/// The tokens of `line`, carrying a string or a comment in from the line before; and what runs on.
fn sql_tokens(line: &str, mut carry: SqlCarry) -> (Vec<SqlToken>, SqlCarry) {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        let rest = &line[at..];
        match carry {
            SqlCarry::String => {
                if c == '\'' {
                    if rest.starts_with("''") {
                        i += 2;
                        continue;
                    }
                    carry = SqlCarry::None;
                }
                i += 1;
                continue;
            }
            SqlCarry::Comment { .. } => {
                if rest.starts_with("*/") {
                    carry = SqlCarry::None;
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            SqlCarry::None => {}
        }
        if rest.starts_with("--") {
            break;
        }
        if rest.starts_with("/*") {
            carry = SqlCarry::Comment { depth: 0, from: 0 };
            i += 2;
            continue;
        }
        match c {
            '\'' => carry = SqlCarry::String,
            '"' => {
                // A quoted name, to its closing quote on this line: a word, though never a keyword.
                i += 1;
                while i < chars.len() && chars[i].1 != '"' {
                    i += 1;
                }
                out.push(SqlToken::Word("\"".to_owned()));
            }
            '(' => out.push(SqlToken::Open),
            ')' => out.push(SqlToken::Close),
            ';' => out.push(SqlToken::End),
            '$' => {
                // `$tag$` or `$$`; `$1` is a parameter.
                let tag: String = rest[1..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
                if rest[1 + tag.len()..].starts_with('$') && !tag.starts_with(|c: char| c.is_ascii_digit()) {
                    out.push(SqlToken::Dollar(tag.clone()));
                    i += tag.chars().count() + 2;
                    continue;
                }
            }
            c if c.is_alphabetic() || c == '_' => {
                let mut j = i;
                while j < chars.len() && (chars[j].1.is_alphanumeric() || chars[j].1 == '_') {
                    j += 1;
                }
                let end = chars.get(j).map_or(line.len(), |(a, _)| *a);
                out.push(SqlToken::Word(line[at..end].to_ascii_uppercase()));
                i = j;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    (out, carry)
}

fn sql(lines: &[&str], tab: usize) -> Vec<Line> {
    let mut stack = vec![SqlFrame::new(SqlKind::File, 0)];
    let mut out = Vec::with_capacity(lines.len());
    let mut carry = SqlCarry::None;
    // The last line of code began with `)` and ended with `,`: the next is its sibling (a CTE's).
    let mut sibling = false;
    for line in lines {
        match carry {
            SqlCarry::String => {
                out.push(Line::Keep);
                carry = sql_tokens(line, carry).1;
                continue;
            }
            SqlCarry::Comment { depth, from } => {
                out.push(Line::Relative { depth, from, at_least: 0 });
                carry = match sql_tokens(line, carry).1 {
                    SqlCarry::Comment { .. } => SqlCarry::Comment { depth, from },
                    other => other,
                };
                continue;
            }
            SqlCarry::None => {}
        }
        let trimmed = line.trim();
        let (tokens, after) = sql_tokens(line, SqlCarry::None);
        let word = |n: usize| match tokens.get(n) {
            Some(SqlToken::Word(w)) => w.as_str(),
            _ => "",
        };
        let first = word(0);
        // A bracket left open at the end of the line before: what it holds shows now.
        if let Some(top) = stack.last_mut()
            && top.kind == SqlKind::Bracket(None)
            && !tokens.is_empty()
        {
            top.kind = SqlKind::Bracket(Some(SQL_QUERIES.contains(&first)));
        }
        let procedural = stack.iter().any(|f| matches!(f.kind, SqlKind::Dollar(_)));
        let top = stack.last().map_or(SqlFrame::new(SqlKind::File, 0), |f| SqlFrame { kind: f.kind.clone(), open: f.open, started: f.started });
        let depth = match tokens.first() {
            Some(SqlToken::Close) => stack.iter().rev().find(|f| matches!(f.kind, SqlKind::Bracket(_))).map_or(top.open, |f| f.open),
            Some(SqlToken::Dollar(tag)) if stack.iter().any(|f| f.kind == SqlKind::Dollar(tag.clone())) => {
                stack.iter().rev().find(|f| f.kind == SqlKind::Dollar(tag.clone())).map_or(top.open, |f| f.open)
            }
            _ if first == "END" && matches!(top.kind, SqlKind::Case | SqlKind::Begin | SqlKind::If | SqlKind::Loop) => top.open,
            _ if top.kind == SqlKind::If && matches!(first, "ELSE" | "ELSIF" | "ELSEIF") => top.open,
            _ if top.kind == SqlKind::Begin && first == "EXCEPTION" => top.open,
            _ if top.kind == SqlKind::Declare && first == "BEGIN" => top.open,
            _ if top.kind == SqlKind::Case => top.open + if matches!(first, "WHEN" | "ELSE") { 1 } else { 2 },
            _ if top.kind == SqlKind::Bracket(Some(false)) => top.base(),
            _ => {
                let clause = SQL_CLAUSES.contains(&first) && (first != "ON" || word(1) == "CONFLICT");
                let on_conflict = first == "ON" && word(1) == "CONFLICT";
                if !top.started || clause || on_conflict || sibling { top.base() } else { top.base() + 1 }
            }
        };
        out.push(Line::At { depth, extra: 0 });
        if trimmed.is_empty() {
            continue;
        }
        // The line's code moves the frames on.
        let mut previous = String::new();
        for token in &tokens {
            match token {
                SqlToken::Open => stack.push(SqlFrame::new(SqlKind::Bracket(None), depth)),
                SqlToken::Close => {
                    while let Some(frame) = stack.pop() {
                        if matches!(frame.kind, SqlKind::Bracket(_)) || stack.is_empty() {
                            break;
                        }
                    }
                    if stack.is_empty() {
                        stack.push(SqlFrame::new(SqlKind::File, 0));
                    }
                }
                SqlToken::End => {
                    if let Some(top) = stack.last_mut() {
                        top.started = false;
                    }
                }
                SqlToken::Dollar(tag) => {
                    if let Some(at) = stack.iter().rposition(|f| f.kind == SqlKind::Dollar(tag.clone())) {
                        stack.truncate(at);
                    } else {
                        stack.push(SqlFrame::new(SqlKind::Dollar(tag.clone()), depth));
                    }
                }
                SqlToken::Word(w) => {
                    let w = w.as_str();
                    let closing = previous == "END";
                    match w {
                        "CASE" if !closing => stack.push(SqlFrame::new(SqlKind::Case, depth)),
                        "END" if matches!(stack.last().map(|f| &f.kind), Some(SqlKind::Case | SqlKind::Begin | SqlKind::If | SqlKind::Loop)) => {
                            stack.pop();
                        }
                        "DECLARE" if procedural => stack.push(SqlFrame::new(SqlKind::Declare, depth)),
                        "BEGIN" if procedural => {
                            if stack.last().is_some_and(|f| f.kind == SqlKind::Declare) {
                                stack.pop();
                            }
                            stack.push(SqlFrame::new(SqlKind::Begin, depth));
                        }
                        "IF" if procedural && !closing => stack.push(SqlFrame::new(SqlKind::If, depth)),
                        "LOOP" if procedural && !closing => stack.push(SqlFrame::new(SqlKind::Loop, depth)),
                        // An `IF`'s statements begin after `THEN` and `ELSE`; a block's handlers
                        // after `EXCEPTION` (the line's first word: `RAISE EXCEPTION` is a
                        // statement). A handler's `WHEN … THEN` goes on into its statements.
                        "THEN" | "ELSE" if stack.last().is_some_and(|f| f.kind == SqlKind::If) => {
                            if let Some(top) = stack.last_mut() {
                                top.started = false;
                            }
                        }
                        "EXCEPTION" if first == "EXCEPTION" && stack.last().is_some_and(|f| f.kind == SqlKind::Begin) => {
                            if let Some(top) = stack.last_mut() {
                                top.started = false;
                            }
                        }
                        _ => {
                            if let Some(top) = stack.last_mut() {
                                top.started = true;
                            }
                        }
                    }
                    previous = w.to_owned();
                    continue;
                }
            }
            previous.clear();
            // A bracket that closes on its line, or anything after it, is the statement going on.
            if !matches!(token, SqlToken::End | SqlToken::Open)
                && let Some(top) = stack.last_mut()
                && !matches!(token, SqlToken::Dollar(_))
            {
                top.started = true;
            }
        }
        // A bracket with something after it on its line is decided by that.
        let mut open_at = None;
        for (i, token) in tokens.iter().enumerate() {
            match token {
                SqlToken::Open => open_at = Some(i),
                SqlToken::Close => open_at = None,
                _ => {}
            }
        }
        if let Some(i) = open_at
            && let Some(top) = stack.last_mut()
            && top.kind == SqlKind::Bracket(None)
            && let Some(SqlToken::Word(next)) = tokens.get(i + 1)
        {
            top.kind = SqlKind::Bracket(Some(SQL_QUERIES.contains(&next.as_str())));
            top.started = false;
        }
        let code = trimmed.split("--").next().unwrap_or_default().trim_end();
        sibling = trimmed.starts_with(')') && code.ends_with(',');
        carry = match after {
            SqlCarry::Comment { .. } => SqlCarry::Comment { depth, from: width(line, tab) },
            other => other,
        };
    }
    out
}

// ---- tags ------------------------------------------------------------------------------------

/// HTML elements with no end tag.
const VOID: &[&str] = &["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];
/// Elements whose end tag HTML lets go unwritten when the next one starts.
const SELF_ENDING: &[&str] = &["li", "p", "td", "th", "tr", "option", "dt", "dd"];
/// Elements whose content stays as written.
const RAW: &[&str] = &["pre", "textarea", "script", "style"];

fn markup(lines: &[&str], tab: usize) -> Vec<Line> {
    let mut out = Vec::with_capacity(lines.len());
    let mut open: Vec<String> = Vec::new();
    // A `<style>` or `<script>` element's lines (from, to), with the element's name and depth.
    let mut bodies: Vec<(usize, usize, String, usize)> = Vec::new();
    let mut comment = false;
    // In a tag's attributes over several lines.
    let mut in_tag: Option<String> = None;
    // In a raw element's content, by its name.
    let mut raw: Option<String> = None;
    for line in lines {
        let trimmed = line.trim();
        if let Some(name) = &raw {
            let close = format!("</{name}");
            if trimmed.to_ascii_lowercase().starts_with(&close) {
                raw = None;
                if let Some(body) = bodies.last_mut().filter(|b| b.1 == usize::MAX) {
                    body.1 = out.len();
                }
            } else {
                out.push(Line::Keep);
                if trimmed.to_ascii_lowercase().contains(&close) {
                    raw = None;
                    if let Some(body) = bodies.last_mut().filter(|b| b.1 == usize::MAX) {
                        body.1 = out.len();
                    }
                }
                continue;
            }
        }
        let depth = open.len();
        let shown = if comment {
            depth
        } else if in_tag.is_some() {
            depth + 1
        } else if let Some(end) = trimmed.strip_prefix("</") {
            let name = tag_name(end);
            open.iter().rposition(|n| *n == name).unwrap_or(depth)
        } else {
            let name = tag_name(trimmed.strip_prefix('<').unwrap_or_default());
            // `<li>` after an unclosed `<li>`: level with it.
            if SELF_ENDING.contains(&name.as_str()) && open.last() == Some(&name) { depth - 1 } else { depth }
        };
        out.push(Line::At { depth: shown, extra: 0 });
        // The line's tags.
        let mut i = 0;
        let bytes = line.as_bytes();
        while i < bytes.len() {
            let rest = &line[i..];
            if comment {
                match rest.find("-->") {
                    Some(at) => {
                        comment = false;
                        i += at + 3;
                        continue;
                    }
                    None => break,
                }
            }
            if let Some(name) = in_tag.clone() {
                match rest.find('>') {
                    Some(at) => {
                        let self_closing = rest[..at].ends_with('/');
                        in_tag = None;
                        if !self_closing && !VOID.contains(&name.as_str()) {
                            if RAW.contains(&name.as_str()) {
                                let close = format!("</{name}");
                                if !line[i + at..].to_ascii_lowercase().contains(&close) {
                                    raw = Some(name.clone());
                                    if matches!(name.as_str(), "style" | "script") {
                                        // Its content starts on the next line, one in from the tag.
                                        bodies.push((out.len(), usize::MAX, name.clone(), open.len() + 1));
                                    }
                                }
                            }
                            open.push(name);
                        }
                        i += at + 1;
                        continue;
                    }
                    None => break,
                }
            }
            if rest.starts_with("<!--") {
                comment = true;
                i += 4;
                continue;
            }
            if let Some(end) = rest.strip_prefix("</") {
                let name = tag_name(end);
                if let Some(at) = open.iter().rposition(|n| *n == name) {
                    open.truncate(at);
                }
                i += rest.find('>').map_or(rest.len(), |at| at + 1);
                continue;
            }
            if rest.starts_with("<!") || rest.starts_with("<?") {
                i += rest.find('>').map_or(rest.len(), |at| at + 1);
                continue;
            }
            if rest.starts_with('<') && rest[1..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                let name = tag_name(&rest[1..]);
                if SELF_ENDING.contains(&name.as_str()) && open.last() == Some(&name) {
                    open.pop();
                }
                in_tag = Some(name);
                i += 1;
                continue;
            }
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    // Style sheets and scripts by their own brackets, under their tags.
    for (from, to, name, depth) in bodies {
        let to = to.min(lines.len());
        let language = if name == "style" { Language::Css } else { Language::JavaScript };
        let (Style::Braces(braces), Some(body)) = (style(language), lines.get(from..to)) else { continue };
        for (line, planned) in out[from..to].iter_mut().zip(braces.plan(body, tab)) {
            *line = match planned {
                Line::Keep => Line::Keep,
                Line::At { depth: d, extra } => Line::At { depth: d + depth, extra },
                Line::Relative { depth: d, from, at_least } => Line::Relative { depth: d + depth, from, at_least },
            };
        }
    }
    out
}

/// A tag's name, lowercase (XML's case is kept as written for matching, HTML's isn't).
fn tag_name(text: &str) -> String {
    text.chars().take_while(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')).collect::<String>().to_ascii_lowercase()
}

// ---- indentation that is the code -------------------------------------------------------------

/// The step a file indents by: the one seen most between a line and a deeper one.
fn own_step(lines: &[&str], tab: usize) -> Option<usize> {
    let mut steps: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    let mut last = 0;
    for line in lines.iter().filter(|l| !l.trim().is_empty()) {
        let w = width(line, tab);
        if w > last {
            *steps.entry(w - last).or_default() += 1;
        }
        last = w;
    }
    steps.into_iter().max_by_key(|(step, count)| (*count, usize::MAX - step)).map(|(step, _)| step)
}

/// Each line's indentation in steps of the file's own (the step seen most between a line and a
/// deeper one), with what's left over kept as alignment. `None` when the file has no indentation.
fn rescale(lines: &[&str], tab: usize, python: bool) -> Option<Vec<Line>> {
    let width = |line: &str| line.chars().take_while(|c| c.is_whitespace()).map(|c| if c == '\t' { tab } else { 1 }).sum::<usize>();
    let mut keep = vec![false; lines.len()];
    if python {
        let mut open: Option<&str> = None;
        for (i, line) in lines.iter().enumerate() {
            let starts_inside = open.is_some();
            let mut rest = *line;
            while let Some(at) = match open {
                Some(q) => rest.find(q),
                None => rest.find("\"\"\"").into_iter().chain(rest.find("'''")).min(),
            } {
                open = match open {
                    Some(_) => None,
                    None => Some(if rest[at..].starts_with("\"\"\"") { "\"\"\"" } else { "'''" }),
                };
                rest = &rest[at + 3..];
            }
            keep[i] = starts_inside;
        }
    }
    let kept: Vec<&str> = lines.iter().enumerate().filter(|(i, _)| !keep[*i]).map(|(_, l)| *l).collect();
    let step = own_step(&kept, tab)?;
    Some(
        lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                if keep[i] {
                    Line::Keep
                } else {
                    let w = width(line);
                    Line::At { depth: w / step, extra: w % step }
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(language: Language, text: &str) -> String {
        document(text, Some(language), false, 4, true)
    }

    #[test]
    fn shell_blocks_cases_heredocs_and_continuations() {
        let text = "#!/bin/sh\nif [ -n \"$1\" ]; then\necho one\nelif true; then\n  echo two\nelse\necho three\nfi\nfor f in *; do\nwhile read x; do\necho \"$x\"\ndone < \"$f\"\ndone\ncase \"$1\" in\nstart|go)\necho start\n;;\n*)\necho other ;;\nesac\ndeploy() {\ncat <<EOF\n  kept   as is\nEOF\nrun --a \\\n--b\n}\n";
        let want = "#!/bin/sh\nif [ -n \"$1\" ]; then\n    echo one\nelif true; then\n    echo two\nelse\n    echo three\nfi\nfor f in *; do\n    while read x; do\n        echo \"$x\"\n    done < \"$f\"\ndone\ncase \"$1\" in\n    start|go)\n        echo start\n        ;;\n    *)\n        echo other ;;\nesac\ndeploy() {\n    cat <<EOF\n  kept   as is\nEOF\n    run --a \\\n        --b\n}\n";
        assert_eq!(fmt(Language::Bash, text), want);
        // Formatting twice changes nothing more.
        assert_eq!(fmt(Language::Bash, want), want);
    }

    #[test]
    fn brackets_with_cases_chains_comments_and_strings() {
        let text = "function f(x) {\nswitch (x) {\ncase 1:\nreturn a\n.b();\ndefault:\nbreak;\n}\n/*\n* doc\n*/\nconst s = `multi\n   line {`;\nif (y) { z(); }\n}\n";
        let want = "function f(x) {\n    switch (x) {\n        case 1:\n            return a\n                .b();\n        default:\n            break;\n    }\n    /*\n     * doc\n     */\n    const s = `multi\n   line {`;\n    if (y) { z(); }\n}\n";
        assert_eq!(fmt(Language::JavaScript, text), want);
    }

    #[test]
    fn go_cases_are_level_with_their_switch_and_rust_lifetimes_are_not_quotes() {
        assert_eq!(
            fmt(Language::Go, "func f() {\nswitch x {\ncase 1:\ng()\n}\n}\n"),
            "func f() {\n    switch x {\n    case 1:\n        g()\n    }\n}\n"
        );
        assert_eq!(
            fmt(Language::Rust, "fn f<'a>(x: &'a str) -> char {\nlet c = '{';\nc\n}\n"),
            "fn f<'a>(x: &'a str) -> char {\n    let c = '{';\n    c\n}\n"
        );
    }

    #[test]
    fn c_preprocessor_lines_stay_at_the_margin() {
        assert_eq!(
            fmt(Language::C, "int main(void) {\n  #ifdef X\nreturn 1;\n#endif\n}\n"),
            "int main(void) {\n#ifdef X\n    return 1;\n#endif\n}\n"
        );
    }

    #[test]
    fn ruby_lua_and_cmake_blocks() {
        assert_eq!(
            fmt(Language::Ruby, "class A\ndef x\nitems.each do |i|\nputs i if i\nend\nrescue\nnil\nend\nend\n"),
            "class A\n    def x\n        items.each do |i|\n            puts i if i\n        end\n    rescue\n        nil\n    end\nend\n"
        );
        assert_eq!(
            fmt(Language::Lua, "function f(x)\nif x then\nreturn 1\nelseif y then\nreturn 2\nend\nend\n"),
            "function f(x)\n    if x then\n        return 1\n    elseif y then\n        return 2\n    end\nend\n"
        );
        assert_eq!(fmt(Language::CMake, "if(A)\nset(B\nC)\nendif()\n"), "if(A)\n    set(B\n        C)\nendif()\n");
    }

    #[test]
    fn markup_nesting_with_unclosed_items_and_raw_content() {
        let text = "<ul>\n<li>one\n<li>two\n</ul>\n<div\nclass=\"a\">\n<br>\n<pre>\n  as   is\n</pre>\n</div>\n";
        let want = "<ul>\n    <li>one\n    <li>two\n</ul>\n<div\n    class=\"a\">\n    <br>\n    <pre>\n  as   is\n    </pre>\n</div>\n";
        assert_eq!(fmt(Language::Xml, text), want);
    }

    #[test]
    fn html_style_and_script_bodies_by_their_brackets() {
        let text = "<html>\n<head>\n<style>\nbody{margin:0}\n.a {\ncolor: red;\n}\n</style>\n<script>\nif (a < b) {\ngo();\n}\n</script>\n</head>\n</html>\n";
        let want = "<html>\n    <head>\n        <style>\n            body{margin:0}\n            .a {\n                color: red;\n            }\n        </style>\n        <script>\n            if (a < b) {\n                go();\n            }\n        </script>\n    </head>\n</html>\n";
        assert_eq!(fmt(Language::Html, text), want);
    }

    #[test]
    fn jsx_elements_nest_with_their_attributes_and_children() {
        let text = "function App() {\nreturn (\n<div className=\"app\">\n<Header\ntitle=\"x\"\nonClick={() => {\ngo();\n}}\n/>\n{items.map((i) => (\n<Item key={i} />\n))}\n<p>Don't stop: a =\nb</p>\n<>\n<br />\n</>\n</div>\n);\n}\n";
        let want = "function App() {\n    return (\n        <div className=\"app\">\n            <Header\n                title=\"x\"\n                onClick={() => {\n                    go();\n                }}\n            />\n            {items.map((i) => (\n                <Item key={i} />\n            ))}\n            <p>Don't stop: a =\n                b</p>\n            <>\n                <br />\n            </>\n        </div>\n    );\n}\n";
        assert_eq!(fmt(Language::Tsx, text), want);
        assert_eq!(fmt(Language::JavaScript, text), want);
        // Comparisons and type arguments aren't tags.
        let code = "if (a < b && c<d) {\nx = useState<string>(\"\");\n}\n";
        assert_eq!(fmt(Language::Tsx, code), "if (a < b && c<d) {\n    x = useState<string>(\"\");\n}\n");
    }

    #[test]
    fn python_and_yaml_keep_their_shape_in_the_new_step() {
        let text = "def f():\n  if x:\n    return '''\n  kept\n'''\n  return [1,\n          2]\n";
        let want = "def f():\n    if x:\n        return '''\n  kept\n'''\n    return [1,\n    2]\n";
        // The aligned continuation keeps its leftover alignment: 10 = 5 steps of 2.
        let got = fmt(Language::Python, text);
        assert_eq!(got.lines().take(5).collect::<Vec<_>>(), want.lines().take(5).collect::<Vec<_>>());
        assert_eq!(fmt(Language::Yaml, "a:\n  b:\n    - c\n"), "a:\n    b:\n        - c\n");
        // YAML stays with spaces even when tabs are asked for.
        assert_eq!(document("a:\n  b: 1\n", Some(Language::Yaml), false, 4, false), "a:\n    b: 1\n");
    }

    #[test]
    fn continuations_alignment_and_macros_keep_their_shape() {
        // A condition over lines: its block belongs to the `if`, not to the continuation line.
        assert_eq!(fmt(Language::JavaScript, "if (a &&\n    b) {\nc();\n}\n"), "if (a &&\n    b) {\n    c();\n}\n");
        // Lines starting with an operator go on with the statement, as far in as they were.
        assert_eq!(
            fmt(Language::Rust, "fn f() {\nif a\n        && b\n{\nc\n}\nlet x = y\n|| z;\n}\n"),
            "fn f() {\n    if a\n        && b\n    {\n        c\n    }\n    let x = y\n        || z;\n}\n"
        );
        // Arguments lined up under their bracket stay lined up, wherever the call moves.
        assert_eq!(fmt(Language::C, "void f() {\n  g(one,\n    two);\n}\n"), "void f() {\n    g(one,\n      two);\n}\n");
        // A macro's continued lines are left as written.
        assert_eq!(fmt(Language::C, "#define X(a) \\\n  ((a) + \\\n   1)\nint y;\n"), "#define X(a) \\\n  ((a) + \\\n   1)\nint y;\n");
        // Ruby's `#{…}` is not a comment.
        assert_eq!(
            fmt(Language::Ruby, "def f\ncmd = %Q(cd #{dir} && run)\nputs cmd\nend\n"),
            "def f\n    cmd = %Q(cd #{dir} && run)\n    puts cmd\nend\n"
        );
    }

    #[test]
    fn sql_clauses_brackets_and_case() {
        let text = "WITH a AS (\nselect x,\ny from t\nwhere x > 1\nand y < 2\n),\nb AS (SELECT 1)\nselect a.x,\ncase when y = 1 then 'one'\nwhen y = 2 then 'two'\nelse 'many' end as n\nfrom a\nleft join b on true\nwhere exists (\nselect 1\nfrom c\n)\norder by 1;\ncreate table t (\nid int,\nname text\n);\ninsert into t values\n(1, 'a'),\n(2, 'b')\non conflict (id) do nothing;\n";
        let want = "WITH a AS (\n    select x,\n        y from t\n    where x > 1\n        and y < 2\n),\nb AS (SELECT 1)\nselect a.x,\n    case when y = 1 then 'one'\n        when y = 2 then 'two'\n        else 'many' end as n\nfrom a\nleft join b on true\nwhere exists (\n    select 1\n    from c\n)\norder by 1;\ncreate table t (\n    id int,\n    name text\n);\ninsert into t values\n    (1, 'a'),\n    (2, 'b')\non conflict (id) do nothing;\n";
        assert_eq!(fmt(Language::Sql, text), want);
        assert_eq!(fmt(Language::Sql, want), want);
    }

    #[test]
    fn sql_function_bodies_strings_and_comments() {
        let text = "CREATE FUNCTION f(n int) RETURNS int\nLANGUAGE plpgsql\nAS $$\nDECLARE\ni int := 0;\nBEGIN\nIF n < 0 THEN\nRAISE EXCEPTION 'negative; END IF';\nELSIF n = 0 THEN\nRETURN 0;\nELSE\nWHILE i < n LOOP\ni := i + 1;\nEND LOOP;\nEND IF;\nRETURN i;\nEXCEPTION\nWHEN others THEN\nRETURN -1;\nEND;\n$$;\n  /* a note\n       indented */\nselect 'a\n   b (' as s,\n\"Odd (name\" from t;\n";
        let want = "CREATE FUNCTION f(n int) RETURNS int\nLANGUAGE plpgsql\nAS $$\nDECLARE\n    i int := 0;\nBEGIN\n    IF n < 0 THEN\n        RAISE EXCEPTION 'negative; END IF';\n    ELSIF n = 0 THEN\n        RETURN 0;\n    ELSE\n        WHILE i < n LOOP\n            i := i + 1;\n        END LOOP;\n    END IF;\n    RETURN i;\nEXCEPTION\n    WHEN others THEN\n        RETURN -1;\nEND;\n$$;\n/* a note\n     indented */\nselect 'a\n   b (' as s,\n    \"Odd (name\" from t;\n";
        assert_eq!(fmt(Language::Sql, text), want);
        assert_eq!(fmt(Language::Sql, want), want);
    }

    #[test]
    fn patches_and_markdown_are_left_alone() {
        let patch = "--- a\n+++ b\n@@ -1 +1 @@\n-x  \n+y\t\n \n";
        assert_eq!(fmt(Language::Diff, patch), patch);
        let md = "line with break  \nnext\n";
        assert_eq!(fmt(Language::Markdown, md), md);
    }

    #[test]
    fn tabs_when_asked_and_plain_text_only_trimmed() {
        assert_eq!(document("if x; then\n  y\nfi\n", Some(Language::Bash), false, 4, false), "if x; then\n\ty\nfi\n");
        assert_eq!(document("  keep  \n\tme\n", None, false, 2, true), "  keep\n  me\n");
    }
}

#[cfg(test)]
mod real_files {
    /// `FORMAT_FILES=a.rs:b.sh cargo test -p viewer-text real_files -- --ignored --nocapture`:
    /// how many lines Format Document changes in files already formatted by their own tools.
    #[test]
    #[ignore = "reads files named in FORMAT_FILES"]
    fn changes_in_formatted_files() {
        let Ok(list) = std::env::var("FORMAT_FILES") else { return };
        for path in list.split(':').filter(|p| !p.is_empty()) {
            let Ok(text) = std::fs::read_to_string(path) else { continue };
            let path = std::path::Path::new(path);
            let language = super::super::syntax::Language::from_path(path, &text);
            let spaces = !text.lines().any(|l| l.starts_with('\t'));
            // The file's own step, so only structure is compared.
            let step = super::own_step(&text.lines().collect::<Vec<_>>(), 4).unwrap_or(4) as u8;
            let out = super::document(&text, language, false, step, spaces);
            let changed: Vec<(usize, &str, &str)> =
                text.lines().zip(out.lines()).enumerate().filter(|(_, (a, b))| a.trim_end() != *b).map(|(i, (a, b))| (i + 1, a, b)).collect();
            println!("{} ({language:?}): {} of {} lines changed", path.display(), changed.len(), text.lines().count());
            for (n, a, b) in changed.iter().take(4) {
                println!("   {n}: {a:?}\n   -> {b:?}");
            }
        }
    }
}
