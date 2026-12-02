//! The text editor, for every file. The text is one string with an index of its rows, and only
//! the rows on screen are laid out (egui's text field lays out the whole text, which takes a
//! second a keystroke in a big file), so typing in a 30 MB file costs what it does in a small one:
//! an edit changes the string and the rows of the lines it touched, and moves the rows after it.
//!
//! A line longer than [`ROW_BYTES`] is cut into rows (or, wrapping, at the page's width), so a
//! file on one line (minified JSON or XML) scrolls and edits too. A file up to
//! [`super::HIGHLIGHT_MAX`] is colored whole; a bigger one from the rows on screen and the text
//! around them, so there a construct that began far above (a long comment) can come out wrong.
//! While typing, the colors move with the text and are worked out again when it pauses.
//!
//! Typing and suggestions, selecting (keys, mouse, word, line, all) and dragging a selection to
//! move it, the clipboard, undo and redo (edits, not copies of the text), auto-indent, indenting,
//! comments, find and replace, Go to Line, wrapping, line numbers, Format Document, the encoding
//! and line endings, JSON's check and Pretty or Compact, and the right-click menu.

use std::ops::Range;
use std::path::Path;

use egui::text::{CCursor, LayoutJob};
use egui::{
    Color32, CursorIcon, Event, EventFilter, FontId, Id, Key, Margin, Modifiers, Pos2, Rect, RichText, ScrollArea, Sense, TextEdit, TextFormat, Ui,
    vec2,
};
use serde_json::Value;
use super::host::{Content, Cx, EditorOptions, Result, TextWrap, fingerprint};
use super::tl;

use super::charset::{self, Charset, Endings};
use super::{complete, edit, format, json, syntax};

/// Unwrapped, a row is at most this many bytes of its line (cut where a character ends): long enough that ordinary
/// long lines (a CSV row, a log line) stay whole and scroll across, short enough that a file on one line (minified
/// JSON) is still laid out a row at a time.
const ROW_BYTES: usize = 16 << 10;
/// Rows are colored a block at a time, with the block before for context.
const BLOCK: usize = 64;
/// But with no more than this many bytes before the screen's rows, or after them.
const CONTEXT: usize = 16 << 10;
/// While typing, the colors move with the text; they're worked out again once it pauses this long.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(150);
const SIZE_DEFAULT: f32 = 13.0;
/// Space above the first row.
const TOP: f32 = 4.0;
/// Suggestions take words from this far around the caret (the small editor takes the file's).
const WORDS_AROUND: usize = 64 << 10;

/// Part of a line: its bytes in the text, its line (from 0), and whether it starts the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Row {
    start: usize,
    end: usize,
    line: usize,
    first: bool,
}

/// What a drag selects by after a double click (words) or a triple click (lines).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Word,
    Line,
}

/// One edit, kept for undo: `removed` at `at` became `inserted`, with the selection before and
/// after (caret, anchor). `id` names the state it led to.
struct Change {
    at: usize,
    removed: String,
    inserted: String,
    before: (usize, usize),
    after: (usize, usize),
    id: u64,
}

pub struct Editor {
    text: String,
    rows: Vec<Row>,
    lines: usize,
    /// Bytes in the longest row seen: how wide the page is.
    widest: usize,
    language: Option<syntax::Language>,
    comment: Option<&'static str>,
    json: Option<json::Kind>,
    kind: &'static str,
    charset: Charset,
    endings: Endings,
    loaded_charset: Charset,
    loaded_endings: Endings,
    options: EditorOptions,
    size: f32,
    tuned: bool,
    /// Colors for the bytes `start..end`, as spans of the text's bytes.
    colored: Option<(usize, usize, Vec<syntax::Span>)>,
    /// When the text last changed while colors were kept, moved along with it.
    edited_at: Option<std::time::Instant>,
    /// The caret and the other end of the selection (the same when nothing is selected), in bytes.
    caret: usize,
    anchor: usize,
    /// The column (characters) Up and Down keep to.
    goal: Option<usize>,
    undo: Vec<Change>,
    redo: Vec<Change>,
    /// The last change can take more typing into it.
    typing: bool,
    /// The state as saved (a change's id; 0 as opened).
    saved_id: u64,
    next_id: u64,
    /// Bumped by every change: what JSON's check and colors were for.
    revision: u64,
    /// Where the page was last drawn (content coordinates), for keeping the caret in view.
    viewport: Rect,
    /// Bring the caret into view on the next frame.
    follow: bool,
    /// Scroll here on the next frame (content coordinates).
    scroll_to: Option<egui::Vec2>,
    /// A drag selecting from the press.
    dragging: bool,
    find_open: bool,
    replace_open: bool,
    find_query: String,
    replace_query: String,
    find_case: bool,
    focus_find: bool,
    goto_open: bool,
    goto_line: String,
    focus_goto: bool,
    focus_editor: bool,
    json_check: Option<(u64, std::result::Result<json::Summary, json::Problem>)>,
    /// The checked JSON's problem, as a byte (the problem counts characters).
    problem_at: Option<usize>,
    /// The file as read (or last saved), to read again in another encoding while it's unchanged,
    /// and to save as it was.
    original: Vec<u8>,
    /// Bytes from the latest save, kept as `original` once the write succeeds.
    encoded: Vec<u8>,
    /// Characters in the text, for that revision.
    chars: (u64, usize),
    /// Source, not prose: Automatic wrapping leaves it unwrapped.
    code: bool,
    /// Lines wrap at the page's width.
    wrap: bool,
    line_numbers: bool,
    /// The bytes a row holds at most now: the page's width when wrapping, else [`ROW_BYTES`].
    row_bytes: usize,
    /// A selection dragged to another place: its ends, where it would land, and whether it moved.
    moving: Option<(usize, usize, usize, bool)>,
    /// When the caret last moved or the text changed (it blinks from then), and what they were.
    blink_from: f64,
    blink_state: (usize, usize, u64),
    autoscroll: super::autoscroll::Autoscroll,
    /// The last press: when, where, and how many presses in a row (1 to 3) it made.
    clicks: (f64, Pos2, u8),
    /// A drag after a double or triple click, by words or lines: the first word or line taken.
    unit: Option<(Unit, usize, usize)>,
    /// What the status bar says of the selection, for that selection (and text).
    counted: std::cell::Cell<(usize, usize, u64, usize, usize)>,
    /// The middle button is scrolling (or just stopped): clicks are its, not the page's.
    autoscrolling: bool,
    /// Words offered for the prefix at the caret; empty while the list is closed.
    suggest: Vec<String>,
    suggest_at: usize,
    suggest_prefix: String,
    /// A prefix dismissed with Escape, or just completed, until the typed word changes.
    suggest_closed: Option<String>,
    /// Words near the caret: for that revision and place.
    words: (u64, usize, Vec<String>),
}

/// The rows of `text[start..end]` (whole lines), the first being line `line`: at most `width`
/// bytes each, cut after a space when `words` and there's one in the row's second half.
fn rows_of(text: &str, start: usize, end: usize, mut line: usize, out: &mut Vec<Row>, width: usize, words: bool) -> usize {
    let mut widest = 0;
    let mut line_start = start;
    for piece in text[start..end].split('\n') {
        let line_end = line_start + piece.len();
        let mut at = line_start;
        loop {
            let mut cut = (at + width.max(1)).min(line_end);
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            // A row narrower than its first character still takes that character, so the cutting goes on (an empty
            // line is one empty row).
            if cut <= at && at < line_end {
                cut = at + 1;
                while cut < line_end && !text.is_char_boundary(cut) {
                    cut += 1;
                }
            }
            // A space in the row's second half to cut after, looked for from a character's start (a byte half way
            // along can fall inside one, as in "–").
            if words && cut < line_end {
                let mut half = (at + width / 2).min(cut);
                while !text.is_char_boundary(half) {
                    half += 1;
                }
                if let Some(space) = text[half..cut].rfind(' ') {
                    cut = half + space + 1;
                }
            }
            out.push(Row { start: at, end: cut, line, first: at == line_start });
            widest = widest.max(cut - at);
            if cut >= line_end {
                break;
            }
            at = cut;
        }
        line_start = line_end + 1;
        line += 1;
    }
    widest
}

impl Editor {
    /// The status line's text (Cyberdog): the caret, the selection, the lines and the indent.
    pub fn status_text(&self) -> String {
        let line_start = self.line_span(self.caret).start;
        let column = self.text[line_start..self.caret].chars().count() + 1;
        let line = self.rows[self.row_of(self.caret)].line + 1;
        let name = if self.options.insert_spaces { tl!("Spaces") } else { tl!("Tabs") };
        let mut plain = vec![format!("{} {line}, {} {column}", tl!("Ln"), tl!("Col"))];
        plain.extend(self.selected_note());
        plain.push(format!("{} {}", self.lines, tl!("lines")));
        plain.push(format!("{name} {}", self.options.tab_size));
        plain.join("  ·  ")
    }

    /// The status line's line endings (Cyberdog), opening their menu on a click.
    pub fn endings_choice(&mut self, ui: &mut Ui) {
        let endings = self.endings;
        if let Some(next) = super::hover_choice(ui, tl!(endings.label()).to_owned(), |ui| charset::endings_menu(ui, endings)) {
            self.endings = next;
        }
    }

    /// The status line's encoding (Cyberdog), opening its menu on a click.
    pub fn encoding_choice(&mut self, ui: &mut Ui) {
        let current = self.charset;
        if let Some(next) = super::hover_choice(ui, current.label(), |ui| charset::encoding_menu(ui, current)) {
            self.set_charset(next);
        }
    }

    pub fn new(bytes: &[u8], path: &Path) -> Self {
        let (charset, endings, text) = charset::open_bytes(bytes);
        let kind = super::file_kind(path, &text);
        let mut rows = Vec::new();
        let widest = rows_of(&text, 0, text.len(), 0, &mut rows, ROW_BYTES, false);
        let lines = rows.last().map_or(1, |r| r.line + 1);
        Self {
            text,
            rows,
            lines,
            widest,
            language: kind.language,
            comment: kind.comment,
            json: kind.json,
            kind: kind.label,
            charset,
            endings,
            loaded_charset: charset,
            loaded_endings: endings,
            options: EditorOptions::default(),
            size: SIZE_DEFAULT,
            tuned: false,
            colored: None,
            edited_at: None,
            caret: 0,
            anchor: 0,
            goal: None,
            undo: Vec::new(),
            redo: Vec::new(),
            typing: false,
            saved_id: 0,
            next_id: 1,
            revision: 0,
            viewport: Rect::NOTHING,
            follow: false,
            scroll_to: None,
            dragging: false,
            find_open: false,
            replace_open: false,
            find_query: String::new(),
            replace_query: String::new(),
            find_case: false,
            focus_find: false,
            goto_open: false,
            goto_line: String::new(),
            focus_goto: false,
            focus_editor: false,
            json_check: None,
            problem_at: None,
            original: bytes.to_vec(),
            encoded: Vec::new(),
            chars: (u64::MAX, 0),
            code: kind.code,
            wrap: false,
            line_numbers: true,
            row_bytes: ROW_BYTES,
            moving: None,
            blink_from: 0.0,
            blink_state: (0, 0, 0),
            autoscroll: Default::default(),
            clicks: (f64::NEG_INFINITY, Pos2::ZERO, 0),
            unit: None,
            counted: std::cell::Cell::new((usize::MAX, 0, 0, 0, 0)),
            autoscrolling: false,
            suggest: Vec::new(),
            suggest_at: 0,
            suggest_prefix: String::new(),
            suggest_closed: None,
            words: (u64::MAX, 0, Vec::new()),
        }
    }

    // ---- the text and its rows ---------------------------------------------------------------

    /// `range` replaced with `inserted`: the string, the rows of the lines it touched (made
    /// again), the rows after them (moved), and the colors (worked out again).
    fn splice(&mut self, range: Range<usize>, inserted: &str) {
        let line_start = self.text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let old_end = self.text[range.end..].find('\n').map_or(self.text.len(), |i| range.end + i);
        let first = self.rows.partition_point(|r| r.start < line_start);
        let last = self.rows.partition_point(|r| r.start <= old_end).max(first);
        let line = self.rows.get(first).map_or(0, |r| r.line);
        let removed_lines = self.text[range.clone()].matches('\n').count();
        let added_lines = inserted.matches('\n').count();
        let delta = inserted.len() as isize - range.len() as isize;
        let (range_start, range_end) = (range.start, range.end);
        self.text.replace_range(range, inserted);
        let new_end = old_end.saturating_add_signed(delta);
        let mut fresh = Vec::new();
        self.widest = self.widest.max(rows_of(&self.text, line_start, new_end, line, &mut fresh, self.row_bytes, self.wrap));
        let line_delta = added_lines as isize - removed_lines as isize;
        for row in &mut self.rows[last..] {
            row.start = row.start.saturating_add_signed(delta);
            row.end = row.end.saturating_add_signed(delta);
            row.line = row.line.saturating_add_signed(line_delta);
        }
        self.rows.splice(first..last, fresh);
        self.lines = self.rows.last().map_or(1, |r| r.line + 1);
        self.revision += 1;
        // The colors move with the text (a typed character takes its token's color) until it
        // pauses, when they're worked out again.
        let (a, b, n) = (range_start, range_end, inserted.len());
        let moved = |x: usize| {
            if x <= a {
                x
            } else if x >= b {
                x - (b - a) + n
            } else {
                a + n
            }
        };
        if let Some((start, end, spans)) = &mut self.colored {
            (*start, *end) = (moved(*start), moved(*end));
            for span in spans.iter_mut() {
                (span.start, span.end) = (moved(span.start), moved(span.end));
            }
            spans.retain(|s| s.start < s.end);
            self.edited_at = Some(std::time::Instant::now());
        }
    }

    /// An editor of `text` inside another format's view (a CSV file's text, a database's query).
    pub(crate) fn embedded(text: &str, path: &Path) -> Self {
        Self::new(text.as_bytes(), path)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Changes whenever the text does.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The whole text as `text`, one step to undo.
    pub fn set_text(&mut self, text: &str) {
        self.rewrite(text, None);
    }

    pub(crate) fn json_valid(&self) -> bool {
        matches!(&self.json_check, Some((revision, Ok(_))) if *revision == self.revision)
    }

    /// Takes the keyboard on the next frame (Cyberdog: as the preview opens).
    pub fn focus(&mut self) {
        self.focus_editor = true;
    }

    pub(crate) fn find_open(&self) -> bool {
        self.find_open
    }

    fn set_size(&mut self, size: f32) {
        self.size = size.clamp(super::SIZE_RANGE.0, super::SIZE_RANGE.1);
    }

    /// Every row made again (the page's width changed, or the text was read again).
    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        self.widest = rows_of(&self.text, 0, self.text.len(), 0, &mut rows, self.row_bytes, self.wrap);
        self.rows = rows;
        self.lines = self.rows.last().map_or(1, |r| r.line + 1);
        self.colored = None;
    }

    /// The selection `range` moved to byte `at` (outside it), and selected there.
    fn move_text(&mut self, range: Range<usize>, at: usize) {
        let piece = self.text[range.clone()].to_owned();
        if at < range.start {
            let between = self.text[at..range.start].to_owned();
            self.replace(at..range.end, &format!("{piece}{between}"), false);
            self.anchor = at;
            self.caret = at + piece.len();
        } else {
            let between = self.text[range.end..at].to_owned();
            self.replace(range.start..at, &format!("{between}{piece}"), false);
            self.anchor = range.start + between.len();
            self.caret = at;
        }
    }

    /// Encodings: read the file again in `next` while it's unchanged, else save in it.
    fn set_charset(&mut self, next: Charset) {
        if next == self.charset {
            return;
        }
        if self.state() == self.saved_id {
            let (found, text) = charset::reinterpret(&self.original, next);
            if text != self.text {
                self.text = text;
                self.undo.clear();
                self.redo.clear();
                self.saved_id = 0;
                self.caret = 0;
                self.anchor = 0;
                self.revision += 1;
                self.rebuild();
            }
            if self.endings == self.loaded_endings {
                self.endings = found;
                self.loaded_endings = found;
            }
        }
        self.charset = next;
    }

    /// `range` replaced with `inserted` as an edit (kept for undo), the caret after it.
    fn replace(&mut self, range: Range<usize>, inserted: &str, typed: bool) {
        let before = (self.caret, self.anchor);
        let at = range.start;
        let after = at + inserted.len();
        // Typing goes on into the last change while it's next to it.
        if typed
            && self.typing
            && range.is_empty()
            && !inserted.contains('\n')
            && let Some(last) = self.undo.last_mut()
            && last.at + last.inserted.len() == at
        {
            last.inserted.push_str(inserted);
            last.after = (after, after);
            self.splice(range, inserted);
            self.caret = after;
            self.anchor = after;
            self.after_edit();
            return;
        }
        let removed = self.text[range.clone()].to_owned();
        self.splice(range, inserted);
        self.caret = after;
        self.anchor = after;
        let id = self.next_id;
        self.next_id += 1;
        self.undo.push(Change { at, removed, inserted: inserted.to_owned(), before, after: (after, after), id });
        self.redo.clear();
        self.typing = typed && !inserted.contains('\n');
        self.after_edit();
    }

    fn after_edit(&mut self) {
        self.goal = None;
        self.follow = true;
    }

    /// The whole text as `next` (a format, a replace-all): only what differs is changed, so undo
    /// and the rows stay small. The selection becomes `selection` (bytes in `next`), if given.
    fn rewrite(&mut self, next: &str, selection: Option<(usize, usize)>) -> bool {
        if next == self.text {
            return false;
        }
        let old = self.text.as_bytes();
        let new = next.as_bytes();
        let mut prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let mut suffix = old[prefix..].iter().rev().zip(new[prefix..].iter().rev()).take_while(|(a, b)| a == b).count();
        while !self.text.is_char_boundary(prefix) || !next.is_char_boundary(prefix) {
            prefix -= 1;
        }
        while !self.text.is_char_boundary(old.len() - suffix) || !next.is_char_boundary(new.len() - suffix) {
            suffix -= 1;
        }
        let inserted = next[prefix..new.len() - suffix].to_owned();
        self.replace(prefix..old.len() - suffix, &inserted, false);
        if let Some((caret, anchor)) = selection {
            self.caret = caret.min(self.text.len());
            self.anchor = anchor.min(self.text.len());
        }
        true
    }

    fn step(&mut self, undo: bool) -> bool {
        let Some(change) = (if undo { self.undo.pop() } else { self.redo.pop() }) else { return false };
        if undo {
            self.splice(change.at..change.at + change.inserted.len(), &change.removed);
            (self.caret, self.anchor) = change.before;
            self.redo.push(change);
        } else {
            self.splice(change.at..change.at + change.removed.len(), &change.inserted);
            (self.caret, self.anchor) = change.after;
            self.undo.push(change);
        }
        self.typing = false;
        self.after_edit();
        true
    }

    /// The id of the state the text is in (the last change's).
    fn state(&self) -> u64 {
        self.undo.last().map_or(0, |c| c.id)
    }

    // ---- places ----------------------------------------------------------------------------------

    /// The row holding byte `at` (at a row's end: that row).
    fn row_of(&self, at: usize) -> usize {
        self.rows.partition_point(|r| r.end < at).min(self.rows.len().saturating_sub(1))
    }

    fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    fn prev_char(&self, at: usize) -> usize {
        self.text[..at].chars().next_back().map_or(at, |c| at - c.len_utf8())
    }

    fn next_char(&self, at: usize) -> usize {
        self.text[at..].chars().next().map_or(at, |c| at + c.len_utf8())
    }

    /// The start of the word before `at` (spaces skipped), or after it.
    fn word(&self, at: usize, back: bool) -> usize {
        let class = |c: char| {
            if c.is_alphanumeric() || c == '_' {
                2
            } else if c.is_whitespace() {
                0
            } else {
                1
            }
        };
        let mut at = at;
        if back {
            let mut chars = self.text[..at].char_indices().rev().peekable();
            while chars.peek().is_some_and(|(_, c)| class(*c) == 0 && *c != '\n') {
                chars.next();
            }
            let Some(&(i, c)) = chars.peek() else { return 0 };
            at = i;
            let kind = class(c);
            for (i, c) in chars {
                if class(c) != kind || c == '\n' {
                    break;
                }
                at = i;
            }
        } else {
            let mut chars = self.text[at..].char_indices().peekable();
            let Some(&(_, c)) = chars.peek() else { return at };
            let kind = class(c);
            let base = at;
            at = self.text.len();
            for (i, ch) in chars {
                if class(ch) != kind || (kind != 0 && ch == '\n') {
                    at = base + i;
                    break;
                }
            }
            if kind != 0 {
                at = self.text[at..].char_indices().find(|(_, c)| !c.is_whitespace() || *c == '\n').map_or(self.text.len(), |(i, _)| at + i);
            }
        }
        at
    }

    /// The column (characters) of byte `at` in its row.
    fn column(&self, at: usize) -> usize {
        let row = self.rows[self.row_of(at)];
        self.text[row.start..at.max(row.start)].chars().count()
    }

    /// The byte at column `column` of row `index` (its end when the row is shorter).
    fn at_column(&self, index: usize, column: usize) -> usize {
        let row = self.rows[index];
        self.text[row.start..row.end].char_indices().nth(column).map_or(row.end, |(i, _)| row.start + i)
    }

    /// The line around byte `at`: its start and end (before its `\n`).
    fn line_span(&self, at: usize) -> Range<usize> {
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
        start..end
    }

    /// The whole lines the selection covers.
    fn selected_lines(&self) -> Range<usize> {
        let range = self.selection();
        // A selection ending at a line's start doesn't take that line.
        let end = if range.end > range.start && self.text[..range.end].ends_with('\n') { range.end - 1 } else { range.end };
        self.line_span(range.start).start..self.line_span(end).end
    }

    fn indent_unit(&self) -> String {
        edit::indent_unit(self.options.tab_size, self.options.insert_spaces)
    }

    // ---- editing -------------------------------------------------------------------------------

    fn insert(&mut self, text: &str, typed: bool) {
        let range = self.selection();
        let typed = typed && range.is_empty();
        self.replace(range, text, typed);
    }

    fn move_to(&mut self, at: usize, extend: bool) {
        self.caret = at.min(self.text.len());
        if !extend {
            self.anchor = self.caret;
        }
        self.typing = false;
        self.follow = true;
    }

    /// Enter: a new line indented as this one, one further after an opening bracket.
    fn new_line(&mut self) {
        let start = self.selection().start;
        let line = self.line_span(start);
        let indent: String = self.text[line.start..start].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let before = self.text[line.start..start].trim_end();
        let opens = before.ends_with(['{', '[', '(']);
        let mut inserted = format!("\n{indent}");
        if opens {
            inserted.push_str(&self.indent_unit());
            // Between brackets (`{|}`): the closing one on a line of its own.
            let after = self.text[self.selection().end..].trim_start_matches([' ', '\t']);
            if after.starts_with(['}', ']', ')']) {
                let caret = start + inserted.len();
                inserted.push_str(&format!("\n{indent}"));
                self.insert(&inserted, false);
                self.move_to(caret, false);
                return;
            }
        }
        self.insert(&inserted, false);
    }

    /// Each selected line one indent further in, or out.
    fn indent_lines(&mut self, out: bool) {
        let lines = self.selected_lines();
        let unit = self.indent_unit();
        let block: Vec<String> = self.text[lines.clone()]
            .split('\n')
            .map(|line| {
                if out {
                    let tab = usize::from(self.options.tab_size.max(1));
                    let strip = if line.starts_with('\t') { 1 } else { line.chars().take(tab).take_while(|c| *c == ' ').count() };
                    line[strip..].to_owned()
                } else if line.is_empty() {
                    String::new()
                } else {
                    format!("{unit}{line}")
                }
            })
            .collect();
        let block = block.join("\n");
        let start = lines.start;
        self.replace(lines, &block, false);
        self.anchor = start;
        self.caret = start + block.len();
    }

    /// The selected lines commented with the language's line comment, or not when they all are.
    fn toggle_comment(&mut self) -> bool {
        let Some(token) = self.comment else { return false };
        let lines = self.selected_lines();
        let block = &self.text[lines.clone()];
        let filled: Vec<&str> = block.split('\n').filter(|l| !l.trim().is_empty()).collect();
        let all = !filled.is_empty() && filled.iter().all(|l| l.trim_start().starts_with(token));
        let indent = filled.iter().map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
        let next: Vec<String> = block
            .split('\n')
            .map(|line| {
                if line.trim().is_empty() {
                    line.to_owned()
                } else if all {
                    let at = line.len() - line.trim_start().len();
                    let rest = &line[at + token.len()..];
                    format!("{}{}", &line[..at], rest.strip_prefix(' ').unwrap_or(rest))
                } else {
                    format!("{}{token} {}", &line[..indent], &line[indent..])
                }
            })
            .collect();
        let next = next.join("\n");
        let start = lines.start;
        self.replace(lines, &next, false);
        self.anchor = start;
        self.caret = start + next.len();
        true
    }

    /// The keyboard's events while the page has it.
    fn keys(&mut self, ui: &Ui) {
        let events = ui.input(|i| i.events.clone());
        let page = ((self.viewport.height() / self.row_height(ui)).floor() as usize).max(1);
        for event in events {
            match event {
                Event::Text(text) if !text.is_empty() && text != "\n" && text != "\r" => self.insert(&text, true),
                Event::Ime(egui::ImeEvent::Commit(text)) if !text.is_empty() => self.insert(&text, true),
                Event::Paste(text) => self.insert(&text.replace("\r\n", "\n"), false),
                Event::Copy => {
                    if !self.selection().is_empty() {
                        ui.ctx().copy_text(self.text[self.selection()].to_owned());
                    }
                }
                Event::Cut => {
                    if !self.selection().is_empty() {
                        ui.ctx().copy_text(self.text[self.selection()].to_owned());
                        self.insert("", false);
                    }
                }
                Event::Key { key, pressed: true, modifiers, .. } => self.key(key, modifiers, page),
                _ => {}
            }
        }
    }

    fn key(&mut self, key: Key, m: Modifiers, page: usize) {
        let (extend, word) = (m.shift, m.command || m.alt);
        let row = self.row_of(self.caret);
        let vertical = |this: &mut Self, rows: isize| {
            let goal = this.goal.unwrap_or_else(|| this.column(this.caret));
            let target = row.saturating_add_signed(rows).min(this.rows.len().saturating_sub(1));
            let at = if rows < 0 && row == 0 {
                0
            } else if rows > 0 && row + 1 >= this.rows.len() {
                this.text.len()
            } else {
                this.at_column(target, goal)
            };
            this.move_to(at, extend);
            this.goal = Some(goal);
        };
        match key {
            Key::ArrowLeft => {
                let range = self.selection();
                let at = if !extend && !range.is_empty() {
                    range.start
                } else if word {
                    self.word(self.caret, true)
                } else {
                    self.prev_char(self.caret)
                };
                self.move_to(at, extend);
                self.goal = None;
            }
            Key::ArrowRight => {
                let range = self.selection();
                let at = if !extend && !range.is_empty() {
                    range.end
                } else if word {
                    self.word(self.caret, false)
                } else {
                    self.next_char(self.caret)
                };
                self.move_to(at, extend);
                self.goal = None;
            }
            Key::ArrowUp => vertical(self, -1),
            Key::ArrowDown => vertical(self, 1),
            Key::PageUp => vertical(self, -(page as isize)),
            Key::PageDown => vertical(self, page as isize),
            Key::Home if m.command => self.move_to(0, extend),
            Key::End if m.command => self.move_to(self.text.len(), extend),
            Key::Home => {
                // First to the line's text, then to its very start.
                let r = self.rows[row];
                let text_start =
                    if r.first { r.start + self.text[r.start..r.end].len() - self.text[r.start..r.end].trim_start().len() } else { r.start };
                let at = if self.caret == text_start { r.start } else { text_start };
                self.move_to(at, extend);
                self.goal = None;
            }
            Key::End => {
                self.move_to(self.rows[row].end, extend);
                self.goal = None;
            }
            Key::A if m.command => {
                self.anchor = 0;
                self.caret = self.text.len();
            }
            Key::Backspace => {
                if self.selection().is_empty() {
                    let from = if word { self.word(self.caret, true) } else { self.prev_char(self.caret) };
                    self.replace(from..self.caret, "", false);
                } else {
                    self.insert("", false);
                }
            }
            Key::Delete => {
                if self.selection().is_empty() {
                    let to = if word { self.word(self.caret, false) } else { self.next_char(self.caret) };
                    self.replace(self.caret..to, "", false);
                } else {
                    self.insert("", false);
                }
            }
            Key::Enter => self.new_line(),
            Key::Tab => {
                let range = self.selection();
                if m.shift {
                    self.indent_lines(true);
                } else if self.text[range].contains('\n') {
                    self.indent_lines(false);
                } else {
                    let unit = self.indent_unit();
                    self.insert(&unit, true);
                }
            }
            _ => {}
        }
    }

    // ---- drawing ---------------------------------------------------------------------------------

    fn font(&self) -> FontId {
        FontId::monospace(self.size)
    }

    fn row_height(&self, ui: &Ui) -> f32 {
        ui.fonts_mut(|f| f.row_height(&self.font())).max(1.0)
    }

    /// Colors for rows `first..last`: those of their blocks, worked out again when they change.
    fn colors(&mut self, first: usize, last: usize) {
        let mut from = (first / BLOCK).saturating_sub(1) * BLOCK;
        let mut to = (last / BLOCK + 1) * BLOCK;
        // Long rows (a file on one line) make blocks big: no more than CONTEXT bytes either side.
        if let (Some(top), Some(bottom)) = (self.rows.get(first), self.rows.get(last.saturating_sub(1))) {
            if self.rows[from].start + CONTEXT < top.start {
                from = self.row_of(top.start - CONTEXT);
            }
            if let Some(cut) = bottom.end.checked_add(CONTEXT).filter(|cut| *cut < self.text.len()) {
                to = to.min(self.row_of(cut) + 1);
            }
        }
        let Some(language) = self.language else { return };
        let (Some(start), Some(end)) =
            (self.rows.get(from).map(|r| r.start), self.rows.get(to.min(self.rows.len()).saturating_sub(1)).map(|r| r.end))
        else {
            return;
        };
        // A small file is colored whole, so every construct has what came before it.
        let (start, end) = if self.text.len() <= super::HIGHLIGHT_MAX { (0, self.text.len()) } else { (start, end) };
        if let Some((s, e, _)) = &self.colored {
            let typing = self.edited_at.is_some_and(|at| at.elapsed() < SETTLE);
            // The same text as colored, or typing that moved the colors along: still good. Once
            // the typing pauses, the edited text is colored again.
            let covers = *s <= self.rows[first].start && *e >= self.rows[last.saturating_sub(1)].end;
            if (*s == start && *e == end && self.edited_at.is_none()) || (typing && covers) {
                return;
            }
        }
        // From where the grammar can read it: a minified JSON's middle from an object's start, as
        // an array's items (cut anywhere, it doesn't parse and comes out plain), anything else from
        // its line's start.
        let (from, prefix) = self.parse_start(language, start);
        let source = format!("{prefix}{}", &self.text[from..end]);
        let shift = |at: usize| (at + from).checked_sub(prefix.len());
        let spans = syntax::Highlighter::new()
            .highlight(language, &source)
            .into_iter()
            .filter_map(|s| Some(syntax::Span { start: shift(s.start).unwrap_or(from), end: shift(s.end)?, kind: s.kind }))
            .filter(|s| s.start < s.end)
            .collect();
        self.colored = Some((start, end, spans));
        self.edited_at = None;
    }

    /// Where a piece of the text that begins at `start` is read from, and what's put before it.
    fn parse_start(&self, language: syntax::Language, start: usize) -> (usize, &'static str) {
        if start == 0 {
            return (0, "");
        }
        if language == syntax::Language::Json {
            let near = &self.text[start..self.text.ceil_char_boundary((start + 4096).min(self.text.len()))];
            return match near.find('{') {
                Some(at) => (start + at, "["),
                None => (start, ""),
            };
        }
        let line = self.text[..start].rfind('\n').map_or(0, |i| i + 1);
        (if start - line <= CONTEXT { line } else { start }, "")
    }

    /// Row `index` laid out, colored where its colors are known.
    fn layout(&self, ui: &Ui, index: usize, font: &FontId, base: Color32) -> std::sync::Arc<egui::Galley> {
        let row = &self.rows[index];
        let end = row.end;
        let mut job = LayoutJob::default();
        let format = |color| TextFormat { font_id: font.clone(), color, ..Default::default() };
        let dark = ui.visuals().dark_mode;
        let mut at = row.start;
        if let Some((_, _, spans)) = &self.colored {
            let skip = spans.partition_point(|s| s.end <= row.start);
            for span in &spans[skip..] {
                let (s, e) = (span.start.max(at), span.end.min(end));
                if s >= end {
                    break;
                }
                if e <= s || !self.text.is_char_boundary(s) || !self.text.is_char_boundary(e) {
                    continue;
                }
                if s > at {
                    job.append(&self.text[at..s], 0.0, format(base));
                }
                let color = if span.kind == syntax::HighlightKind::Default { base } else { super::token_color(span.kind, dark) };
                job.append(&self.text[s..e], 0.0, format(color));
                at = e;
            }
        }
        if at < end {
            job.append(&self.text[at..end], 0.0, format(base));
        }
        ui.fonts_mut(|f| f.layout_job(job))
    }

    /// The x of byte `at` in row `index`'s galley.
    fn x_in(&self, galley: &egui::Galley, index: usize, at: usize) -> f32 {
        let row = self.rows[index];
        let chars = self.text[row.start..at.clamp(row.start, row.end)].chars().count();
        galley.pos_from_cursor(CCursor::new(chars)).min.x
    }

    /// The byte under a point of the page (content coordinates from its top left).
    fn at_point(&self, ui: &Ui, point: egui::Vec2, gutter: f32, row_h: f32, base: Color32) -> usize {
        let index = (((point.y - TOP) / row_h).max(0.0) as usize).min(self.rows.len().saturating_sub(1));
        let galley = self.layout(ui, index, &self.font(), base);
        let chars = galley.cursor_from_pos(vec2(point.x - gutter, row_h / 2.0)).index.0;
        self.at_column(index, chars)
    }

    /// The JSON's problem, while the text is what was checked.
    pub(crate) fn json_problem(&self) -> Option<&json::Problem> {
        match &self.json_check {
            Some((revision, Err(problem))) if *revision == self.revision => Some(problem),
            _ => None,
        }
    }

    /// Where else the selected text is in rows `first..last`: when it's a short piece of one line
    /// with something other than spaces in it.
    fn same_on_screen(&self, first: usize, last: usize) -> Vec<Range<usize>> {
        let range = self.selection();
        let needle = &self.text[range.clone()];
        if needle.is_empty() || needle.len() > 200 || needle.contains('\n') || needle.trim().is_empty() {
            return Vec::new();
        }
        let (Some(top), Some(bottom)) = (self.rows.get(first), self.rows.get(last.saturating_sub(1))) else { return Vec::new() };
        let from = self.text.floor_char_boundary(top.start.saturating_sub(needle.len()));
        let to = self.text.ceil_char_boundary((bottom.end + needle.len()).min(self.text.len()));
        self.text[from..to].match_indices(needle).map(|(at, _)| from + at..from + at + needle.len()).filter(|r| *r != range).take(500).collect()
    }

    /// Byte offset of the `index`th character.
    fn byte_of_char(&self, index: usize) -> usize {
        self.text.char_indices().nth(index).map_or(self.text.len(), |(at, _)| at)
    }

    fn bars(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if self.find_open {
            egui::Frame::NONE.fill(cx.colors.panel).inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let field = ui.add(TextEdit::singleline(&mut self.find_query).desired_width(220.0).hint_text(tl!("Find")));
                    if std::mem::take(&mut self.focus_find) {
                        field.request_focus();
                    }
                    let entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.toggle_value(&mut self.find_case, "Aa").on_hover_text(tl!("Match case"));
                    if ui.button(tl!("Next")).clicked() || entered {
                        if !self.find_next() {
                            cx.status(tl!("Not found"));
                        }
                        if entered {
                            field.request_focus();
                        }
                    }
                    if self.replace_open {
                        ui.add(TextEdit::singleline(&mut self.replace_query).desired_width(180.0).hint_text(tl!("Replace with")));
                        if ui.button(tl!("Replace")).clicked() {
                            self.replace_current();
                        }
                        if ui.button(tl!("Replace All")).clicked() {
                            let n = self.replace_every();
                            cx.status(tl!("{n} replaced").replace("{n}", &n.to_string()));
                        }
                    }
                    if ui.small_button("×").clicked() || (field.has_focus() && ui.input(|i| i.key_pressed(Key::Escape))) {
                        self.find_open = false;
                        self.replace_open = false;
                        self.focus_editor = true;
                    }
                });
            });
        }
        if self.goto_open {
            egui::Frame::NONE.fill(cx.colors.panel).inner_margin(Margin::symmetric(8, 4)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(tl!("Go to Line"));
                    let field = ui.add(TextEdit::singleline(&mut self.goto_line).desired_width(80.0).hint_text(tl!("Line")));
                    if std::mem::take(&mut self.focus_goto) {
                        field.request_focus();
                    }
                    let go = ui.button(tl!("Go")).clicked() || (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                    if go && !self.jump() {
                        cx.status(tl!("No such line"));
                    }
                });
            });
        }
    }

    /// The mouse on the page: a press places the caret (Shift: extends) or, inside the selection,
    /// starts dragging it elsewhere; a drag selects; a double click takes a word and a triple click
    /// the line; a right click outside the selection moves the caret there. The I-beam over text.
    #[allow(clippy::too_many_arguments)]
    fn pointer(&mut self, ui: &Ui, response: &egui::Response, origin: Pos2, gutter: f32, row_h: f32, base: Color32, id: Id) {
        // The line numbers are pinned at the page's left edge.
        let text_left = self.viewport.left() + gutter - 6.0;
        if !self.autoscrolling && response.hovered() && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.x - origin.x > text_left) {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }
        let middle = ui.input(|i| i.pointer.middle_down());
        if !middle
            && !self.autoscrolling
            && let Some(pointer) = response.interact_pointer_pos()
        {
            // On a line number: its line's start.
            let pointer = if pointer.x - origin.x < text_left { Pos2::new(origin.x + gutter, pointer.y) } else { pointer };
            // Dragged past the top or bottom, the selection reaches a little further each frame,
            // faster the further out the pointer is.
            let mut point = pointer - origin;
            let (top, bottom) = (self.viewport.top(), self.viewport.bottom());
            if self.dragging && point.y > bottom {
                point.y = bottom + (point.y - bottom) * 0.25;
            } else if self.dragging && point.y < top {
                point.y = top - (top - point.y) * 0.25;
            }
            let at = self.at_point(ui, point, gutter, row_h, base);
            let selection = self.selection();
            let inside = !selection.is_empty() && at >= selection.start && at <= selection.end;
            let (pressed, secondary, shift) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.secondary_pressed(), i.modifiers.shift));
            if secondary {
                if !inside {
                    self.move_to(at, false);
                }
                ui.memory_mut(|m| m.request_focus(id));
            } else if pressed && response.is_pointer_button_down_on() {
                // Presses close together in time and place count up: a word, then the line.
                let now = ui.input(|i| i.time);
                let (last, place, count) = self.clicks;
                let count = if now - last < 0.45 && (pointer - place).length() < 6.0 { count % 3 + 1 } else { 1 };
                self.clicks = (now, pointer, count);
                self.moving = None;
                self.unit = None;
                match count {
                    2 | 3 => {
                        let unit = if count == 2 { Unit::Word } else { Unit::Line };
                        let range = self.unit_at(unit, at);
                        (self.anchor, self.caret) = (range.start, range.end);
                        self.unit = Some((unit, range.start, range.end));
                        self.dragging = true;
                        self.typing = false;
                    }
                    _ if inside && !shift => self.moving = Some((selection.start, selection.end, at, false)),
                    _ => {
                        self.dragging = true;
                        self.move_to(at, shift);
                    }
                }
                ui.memory_mut(|m| m.request_focus(id));
            } else if let Some(moving) = self.moving.as_mut() {
                moving.2 = at;
                moving.3 |= ui.input(|i| i.pointer.is_decidedly_dragging());
            } else if self.dragging && response.dragged() {
                match self.unit {
                    // By words or lines: from the first one taken to the one under the pointer.
                    Some((unit, start, end)) => {
                        let range = self.unit_at(unit, at);
                        (self.anchor, self.caret) = if at < start { (end, range.start) } else { (start, range.end.max(end)) };
                        self.follow = true;
                    }
                    None => self.move_to(at, true),
                }
                // Past the page's top or bottom, it goes on scrolling while the button is held.
                let y = pointer.y - origin.y;
                if y < self.viewport.top() || y > self.viewport.bottom() {
                    ui.ctx().request_repaint();
                }
            }
            self.goal = None;
        }
        if !ui.input(|i| i.pointer.primary_down()) {
            self.dragging = false;
            self.unit = None;
            if let Some((lo, hi, at, moved)) = self.moving.take() {
                if moved && (at < lo || at > hi) {
                    self.move_text(lo..hi, at);
                } else if !moved {
                    self.move_to(at, false);
                }
            }
        }
        if self.moving.is_some_and(|m| m.3) {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }
    }

    /// The word (or run of spaces, or of other characters) at `at`, or its whole line with the
    /// line's end.
    fn unit_at(&self, unit: Unit, at: usize) -> Range<usize> {
        match unit {
            Unit::Word => {
                let start = self.word(self.next_char(at), true).min(at);
                let end = self.word(at, false);
                let end = (self.text[start..end].trim_end().len() + start).max(self.next_char(at).min(end));
                start..end.max(start)
            }
            Unit::Line => {
                let line = self.line_span(at);
                line.start..(line.end + 1).min(self.text.len())
            }
        }
    }

    /// `(selected characters, lines)` for the status bar: counted once per selection.
    fn selected_counts(&self) -> Option<(usize, usize)> {
        let range = self.selection();
        if range.is_empty() {
            return None;
        }
        let (a, b, revision, chars, lines) = self.counted.get();
        if (a, b, revision) == (range.start, range.end, self.revision) {
            return Some((chars, lines));
        }
        let piece = &self.text[range.clone()];
        let (chars, lines) = (piece.chars().count(), piece.matches('\n').count() + 1);
        self.counted.set((range.start, range.end, self.revision, chars, lines));
        Some((chars, lines))
    }

    /// The selection as the status bar says it: `12 selected`, or with lines when it spans some.
    fn selected_note(&self) -> Option<String> {
        let (chars, lines) = self.selected_counts()?;
        Some(if lines > 1 {
            tl!("{n} selected ({lines} lines)").replace("{n}", &chars.to_string()).replace("{lines}", &lines.to_string())
        } else {
            tl!("{n} selected").replace("{n}", &chars.to_string())
        })
    }

    /// The right-click menu, as the small editor's.
    fn menu(&mut self, ui: &mut Ui, id: Id) {
        ui.set_min_width(200.0);
        let selected = !self.selection().is_empty();
        if ui.add_enabled(!self.undo.is_empty(), egui::Button::new(tl!("Undo"))).clicked() {
            self.step(true);
            ui.close();
        }
        if ui.add_enabled(!self.redo.is_empty(), egui::Button::new(tl!("Redo"))).clicked() {
            self.step(false);
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(selected, egui::Button::new(tl!("Cut"))).clicked() {
            ui.ctx().copy_text(self.text[self.selection()].to_owned());
            self.insert("", false);
            ui.close();
        }
        if ui.add_enabled(selected, egui::Button::new(tl!("Copy"))).clicked() {
            ui.ctx().copy_text(self.text[self.selection()].to_owned());
            ui.close();
        }
        if ui.button(tl!("Paste")).clicked() {
            ui.memory_mut(|m| m.request_focus(id));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            ui.close();
        }
        if ui.add_enabled(selected, egui::Button::new(tl!("Delete"))).clicked() {
            self.insert("", false);
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(!self.text.is_empty(), egui::Button::new(tl!("Select All"))).clicked() {
            self.anchor = 0;
            self.caret = self.text.len();
            ui.close();
        }
        ui.separator();
        if ui.button(tl!("Find")).clicked() {
            self.find_open = true;
            self.focus_find = true;
            ui.close();
        }
        if ui.button(tl!("Replace")).clicked() {
            self.find_open = true;
            self.replace_open = true;
            self.focus_find = true;
            ui.close();
        }
        if ui.button(tl!("Go to Line")).clicked() {
            self.goto_open = true;
            self.focus_goto = true;
            ui.close();
        }
        ui.separator();
        if self.comment.is_some() && ui.button(tl!("Toggle Comment")).clicked() {
            self.toggle_comment();
            ui.close();
        }
        if ui.button(tl!("Indent")).clicked() {
            self.indent_lines(false);
            ui.close();
        }
        if ui.button(tl!("Outdent")).clicked() {
            self.indent_lines(true);
            ui.close();
        }
        if ui.button(tl!("Format Document")).clicked() {
            self.reformat();
            ui.close();
        }
        ui.separator();
        if ui.checkbox(&mut self.wrap, tl!("Wrap Lines")).changed() {
            ui.close();
        }
        ui.add_enabled_ui(!self.wrap, |ui| {
            if ui.checkbox(&mut self.line_numbers, tl!("Line Numbers")).changed() {
                ui.close();
            }
        });
    }

    /// Up, Down, Enter, Tab and Escape for the list of suggestions while it's open.
    fn suggest_keys(&mut self, ui: &Ui) {
        if self.suggest.is_empty() {
            return;
        }
        let up = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
        let down = !up && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
        let accept = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter) || i.consume_key(Modifiers::NONE, Key::Tab));
        let dismiss = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if up {
            self.suggest_at = if self.suggest_at == 0 { self.suggest.len() - 1 } else { self.suggest_at - 1 };
        } else if down {
            self.suggest_at = (self.suggest_at + 1) % self.suggest.len();
        } else if accept {
            self.accept_suggestion();
        } else if dismiss {
            self.suggest_closed = Some(std::mem::take(&mut self.suggest_prefix));
            self.suggest.clear();
        }
    }

    fn accept_suggestion(&mut self) {
        let Some(word) = self.suggest.get(self.suggest_at).cloned() else { return };
        let start = self.caret.saturating_sub(self.suggest_prefix.len());
        self.suggest.clear();
        if self.text.get(start..self.caret) == Some(self.suggest_prefix.as_str()) {
            self.replace(start..self.caret, &word, false);
        }
        self.suggest_closed = Some(word);
    }

    /// The words offered for the word being typed: the language's, and those written near the
    /// caret (the file's would take too long to gather in a big file).
    fn refresh_suggest(&mut self, focused: bool) {
        let Some(language) = self.language.filter(|_| focused && self.code && self.caret == self.anchor) else {
            self.suggest.clear();
            return;
        };
        let line = self.line_span(self.caret);
        let from = self.text.floor_char_boundary(self.caret.saturating_sub(256).max(line.start));
        let to = self.text.ceil_char_boundary((self.caret + 64).min(line.end));
        let caret = self.text[from..self.caret].chars().count();
        let Some(prefix) = complete::prefix(language, &self.text[from..to], caret).map(str::to_owned) else {
            self.suggest.clear();
            self.suggest_closed = None;
            return;
        };
        if self.suggest_closed.as_deref() == Some(prefix.as_str()) {
            self.suggest.clear();
            return;
        }
        self.suggest_closed = None;
        let place = self.caret / WORDS_AROUND;
        if self.words.0 != self.revision || self.words.1 != place {
            let start = self.text.floor_char_boundary(self.caret.saturating_sub(WORDS_AROUND));
            let end = self.text.ceil_char_boundary((self.caret + WORDS_AROUND).min(self.text.len()));
            self.words = (self.revision, place, complete::file_words(language, &self.text[start..end]));
        }
        let next = complete::suggest(language, &self.words.2, &prefix);
        if self.suggest_prefix != prefix || next != self.suggest {
            self.suggest_at = 0;
        }
        self.suggest_prefix = prefix;
        self.suggest = next;
        if !self.suggest.is_empty() {
            self.suggest_at = self.suggest_at.min(self.suggest.len() - 1);
        }
    }

    fn show_suggest(&mut self, ui: &mut Ui, anchor: Rect) {
        if self.suggest.is_empty() {
            return;
        }
        let words = self.suggest.clone();
        let mut pick = None;
        let font = self.font();
        egui::Popup::new(
            ui.scope_id().with("big-complete"),
            ui.ctx().clone(),
            egui::PopupAnchor::ParentRect(anchor),
            egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("big-complete-layer")),
        )
        .gap(4.0)
        .show(|ui| {
            ui.style_mut().override_font_id = Some(font);
            ui.set_min_width(160.0);
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for (index, word) in words.iter().enumerate() {
                    let row = ui.selectable_label(index == self.suggest_at, word);
                    if index == self.suggest_at {
                        row.scroll_to_me(None);
                    }
                    if row.hovered() {
                        self.suggest_at = index;
                    }
                    if row.clicked() {
                        pick = Some(index);
                    }
                }
            });
        });
        if let Some(index) = pick {
            self.suggest_at = index;
            self.accept_suggestion();
        }
    }

    /// The next match after the selection (round to the start), selected.
    fn find_next(&mut self) -> bool {
        if self.find_query.is_empty() {
            return false;
        }
        let from = self.selection().end;
        let found = find(&self.text, &self.find_query, from, self.find_case).or_else(|| find(&self.text, &self.find_query, 0, self.find_case));
        match found {
            Some(at) => {
                self.anchor = at;
                self.caret = at + self.find_query.len();
                self.follow = true;
                self.typing = false;
                true
            }
            None => false,
        }
    }

    /// The selected match replaced, and the next one selected.
    fn replace_current(&mut self) {
        let range = self.selection();
        let matches = !self.find_query.is_empty()
            && find(&self.text, &self.find_query, range.start, self.find_case) == Some(range.start)
            && range.len() == self.find_query.len();
        if matches {
            let with = self.replace_query.clone();
            self.replace(range, &with, false);
        }
        self.find_next();
    }

    fn replace_every(&mut self) -> usize {
        if self.find_query.is_empty() {
            return 0;
        }
        let mut next = String::with_capacity(self.text.len());
        let (mut at, mut n) = (0, 0);
        while let Some(found) = find(&self.text, &self.find_query, at, self.find_case) {
            next.push_str(&self.text[at..found]);
            next.push_str(&self.replace_query);
            at = found + self.find_query.len();
            n += 1;
        }
        next.push_str(&self.text[at..]);
        self.rewrite(&next, None);
        n
    }

    fn jump(&mut self) -> bool {
        let Some(line) = self.goto_line.trim().parse::<usize>().ok().filter(|l| *l >= 1 && *l <= self.lines) else { return false };
        let row = self.rows.partition_point(|r| r.line < line - 1);
        let at = self.rows[row].start;
        self.move_to(at, false);
        self.goto_open = false;
        self.focus_editor = true;
        true
    }

    /// Format Document over the whole text, the caret kept at its line.
    fn reformat(&mut self) -> bool {
        let whole = self.json.is_some_and(|k| k != json::Kind::Lines);
        let next = format::document(&self.text, self.language, whole, self.options.tab_size, self.options.insert_spaces);
        let line = self.rows[self.row_of(self.caret)].line;
        let changed = self.rewrite(&next, None);
        let row = self.rows.partition_point(|r| r.line < line).min(self.rows.len().saturating_sub(1));
        let at = self.rows[row].start;
        self.move_to(at, false);
        changed
    }

    fn toggle_pretty(&mut self) -> Result<()> {
        let kind = self.json.ok_or("This isn't a JSON file")?;
        if kind == json::Kind::Lines {
            return Err(tl!("JSON Lines keep one value a line").into());
        }
        if let Err(problem) = json::check(&self.text, kind) {
            return Err(format!("{} ({} {}, {} {})", problem.message, tl!("line"), problem.line, tl!("column"), problem.column));
        }
        let next = if json::is_pretty(&self.text) {
            if json::has_comments(&self.text) {
                return Err(tl!("This JSON has comments, which one line would lose").into());
            }
            json::compact(&self.text, kind)
        } else {
            json::pretty(&self.text, kind, self.options.tab_size, self.options.insert_spaces)
        };
        let next = next.ok_or(tl!("This isn't valid JSON"))?;
        self.rewrite(&next, Some((0, 0)));
        Ok(())
    }

    fn check_json(&mut self) -> Option<std::result::Result<json::Summary, json::Problem>> {
        let kind = self.json?;
        let result = json::check(&self.text, kind);
        self.problem_at = result.as_ref().err().map(|p| self.byte_of_char(p.index));
        self.json_check = Some((self.revision, result.clone()));
        Some(result)
    }
}

/// Byte offset of `query` in `text` at or after `from`; ASCII letters of either case when not `case`.
fn find(text: &str, query: &str, from: usize, case: bool) -> Option<usize> {
    let from = from.min(text.len());
    if case {
        return text[from..].find(query).map(|at| at + from);
    }
    let (hay, needle) = (text.as_bytes(), query.as_bytes());
    let first = needle.first()?.to_ascii_lowercase();
    (from..=hay.len().checked_sub(needle.len())?)
        .find(|&i| hay[i].to_ascii_lowercase() == first && text.is_char_boundary(i) && hay[i..i + needle.len()].eq_ignore_ascii_case(needle))
}

/// A JSON problem's place: a wavy red line under the character at `at`.
fn paint_problem(painter: &egui::Painter, at: Pos2, width: f32, row_h: f32) {
    let red = Color32::from_rgb(230, 70, 60);
    let y = at.y + row_h - 1.0;
    let points: Vec<Pos2> = (0u8..=6).map(|k| Pos2::new(at.x + width * f32::from(k) / 6.0, y + if k % 2 == 0 { 0.0 } else { 2.0 })).collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.3, red)));
}

impl Content for Editor {
    fn kind(&self) -> String {
        tl!(self.kind).to_owned()
    }

    fn view(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.options = cx.editor;
        if !self.tuned {
            self.tuned = true;
            if cx.editor.font_size > 0.0 {
                self.size = cx.editor.font_size;
            }
            self.line_numbers = cx.editor.line_numbers;
            self.wrap = match cx.editor.wrap {
                TextWrap::Always => true,
                TextWrap::Never => false,
                TextWrap::Auto => !self.code,
            };
        }
        let id = ui.scope_id().with("big-text-page");
        let rect = ui.max_rect();
        // The middle button scrolls as in the CSV table (`viewer_core::autoscroll`): a click leaves
        // a mark, and the page scrolls towards the pointer. Its clicks never place the caret.
        let scrolling = self.autoscroll.active();
        self.autoscroll.update(ui, rect);
        self.autoscrolling = scrolling || self.autoscroll.active();
        let zoom = super::text_zoom(self.size, self.options.font_size);
        let wanted = super::wheel_zoom(ui, rect, zoom);
        if wanted != zoom {
            self.set_size(self.size * wanted / zoom);
        }
        ui.painter().rect_filled(rect, 0.0, super::paper(ui.visuals().dark_mode, cx.colors.canvas));
        self.bars(ui, cx);
        // Through the toolkit's focus service (Cyberdog), which holds the keyboard inside its dialogs: egui's own
        // request would be overruled. A measuring pass takes no request, so it is kept until one does.
        if self.focus_editor && gui::ui::runtime::focus::request(ui.ctx(), gui::ui::runtime::focus::FocusTarget::Id(id)) {
            self.focus_editor = false;
        }
        let focused = ui.memory(|m| m.has_focus(id));
        if focused {
            ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false }));
            self.suggest_keys(ui);
            self.keys(ui);
        }
        self.refresh_suggest(focused);
        if self.json.is_some()
            && self.text.len() <= super::JSON_LIVE
            && self.json_check.as_ref().is_none_or(|(revision, _)| *revision != self.revision)
        {
            self.check_json();
        }

        let font = self.font();
        let row_h = self.row_height(ui);
        let char_w = ui.painter().layout_no_wrap("0000000000".into(), font.clone(), Color32::PLACEHOLDER).size().x / 10.0;
        let gutter = if self.line_numbers { self.lines.to_string().len() as f32 * char_w + 20.0 } else { 10.0 };
        // Wrapping: rows as wide as the page (cut at a space where there's one), made again when
        // the page's width in characters changes.
        let columns = (((ui.available_width() - gutter - 28.0) / char_w).floor().max(20.0)) as usize;
        let row_bytes = if self.wrap { columns } else { ROW_BYTES };
        if row_bytes != self.row_bytes {
            self.row_bytes = row_bytes;
            self.rebuild();
            self.follow = true;
        }
        // The caret into view: scrolled the least that shows it.
        if std::mem::take(&mut self.follow) && self.viewport.is_positive() {
            let index = self.row_of(self.caret);
            let y = TOP + index as f32 * row_h;
            let x = gutter + self.column(self.caret) as f32 * char_w;
            let view = self.viewport;
            let top = if y < view.top() {
                y - row_h
            } else if y + row_h > view.bottom() {
                y + 2.0 * row_h - view.height()
            } else {
                view.top()
            };
            let left = if x < view.left() + gutter {
                x - gutter - 4.0 * char_w
            } else if x + char_w > view.right() {
                x + 8.0 * char_w - view.width()
            } else {
                view.left()
            };
            if top != view.top() || left != view.left() {
                self.scroll_to = Some(vec2(left.max(0.0), top.max(0.0)));
            }
        }
        let mut scroll = if self.wrap { ScrollArea::vertical() } else { ScrollArea::both() }
            .id_salt("text-view")
            .auto_shrink([false, false])
            .wheel_scroll_multiplier(vec2(super::WHEEL_SCROLL, super::WHEEL_SCROLL));
        if let Some(offset) = self.scroll_to.take() {
            scroll = scroll.vertical_scroll_offset(offset.y).horizontal_scroll_offset(offset.x);
        }
        let dark = ui.visuals().dark_mode;
        let (text_color, dim, canvas) = (cx.colors.text, cx.colors.text_dim, super::paper(dark, cx.colors.canvas));
        let selection_bg = ui.visuals().selection.bg_fill;
        // The caret blinks as egui's text fields do, steady again for a while after it moves.
        let now = ui.input(|i| i.time);
        let state = (self.caret, self.anchor, self.revision);
        if state != self.blink_state {
            self.blink_state = state;
            self.blink_from = now;
        }
        let cursor_style = ui.visuals().text_cursor.clone();
        let cycle = (cursor_style.on_duration + cursor_style.off_duration).max(0.1);
        let phase = ((now - self.blink_from) as f32) % cycle;
        let caret_on = !cursor_style.blink || phase < cursor_style.on_duration;
        if focused && cursor_style.blink {
            let wait = if caret_on { cursor_style.on_duration - phase } else { cycle - phase };
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f32(wait.max(0.01)));
        }
        let mut caret_rect = None;
        scroll.show_viewport(ui, |ui, viewport| {
            self.viewport = viewport;
            let total = vec2(gutter + self.widest as f32 * char_w + 40.0, self.rows.len() as f32 * row_h + TOP + 40.0);
            let (area, _) = ui.allocate_exact_size(total.max(viewport.size()), Sense::hover());
            let response = ui.interact(area, id, Sense::click_and_drag());
            let origin = area.min;
            self.pointer(ui, &response, origin, gutter, row_h, text_color, id);
            response.context_menu(|ui| self.menu(ui, id));

            let first = (viewport.top() / row_h).floor().max(0.0) as usize;
            let last = ((viewport.bottom() / row_h).ceil() as usize + 1).min(self.rows.len());
            self.colors(first, last);
            if self.edited_at.is_some() {
                ui.ctx().request_repaint_after(SETTLE);
            }
            let selection = self.selection();
            let caret_row = self.row_of(self.caret);
            let selection_bg = if focused { selection_bg } else { selection_bg.gamma_multiply(0.55) };
            // The selected text where else it is on screen (a word, a short piece of a line).
            let same = self.same_on_screen(first, last);
            let same_fill = selection_bg.gamma_multiply(0.35);
            let problem = self.json_problem().and(self.problem_at);
            let drop_at = self.moving.filter(|(lo, hi, at, moved)| *moved && (at < lo || at > hi)).map(|(_, _, at, _)| at);
            let painter = ui.painter();
            let full = egui::Rangef::new(origin.x, origin.x + area.width().max(viewport.right()));
            for index in first..last {
                let y = origin.y + TOP + index as f32 * row_h;
                let row = self.rows[index];
                if index == caret_row {
                    painter.rect_filled(Rect::from_x_y_ranges(full, y..=y + row_h), 0.0, super::current_line_tint(dark));
                }
                let galley = self.layout(ui, index, &font, text_color);
                let at = Pos2::new(origin.x + gutter, y);
                // The selection behind the row's text (past its end when it takes the line's end).
                if selection.start < selection.end && selection.start <= row.end && selection.end >= row.start {
                    let left = self.x_in(&galley, index, selection.start);
                    let mut right = self.x_in(&galley, index, selection.end);
                    if selection.end > row.end {
                        right += char_w * 0.6;
                    }
                    painter.rect_filled(Rect::from_min_max(Pos2::new(at.x + left, y), Pos2::new(at.x + right, y + row_h)), 3.0, selection_bg);
                }
                for found in same.iter().filter(|r| r.start < row.end && r.end > row.start) {
                    let left = self.x_in(&galley, index, found.start);
                    let right = self.x_in(&galley, index, found.end);
                    let rect = Rect::from_min_max(Pos2::new(at.x + left, y + 1.0), Pos2::new(at.x + right, y + row_h - 1.0));
                    painter.rect(rect, 3.0, same_fill, egui::Stroke::new(1.0, selection_bg), egui::StrokeKind::Inside);
                }
                if let Some(bad) = problem.filter(|b| *b >= row.start && *b <= row.end && self.row_of(*b) == index) {
                    paint_problem(painter, Pos2::new(at.x + self.x_in(&galley, index, bad), y), char_w, row_h);
                }
                // Where a dragged selection would land.
                if let Some(drop) = drop_at.filter(|d| self.row_of(*d) == index) {
                    let x = at.x + self.x_in(&galley, index, drop);
                    painter.vline(x, egui::Rangef::new(y, y + row_h), egui::Stroke::new(2.0, dim));
                }
                if focused && index == caret_row {
                    let x = at.x + self.x_in(&galley, index, self.caret);
                    let rect = Rect::from_min_size(Pos2::new(x, y), vec2(cursor_style.stroke.width.max(1.0), row_h));
                    caret_rect = Some(rect);
                    if caret_on {
                        painter.vline(x, egui::Rangef::new(y, y + row_h), cursor_style.stroke);
                    }
                    ui.ctx().output_mut(|o| {
                        o.ime = Some(egui::output::IMEOutput {
                            owner: id,
                            context_generation: 0,
                            purpose: egui::IMEPurpose::Normal,
                            rect: area,
                            cursor_rect: rect,
                            should_interrupt_composition: false,
                            reset_request: None,
                            change_cause: egui::output::ImeChangeCause::Other,
                            surrounding_text: egui::output::IMESurroundingText::Unavailable,
                        });
                    });
                }
                painter.galley(at, galley, text_color);
            }
            // The line numbers stay at the page's left edge while the text scrolls across, over
            // the text that goes under them.
            // From the scroll area's visible edge, which stays put, on a whole pixel (Cyberdog): the origin and the
            // scroll offset each move by fractions, and their sum wobbled a pixel either way as the text scrolled.
            let left = ui.clip_rect().left().round();
            let rows = egui::Rangef::new(origin.y + viewport.top(), origin.y + viewport.bottom());
            painter.rect_filled(Rect::from_x_y_ranges(left..=left + gutter - 6.0, rows), 0.0, canvas);
            for index in first..last {
                let y = origin.y + TOP + index as f32 * row_h;
                let row = self.rows[index];
                if index == caret_row {
                    painter.rect_filled(Rect::from_x_y_ranges(left..=left + gutter - 6.0, y..=y + row_h), 0.0, super::current_line_tint(dark));
                }
                if row.first && self.line_numbers {
                    let number = painter.layout_no_wrap((row.line + 1).to_string(), font.clone(), dim);
                    painter.galley(Pos2::new(left + gutter - 12.0 - number.size().x, y), number, dim);
                }
                if problem.is_some_and(|b| b >= row.start && b <= row.end && self.row_of(b) == index) {
                    painter.circle_filled(Pos2::new(left + 5.0, y + row_h / 2.0), 3.0, Color32::from_rgb(230, 70, 60));
                }
            }
            if self.line_numbers {
                painter.vline(left + gutter - 6.0, rows, ui.visuals().widgets.noninteractive.bg_stroke);
            }
        });
        if let Some(anchor) = caret_rect.filter(|_| focused) {
            self.show_suggest(ui, anchor);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if self.json.is_none() {
            return;
        }
        ui.separator();
        let (mark, color) = match &self.json_check {
            Some((revision, Ok(_))) if *revision == self.revision => ("✔", Color32::from_rgb(70, 170, 90)),
            Some((revision, Err(_))) if *revision == self.revision => ("⚠", Color32::from_rgb(230, 70, 60)),
            _ => ("?", cx.colors.text_dim),
        };
        let check = ui.button(RichText::new(format!("{mark} {}", tl!("Check JSON"))).color(color));
        if check.on_hover_text(tl!("Check the JSON and show what's wrong, and where, in Properties")).clicked() {
            let _ = self.run("text.jsonCheck", &Value::Null, cx);
        }
        let (label, hint) = if json::is_pretty(&self.text) {
            (tl!("Compact"), tl!("Put the JSON on one line"))
        } else {
            (tl!("Pretty"), tl!("Lay the JSON out over lines, indented"))
        };
        if self.json != Some(json::Kind::Lines) && ui.button(label).on_hover_text(hint).clicked() {
            let _ = self.run("text.jsonPretty", &Value::Null, cx);
        }
    }

    fn info(&mut self, ui: &mut Ui, _cx: &mut Cx) {
        let row = |ui: &mut Ui, label: &str, value: String| {
            ui.label(RichText::new(label).weak());
            ui.label(value);
            ui.end_row();
        };
        if self.chars.0 != self.revision {
            self.chars = (self.revision, self.text.chars().count());
        }
        egui::Grid::new("text-info").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
            row(ui, tl!("Lines"), self.lines.to_string());
            row(ui, tl!("Characters"), self.chars.1.to_string());
            ui.label(RichText::new(tl!("Encoding")).weak());
            let current = self.charset;
            if let Some(next) = super::hover_choice(ui, current.label(), |ui| charset::encoding_menu(ui, current)) {
                self.set_charset(next);
            }
            ui.end_row();
            ui.label(RichText::new(tl!("Line endings")).weak());
            let endings = self.endings;
            if let Some(next) = super::hover_choice(ui, tl!(endings.label()).to_owned(), |ui| charset::endings_menu(ui, endings)) {
                self.endings = next;
            }
            ui.end_row();
        });
        if self.json.is_none() {
            return;
        }
        ui.add_space(10.0);
        ui.separator();
        ui.label(RichText::new(tl!(self.kind)).strong());
        let result = match &self.json_check {
            Some((revision, result)) if *revision == self.revision => result.clone(),
            _ => {
                ui.label(RichText::new(tl!("Not checked yet: too big to check as it's typed (Check JSON)")).weak());
                return;
            }
        };
        match result {
            Ok(summary) => {
                ui.label(RichText::new(format!("✔ {}", tl!("Valid JSON"))).color(Color32::from_rgb(70, 170, 90)));
                egui::Grid::new("big-json-info").num_columns(2).spacing(vec2(12.0, 6.0)).show(ui, |ui| {
                    if self.json == Some(json::Kind::Lines) {
                        row(ui, tl!("Values"), summary.values.to_string());
                    }
                    row(ui, tl!("Objects"), summary.objects.to_string());
                    row(ui, tl!("Arrays"), summary.arrays.to_string());
                    row(ui, tl!("Depth"), summary.depth.to_string());
                });
            }
            Err(problem) => {
                ui.label(RichText::new(format!("⚠ {}", tl!("Not valid JSON"))).color(Color32::from_rgb(230, 70, 60)).strong());
                ui.add(egui::Label::new(&problem.message).wrap());
                ui.label(RichText::new(format!("{} {}, {} {}", tl!("Line"), problem.line, tl!("column"), problem.column)).weak());
                // The line around the place, and a caret under it.
                if let Some(at) = self.problem_at {
                    let line = self.line_span(at);
                    let chars: Vec<char> = self.text[line].trim_end_matches('\r').chars().collect();
                    let from = problem.column.saturating_sub(1).saturating_sub(24);
                    let shown: String = chars.iter().skip(from).take(48).map(|c| if *c == '\t' { ' ' } else { *c }).collect();
                    let caret = format!("{}^", " ".repeat(problem.column.saturating_sub(1) - from));
                    ui.add(egui::Label::new(RichText::new(format!("{shown}\n{caret}")).monospace().small()).extend());
                }
                if ui.button(tl!("Show in the text")).clicked() {
                    let at = self.byte_of_char(problem.index);
                    self.anchor = at;
                    self.caret = self.next_char(at);
                    self.follow = true;
                    self.focus_editor = true;
                }
            }
        }
    }

    fn status(&self) -> Option<String> {
        let row = self.rows[self.row_of(self.caret)];
        let line_start = self.line_span(self.caret).start;
        let column = self.text[line_start..self.caret].chars().count() + 1;
        let mut parts = vec![format!("{} {}, {} {column}", tl!("Ln"), row.line + 1, tl!("Col"))];
        parts.extend(self.selected_note());
        parts.extend([format!("{} {}", self.lines, tl!("lines")), tl!(self.endings.label()).to_owned(), self.charset.label()]);
        Some(parts.join("  ·  "))
    }

    fn status_ui(&mut self, ui: &mut Ui, _cx: &mut Cx) {
        ui.spacing_mut().item_spacing.x = 0.0;
        let dim = ui.visuals().override_text_color.unwrap_or(ui.visuals().text_color());
        let line_start = self.line_span(self.caret).start;
        let column = self.text[line_start..self.caret].chars().count() + 1;
        let line = self.rows[self.row_of(self.caret)].line + 1;
        let name = if self.options.insert_spaces { tl!("Spaces") } else { tl!("Tabs") };
        let mut plain = vec![format!("{} {line}, {} {column}", tl!("Ln"), tl!("Col"))];
        plain.extend(self.selected_note());
        plain.push(format!("{} {}", self.lines, tl!("lines")));
        plain.push(format!("{name} {}", self.options.tab_size));
        ui.label(RichText::new(plain.join("  ·  ")).color(dim));
        ui.label(RichText::new("  ·  ").color(dim));
        let endings = self.endings;
        if let Some(next) = super::hover_choice(ui, tl!(endings.label()).to_owned(), |ui| charset::endings_menu(ui, endings)) {
            self.endings = next;
        }
        ui.label(RichText::new("  ·  ").color(dim));
        let current = self.charset;
        if let Some(next) = super::hover_choice(ui, current.label(), |ui| charset::encoding_menu(ui, current)) {
            self.set_charset(next);
        }
    }

    fn zoom(&self) -> Option<f32> {
        Some(super::text_zoom(self.size, self.options.font_size))
    }

    fn run(&mut self, id: &str, _params: &Value, cx: &mut Cx) -> Result<Value> {
        self.options = cx.editor;
        match id {
            "text.find" => {
                self.find_open = true;
                self.focus_find = true;
                if !self.selection().is_empty() && !self.text[self.selection()].contains('\n') {
                    self.find_query = self.text[self.selection()].to_owned();
                }
            }
            "text.replace" => {
                self.find_open = true;
                self.replace_open = true;
                self.focus_find = true;
            }
            "text.goto" => {
                self.goto_open = true;
                self.focus_goto = true;
            }
            "text.format" => {
                if !self.reformat() {
                    cx.status(tl!("Nothing to format"));
                }
            }
            "text.comment" => {
                if !self.toggle_comment() {
                    return Err(tl!("This file has no line comments").into());
                }
            }
            "text.indent" => self.indent_lines(false),
            "text.outdent" => self.indent_lines(true),
            "text.wrap" => self.wrap = !self.wrap,
            "text.lineNumbers" => self.line_numbers = !self.line_numbers,
            "text.larger" => self.set_size(self.size + 1.0),
            "text.smaller" => self.set_size(self.size - 1.0),
            "text.resetSize" => self.set_size(if cx.editor.font_size > 0.0 { cx.editor.font_size } else { SIZE_DEFAULT }),
            "text.jsonCheck" => {
                let result = self.check_json().ok_or("This isn't a JSON file")?;
                match result {
                    Ok(_) => cx.status(tl!("The JSON is valid")),
                    Err(problem) => {
                        let at = self.byte_of_char(problem.index);
                        self.anchor = at;
                        self.caret = self.next_char(at);
                        self.follow = true;
                        self.focus_editor = true;
                        cx.status(format!("{} ({} {}, {} {})", problem.message, tl!("line"), problem.line, tl!("column"), problem.column));
                    }
                }
                cx.commands.push(("window.panel".into(), serde_json::json!({ "panel": "properties", "show": true })));
            }
            "text.jsonPretty" => {
                if let Err(e) = self.toggle_pretty() {
                    cx.status(e.clone());
                    return Err(e);
                }
            }
            "edit.undo" | "edit.redo" => {
                if !self.step(id == "edit.undo") {
                    return Err(if id == "edit.undo" { "Nothing to undo" } else { "Nothing to redo" }.into());
                }
            }
            "edit.selectAll" => {
                self.anchor = 0;
                self.caret = self.text.len();
            }
            _ => return Err(format!("unknown command: {id}")),
        }
        Ok(Value::Null)
    }

    fn enabled(&self, id: &str) -> bool {
        match id {
            "text.comment" => self.comment.is_some(),
            "text.jsonCheck" => self.json.is_some(),
            "text.jsonPretty" => self.json.is_some_and(|k| k != json::Kind::Lines),
            "text.lineNumbers" => !self.wrap,
            "edit.undo" => !self.undo.is_empty(),
            "edit.redo" => !self.redo.is_empty(),
            _ => true,
        }
    }

    fn checked(&self, id: &str) -> Option<bool> {
        match id {
            "text.find" => Some(self.find_open),
            "text.lineNumbers" => Some(self.line_numbers && !self.wrap),
            "text.wrap" => Some(self.wrap),
            _ => None,
        }
    }

    fn memory(&self) -> usize {
        let undo: usize = self.undo.iter().chain(&self.redo).map(|c| c.removed.capacity() + c.inserted.capacity()).sum();
        self.text.capacity() + self.rows.capacity() * std::mem::size_of::<Row>() + undo
    }

    fn is_dirty(&self) -> bool {
        self.state() != self.saved_id || self.charset != self.loaded_charset || self.endings != self.loaded_endings
    }

    fn unsaved_bytes(&self, _path: &Path) -> Option<Vec<u8>> {
        self.is_dirty().then(|| charset::encode(self.charset, self.endings, &self.text))
    }

    fn restore_unsaved(&mut self, bytes: &[u8]) -> bool {
        let (charset, endings, text) = charset::open_bytes(bytes);
        self.charset = charset;
        self.endings = endings;
        self.rewrite(&text, Some((0, 0)));
        true
    }

    fn save(&mut self, _path: &Path) -> Result<Vec<u8>> {
        if self.options.format_on_save {
            self.reformat();
        } else if self.options.trim_trailing {
            let next = edit::trim_trailing(&self.text);
            self.rewrite(&next, None);
        }
        let bytes = if self.is_dirty() { charset::encode(self.charset, self.endings, &self.text) } else { self.original.clone() };
        self.encoded = bytes.clone();
        Ok(bytes)
    }

    fn saved(&mut self) {
        self.saved_id = self.state();
        self.loaded_charset = self.charset;
        self.loaded_endings = self.endings;
        self.original = std::mem::take(&mut self.encoded);
    }

    fn saved_signature(&self) -> String {
        format!("{} lines={} {} {} text={:x}", self.kind(), self.lines, self.endings.label(), self.charset.label(), fingerprint(self.text.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str) -> Editor {
        Editor::new(text.as_bytes(), Path::new("a.json"))
    }

    /// The rows as they'd be made from the text afresh.
    fn fresh(b: &Editor) -> Vec<Row> {
        let mut rows = Vec::new();
        rows_of(&b.text, 0, b.text.len(), 0, &mut rows, b.row_bytes, b.wrap);
        rows
    }

    /// Rows are cut where characters end, at any width, wrapping or not: multi-byte text ("–", "ü", emoji) never
    /// splits a character, and every row moves on.
    #[test]
    fn rows_cut_between_characters() {
        let line = "Grüße – a long line – with dashes ü and 🙂 emoji and spaces in it ".repeat(20);
        let text = format!("{line}\n{line}");
        for words in [false, true] {
            for width in 1..40 {
                let mut rows = Vec::new();
                rows_of(&text, 0, text.len(), 0, &mut rows, width, words);
                for r in &rows {
                    assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end), "width {width}");
                }
                let lengths: usize = rows.iter().map(|r| r.end - r.start).sum();
                assert_eq!(lengths + 1, text.len(), "width {width}: every byte but the line break, once");
            }
        }
    }

    #[test]
    fn long_lines_are_cut_into_rows_and_lines_counted() {
        let long = "é".repeat(ROW_BYTES); // two bytes each
        let text = format!("first\n{long}\nlast");
        let b = Editor::new(text.as_bytes(), Path::new("a.txt"));
        assert_eq!(b.lines, 3);
        let lines: Vec<(usize, bool)> = b.rows.iter().map(|r| (r.line, r.first)).collect();
        assert_eq!(lines, [(0, true), (1, true), (1, false), (2, true)]);
        assert!(b.rows.iter().all(|r| b.text.is_char_boundary(r.start) && b.text.is_char_boundary(r.end)));
        assert_eq!(b.row_of(text.len() - 1), 3);
    }

    #[test]
    fn edits_keep_the_rows_as_made_afresh_and_undo_restores() {
        let mut b = editor("one\ntwo\nthree\n");
        b.caret = 5;
        b.anchor = 5;
        b.insert("X", true);
        b.insert("Y", true);
        assert_eq!(b.text, "one\ntXYwo\nthree\n");
        assert_eq!(b.rows, fresh(&b));
        b.insert("\nnew\n", false);
        assert_eq!(b.text, "one\ntXY\nnew\nwo\nthree\n");
        assert_eq!((b.rows.clone(), b.lines), (fresh(&b), 6));
        b.anchor = 0;
        b.caret = 8;
        b.insert("", false);
        assert_eq!(b.text, "new\nwo\nthree\n");
        assert_eq!(b.rows, fresh(&b));
        assert!(b.is_dirty());
        assert!(b.step(true) && b.step(true));
        assert_eq!(b.text, "one\ntXYwo\nthree\n");
        assert!(b.step(true), "typing was one change");
        assert_eq!(b.text, "one\ntwo\nthree\n");
        assert!(!b.is_dirty());
        assert_eq!(b.rows, fresh(&b));
        assert!(b.step(false));
        assert_eq!(b.text, "one\ntXYwo\nthree\n");
    }

    #[test]
    fn keys_move_select_and_indent() {
        let mut b = editor("{\n  \"a\": [1, 2]\n}\n");
        b.options.tab_size = 2;
        b.options.insert_spaces = true;
        b.caret = 1;
        b.anchor = 1;
        b.key(Key::ArrowDown, Modifiers::NONE, 10);
        assert_eq!(b.caret, 3, "same column on the next line");
        b.key(Key::End, Modifiers::NONE, 10);
        b.key(Key::Home, Modifiers::NONE, 10);
        assert_eq!(b.caret, 4, "Home goes to the text first");
        b.key(Key::Home, Modifiers::NONE, 10);
        assert_eq!(b.caret, 2);
        b.key(Key::End, Modifiers::SHIFT, 10);
        assert_eq!(&b.text[b.selection()], "  \"a\": [1, 2]");
        // Enter after an opening bracket goes one in, the closing one on its own line.
        let mut c = editor("x = {}\n");
        c.options.tab_size = 4;
        c.options.insert_spaces = true;
        c.caret = 5;
        c.anchor = 5;
        c.key(Key::Enter, Modifiers::NONE, 10);
        assert_eq!(c.text, "x = {\n    \n}\n");
        assert_eq!(c.caret, 10);
        c.anchor = 0;
        c.caret = c.text.len();
        c.key(Key::Tab, Modifiers::NONE, 10);
        assert_eq!(c.text, "    x = {\n        \n    }\n");
        c.key(Key::Tab, Modifiers::SHIFT, 10);
        assert_eq!(c.text, "x = {\n    \n}\n");
        assert_eq!(c.rows, fresh(&c));
    }

    #[test]
    fn find_replace_and_formatting_change_only_what_differs() {
        let mut b = editor("{\"a\":1,\"b\":[1,2]}");
        b.find_query = "1".into();
        assert!(b.find_next());
        assert_eq!(b.selection(), 5..6);
        b.replace_query = "10".into();
        assert_eq!(b.replace_every(), 2);
        assert_eq!(b.text, "{\"a\":10,\"b\":[10,2]}");
        assert_eq!(b.undo.last().map(|c| c.removed.as_str()), Some(",\"b\":[1"), "the part that changed");
        b.toggle_pretty().unwrap();
        assert!(json::is_pretty(&b.text));
        assert_eq!(b.rows, fresh(&b));
        b.toggle_pretty().unwrap();
        assert_eq!(b.text, "{\"a\":10,\"b\":[10,2]}");
        b.step(true);
        b.step(true);
        b.step(true);
        assert_eq!(b.text, "{\"a\":1,\"b\":[1,2]}");
    }

    #[test]
    fn find_goes_round_and_ignores_case_when_asked() {
        let mut b = Editor::new(b"one Two\nthree two\n", Path::new("a.txt"));
        b.find_query = "two".into();
        b.find_case = true;
        assert!(b.find_next());
        assert_eq!(b.selection(), 14..17, "case kept: the second");
        b.find_case = false;
        assert!(b.find_next(), "round to the start");
        assert_eq!(b.selection(), 4..7);
        b.goto_line = "2".into();
        assert!(b.jump());
        assert_eq!(b.caret, 8);
    }

    #[test]
    fn wrapping_cuts_at_spaces_and_editing_keeps_the_rows() {
        let mut b = Editor::new(b"alpha beta gamma delta epsilon\nzeta\n", Path::new("notes.txt"));
        b.wrap = true;
        b.row_bytes = 12;
        b.rebuild();
        let rows: Vec<&str> = b.rows.iter().map(|r| &b.text[r.start..r.end]).collect();
        assert_eq!(rows, ["alpha beta ", "gamma delta ", "epsilon", "zeta", ""]);
        b.caret = 6;
        b.anchor = 6;
        b.insert("BIG ", true);
        assert_eq!(b.rows, fresh(&b));
    }

    #[test]
    fn words_and_lines_are_taken_whole_and_counted() {
        let mut b = editor("let total_sum = a + b;\nnext line\n");
        assert_eq!(&b.text[b.unit_at(Unit::Word, 6)], "total_sum");
        assert_eq!(&b.text[b.unit_at(Unit::Word, 4)], "total_sum", "at its first letter");
        assert_eq!(&b.text[b.unit_at(Unit::Line, 6)], "let total_sum = a + b;\n");
        b.anchor = 4;
        b.caret = 30;
        assert_eq!(b.selected_counts(), Some((26, 2)));
        assert_eq!(b.selected_note().as_deref(), Some("26 selected (2 lines)"));
        b.anchor = 4;
        b.caret = 13;
        assert_eq!(b.selected_note().as_deref(), Some("9 selected"));
    }

    #[test]
    fn the_selected_text_is_found_elsewhere_on_screen() {
        let mut b = editor("item = 1\nitem = 2\nother\nitem\n");
        b.anchor = 0;
        b.caret = 4;
        let same: Vec<usize> = b.same_on_screen(0, b.rows.len()).iter().map(|r| r.start).collect();
        assert_eq!(same, [9, 24], "not the selection itself");
        b.caret = 5;
        b.anchor = 4;
        assert!(b.same_on_screen(0, b.rows.len()).is_empty(), "spaces alone aren't looked for");
    }

    #[test]
    fn a_selection_is_dragged_to_its_new_place() {
        let mut b = editor("one two three");
        b.move_text(0..4, 8);
        assert_eq!(b.text, "two one three");
        assert_eq!(&b.text[b.selection()], "one ");
        b.move_text(4..8, 13);
        assert_eq!(b.text, "two threeone ");
        b.step(true);
        assert_eq!(b.text, "two one three", "one step each");
    }

    #[test]
    fn suggestions_come_from_words_near_the_caret() {
        let mut b = Editor::new(b"let counter = 1;\nlet total = coun", Path::new("a.js"));
        b.code = true;
        b.caret = b.text.len();
        b.anchor = b.caret;
        b.refresh_suggest(true);
        assert!(b.suggest.contains(&"counter".to_owned()), "{:?}", b.suggest);
        b.suggest_at = b.suggest.iter().position(|w| w == "counter").unwrap();
        b.accept_suggestion();
        assert!(b.text.ends_with("let total = counter"));
    }

    fn plain(bytes: &[u8]) -> Editor {
        Editor::new(bytes, Path::new("a.txt"))
    }

    fn cx_for(_messages: &mut Vec<String>) -> Cx {
        let colors = super::super::host::Colors { canvas: Color32::BLACK, panel: Color32::BLACK, text: Color32::WHITE, text_dim: Color32::GRAY, accent: Color32::BLUE };
        Cx::new(colors)
    }

    #[test]
    fn an_unsaved_copy_comes_back_dirty() {
        let mut t = plain(b"one\n");
        t.caret = 4;
        t.anchor = 4;
        t.insert("two\n", false);
        let bytes = t.unsaved_bytes(Path::new("a.txt")).expect("copy");
        let mut again = plain(b"one\n");
        assert!(again.restore_unsaved(&bytes));
        assert_eq!(again.text, "one\ntwo\n");
        assert!(again.is_dirty());
        assert_eq!(again.original, b"one\n");
    }

    #[test]
    fn changing_line_endings_is_saved() {
        let mut t = plain(b"one\ntwo\n");
        assert!(!t.is_dirty());
        t.endings = Endings::Crlf;
        assert!(t.is_dirty());
        assert_eq!(t.save(Path::new("a.txt")).unwrap(), b"one\r\ntwo\r\n");
    }

    #[test]
    fn choosing_an_encoding_rereads_the_bytes() {
        let mut t = plain(&[b'a', 0x80, b'b']);
        assert_eq!(t.charset, Charset::UNKNOWN);
        t.set_charset(Charset { name: "windows-1252", bom: false });
        assert_eq!(t.text, "a€b");
        assert!(t.is_dirty());
        assert_eq!(t.save(Path::new("a.txt")).unwrap(), [b'a', 0x80, b'b']);
    }

    #[test]
    fn line_endings_and_bom_survive_a_save() {
        let original = "\u{feff}one\r\ntwo\r\n".as_bytes();
        let mut t = plain(original);
        assert_eq!(t.text, "one\ntwo\n");
        assert_eq!(t.lines, 3);
        assert_eq!(t.save(Path::new("a.txt")).unwrap(), original);
    }

    #[test]
    fn non_utf8_keeps_its_bytes_until_it_is_edited() {
        let original = [b'a', 0xff, b'b'];
        let mut t = plain(&original);
        assert_eq!(t.save(Path::new("a.txt")).unwrap(), original);
        t.set_text("ab");
        assert_eq!(t.save(Path::new("a.txt")).unwrap(), b"ab");
    }

    #[test]
    fn json_is_checked_and_toggled_between_pretty_and_compact() {
        let mut messages = Vec::new();
        let mut cx = cx_for(&mut messages);
        cx.editor.tab_size = 4;
        cx.editor.insert_spaces = true;
        let mut t = Editor::new(br#"{"b":1,"a":[1,2]}"#, Path::new("a.json"));
        t.run("text.jsonCheck", &Value::Null, &mut cx).unwrap();
        assert!(matches!(t.check_json(), Some(Ok(json::Summary { objects: 1, arrays: 1, .. }))));
        assert_eq!(cx.commands.last().map(|(id, _)| id.as_str()), Some("window.panel"), "Properties shown");
        t.run("text.jsonPretty", &Value::Null, &mut cx).unwrap();
        assert_eq!(t.text, "{\n    \"b\": 1,\n    \"a\": [\n        1,\n        2\n    ]\n}\n");
        t.run("text.jsonPretty", &Value::Null, &mut cx).unwrap();
        assert_eq!(t.text, r#"{"b":1,"a":[1,2]}"#, "and back, keys in their order");

        let mut bad = Editor::new(b"{\n  \"a\": 1\n  \"b\": 2\n}\n", Path::new("a.json"));
        bad.run("text.jsonCheck", &Value::Null, &mut cx).unwrap();
        let problem = bad.json_problem().cloned().unwrap();
        assert_eq!((problem.line, problem.column), (3, 3));
        assert_eq!(bad.selection().start, 13, "the caret goes to the problem");
        assert!(bad.run("text.jsonPretty", &Value::Null, &mut cx).is_err());

        let mut commented = Editor::new(b"{\n  // port\n  \"port\": 80,\n}\n", Path::new("tsconfig.json"));
        assert_eq!(commented.kind(), "JSON with comments");
        assert!(matches!(commented.check_json(), Some(Ok(_))));
        assert!(commented.run("text.jsonPretty", &Value::Null, &mut cx).is_err(), "one line would lose the comment");
    }

    #[test]
    fn format_on_save_pretty_prints_json_and_keeps_key_order() {
        let mut t = Editor::new(br#"{"b":1,"a":2}"#, Path::new("a.json"));
        t.options.format_on_save = true;
        let saved = String::from_utf8(t.save(Path::new("a.json")).unwrap()).unwrap();
        assert!(saved.find("\"b\"") < saved.find("\"a\""));
        assert!(saved.contains('\n'));
    }

    #[test]
    fn words_are_skipped_as_editors_do() {
        let b = editor("let foo_bar = baz(1);\n");
        assert_eq!(b.word(0, false), 4, "a word and the space after it");
        assert_eq!(b.word(4, false), 12);
        assert_eq!(b.word(12, true), 4, "back over the space to the word's start");
        assert_eq!(b.word(4, true), 0);
    }
}
