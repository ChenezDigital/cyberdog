//! The text editor of the file preview. It edits a file of any size quickly (only the rows on screen are laid out),
//! with undo and redo, find and replace, Go to Line, word suggestions, indenting and comments, Format Document,
//! JSON's check, wrapping and line numbers, the encoding with or without a byte-order mark, the line endings, and a
//! right-click menu. Its language table (`syntax.rs`) is from DevScribe, Copyright (c) 2026 Mark Damics, MIT; see
//! THIRD_PARTY_LICENSES.md.
//!
//! [`host`] holds the few things the editor asks of the app around it.

mod autoscroll;
pub mod charset;
mod code;
mod complete;
mod edit;
mod format;
pub mod host;
pub mod json;
mod syntax;

use std::path::Path;

use egui::{Color32, FontId, Sense, Ui, vec2};

pub use code::Editor;

/// `zoom` after this frame's pinch or Ctrl+wheel, when the pointer is over `area`; else as it was.
fn wheel_zoom(ui: &Ui, area: egui::Rect, zoom: f32) -> f32 {
    let delta = ui.input(|i| i.zoom_delta());
    if (delta - 1.0).abs() < 1e-4 || !ui.rect_contains_pointer(area) {
        return zoom;
    }
    (zoom * delta).clamp(0.5, 4.0)
}

/// The editor's words through Cyberdog's catalogs.
macro_rules! tl {
    ($text:expr) => {
        crate::i18n::tr_static($text)
    };
}
pub(crate) use tl;

/// Up to this size a file is colored whole; bigger, a screen at a time with the text around it.
const HIGHLIGHT_MAX: usize = 1 << 20;
/// JSON up to this size is checked again as it's typed; bigger only when asked (Check JSON).
const JSON_LIVE: usize = 2 << 20;
const SIZE_DEFAULT: f32 = 13.0;
const SIZE_RANGE: (f32, f32) = (8.0, 40.0);
/// How far a wheel notch moves the text, relative to egui's own step.
const WHEEL_SCROLL: f32 = 3.0;

/// `1.0` is the configured text size, which the corner of the status bar shows as 100%.
fn text_zoom(size: f32, base: f32) -> f32 {
    let base = if base.is_finite() && base > 0.0 { base } else { SIZE_DEFAULT };
    size / base
}

struct FileKind {
    language: Option<syntax::Language>,
    label: &'static str,
    comment: Option<&'static str>,
    code: bool,
    json: Option<json::Kind>,
}

fn file_kind(path: &Path, text: &str) -> FileKind {
    let ext = path.extension().map(|ext| ext.to_string_lossy().to_lowercase()).unwrap_or_default();
    let language = syntax::Language::from_path(path, text);
    let prose = matches!(ext.as_str(), "txt" | "text" | "log" | "csv" | "tsv" | "md" | "markdown" | "eml" | "mbox");
    let comment = language.and_then(syntax::Language::line_comment).or(match ext.as_str() {
        "sh" | "bash" | "rb" => Some("#"),
        "lua" | "sql" => Some("--"),
        "go" => Some("//"),
        _ => None,
    });
    let label = match ext.as_str() {
        "c" | "h" => "C source",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "go" => "Go source",
        "sh" | "bash" => "Shell script",
        "rb" => "Ruby source",
        "lua" | "sql" => "Source code",
        _ => language.map(syntax::Language::label).unwrap_or(if prose { "Plain text" } else { "Text" }),
    };
    let json = json::kind_of(path);
    let label = match json {
        Some(json::Kind::Comments) => "JSON with comments",
        Some(json::Kind::Lines) => "JSON Lines",
        _ => label,
    };
    FileKind { language, label, comment: if json.is_some() { None } else { comment }, code: !prose, json }
}

fn token_color(kind: syntax::HighlightKind, dark: bool) -> Color32 {
    let (r, g, b) = if dark {
        match kind {
            syntax::HighlightKind::Keyword => (198, 120, 221),
            syntax::HighlightKind::Type => (86, 182, 194),
            syntax::HighlightKind::Function => (97, 175, 239),
            syntax::HighlightKind::Macro | syntax::HighlightKind::Attribute => (224, 108, 117),
            syntax::HighlightKind::String => (152, 195, 121),
            syntax::HighlightKind::Number | syntax::HighlightKind::Constant => (209, 154, 102),
            syntax::HighlightKind::Comment => (106, 115, 125),
            syntax::HighlightKind::Punctuation => (171, 178, 191),
            syntax::HighlightKind::Default => (212, 212, 212),
        }
    } else {
        match kind {
            syntax::HighlightKind::Keyword => (166, 38, 164),
            syntax::HighlightKind::Type => (12, 110, 126),
            syntax::HighlightKind::Function => (32, 96, 200),
            syntax::HighlightKind::Macro | syntax::HighlightKind::Attribute => (180, 40, 50),
            syntax::HighlightKind::String => (70, 130, 40),
            syntax::HighlightKind::Number | syntax::HighlightKind::Constant => (160, 90, 10),
            syntax::HighlightKind::Comment => (110, 118, 128),
            syntax::HighlightKind::Punctuation => (70, 74, 82),
            syntax::HighlightKind::Default => (32, 32, 36),
        }
    };
    Color32::from_rgb(r, g, b)
}

/// What text is written on: almost white in a light window, and the window's own colour in a dark one.
fn paper(dark: bool, canvas: Color32) -> Color32 {
    if dark { canvas } else { Color32::from_gray(250) }
}

/// A faint bar so the caret's row can be followed without covering the glyphs.
fn current_line_tint(dark: bool) -> Color32 {
    if dark { Color32::from_rgba_unmultiplied(255, 255, 255, 16) } else { Color32::from_rgba_unmultiplied(0, 0, 0, 12) }
}


/// A label that highlights under the pointer and opens its choices on click: how Properties and
/// the status bar offer a setting (an encoding, line endings). Other formats use it to match.
pub fn hover_choice<T>(ui: &mut Ui, label: String, menu: impl FnOnce(&mut Ui) -> Option<T>) -> Option<T> {
    let font = ui.style().override_font_id.clone().unwrap_or_else(|| FontId::proportional(13.0));
    let color = ui.visuals().override_text_color.unwrap_or(ui.visuals().text_color());
    let galley = ui.painter().layout_no_wrap(label, font, color);
    // The same room on every side of the label, so the highlight sits evenly around it.
    let pad = vec2(5.0, 5.0);
    let (rect, resp) = ui.allocate_exact_size(galley.size() + pad * 2.0, Sense::CLICK);
    let open_id = resp.id.with("hover-open");
    let was_open = ui.data(|d| d.get_temp::<bool>(open_id).unwrap_or(false));
    if resp.hovered() || was_open {
        ui.painter().rect_filled(rect, 3.0, ui.visuals().widgets.hovered.bg_fill);
    }
    ui.painter().galley(rect.min + pad, galley, color);
    let mut picked = None;
    let shown = egui::Popup::from_response(&resp)
        .kind(egui::PopupKind::Menu)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .open_memory(resp.clicked().then_some(egui::SetOpenCommand::Toggle))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_min_width(220.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                picked = menu(ui);
            });
            if picked.is_some() {
                ui.close();
            }
        });
    ui.data_mut(|d| d.insert_temp(open_id, shown.is_some() && picked.is_none()));
    picked
}

