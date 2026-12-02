//! What the editor asks of the app around it: the colours it paints with, the
//! editor settings, a place for status messages, and the commands it hands back.

use egui::{Color32, Ui};
use serde_json::Value;

pub type Result<T> = std::result::Result<T, String>;

/// The colours the editor paints with.
#[derive(Clone, Copy, Debug)]
pub struct Colors {
    pub canvas: Color32,
    pub panel: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub accent: Color32,
}

impl Colors {
    /// From egui's visuals, as the app's theme sets them.
    pub fn of(ui: &Ui) -> Self {
        let v = ui.visuals();
        Colors { canvas: v.extreme_bg_color, panel: v.panel_fill, text: v.text_color(), text_dim: v.weak_text_color(), accent: v.selection.bg_fill }
    }
}

/// How long lines are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextWrap {
    /// Prose wraps; source code stays on one line.
    #[default]
    Auto,
    Always,
    Never,
}

/// The editor's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorOptions {
    /// Spaces per indent level, also how wide a tab is.
    pub tab_size: u8,
    /// Tab inserts spaces; off, a tab character.
    pub insert_spaces: bool,
    pub line_numbers: bool,
    pub wrap: TextWrap,
    pub font_size: f32,
    /// Drop spaces and tabs at the ends of lines when saving.
    pub trim_trailing: bool,
    /// Trim lines, expand leading tabs and pretty-print JSON when saving.
    pub format_on_save: bool,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self { tab_size: 4, insert_spaces: true, line_numbers: true, wrap: TextWrap::Auto, font_size: 13.0, trim_trailing: false, format_on_save: false }
    }
}

/// What the app lends the editor while it draws or runs a command.
pub struct Cx {
    pub colors: Colors,
    pub editor: EditorOptions,
    /// Commands for the app to run after this one.
    pub commands: Vec<(String, Value)>,
    /// Messages for the app's status line.
    pub messages: Vec<String>,
}

impl Cx {
    pub fn new(colors: Colors) -> Self {
        Self { colors, editor: EditorOptions::default(), commands: Vec::new(), messages: Vec::new() }
    }

    /// A message for the status line.
    pub fn status(&mut self, msg: impl Into<String>) {
        self.messages.push(msg.into());
    }
}

/// A 64-bit FNV-1a hash of `bytes`: what a saved file looked like.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// The editor's side of the app: how it is drawn, its commands, and saving.
pub trait Content {
    fn kind(&self) -> String;
    fn view(&mut self, ui: &mut Ui, cx: &mut Cx);
    fn toolbar(&mut self, _ui: &mut Ui, _cx: &mut Cx) {}
    fn info(&mut self, _ui: &mut Ui, _cx: &mut Cx) {}
    fn status(&self) -> Option<String> {
        None
    }
    fn status_ui(&mut self, _ui: &mut Ui, _cx: &mut Cx) {}
    fn zoom(&self) -> Option<f32> {
        None
    }
    fn run(&mut self, id: &str, params: &Value, cx: &mut Cx) -> Result<Value>;
    fn enabled(&self, _id: &str) -> bool {
        true
    }
    fn checked(&self, _id: &str) -> Option<bool> {
        None
    }
    fn memory(&self) -> usize;
    fn is_dirty(&self) -> bool {
        false
    }
    fn unsaved_bytes(&self, _path: &std::path::Path) -> Option<Vec<u8>> {
        None
    }
    fn restore_unsaved(&mut self, _bytes: &[u8]) -> bool {
        false
    }
    fn save(&mut self, _path: &std::path::Path) -> Result<Vec<u8>> {
        Err("cannot save".into())
    }
    fn saved(&mut self) {}
    fn saved_signature(&self) -> String {
        String::new()
    }
}
