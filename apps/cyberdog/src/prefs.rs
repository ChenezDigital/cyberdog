//! Preferences: categories on the left with a search above them, the chosen category's settings on the right. The
//! search narrows both to the settings whose name or keywords match.

use crate::dialogs::{FIELD_HEIGHT, row};
use crate::i18n::{self, count, tr};
use gui::behavior::{ColumnKey, ColumnWidth, Selection, SelectionChange, keyed};
use gui::theme::variant::Tone;
use gui::ui::contract::{ColumnSpec, CollectionEvent, Entry as Choice, Props as _, ShowCollection as _};
use gui::theme::TypeRole;
use gui::ui::choice::Checkbox;
use gui::ui::dialog::Dialog;
use gui::ui::display::{Divider, Shade};
use gui::ui::list::{List, ListRow};
use gui::ui::pickers::Select;
use gui::ui::sections::{DialogRole, FooterButton};
use skeleton_ui::prelude::*;
use std::borrow::Cow;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    General,
    Appearance,
    Modules,
}

impl Category {
    const ALL: [Category; 3] = [Category::General, Category::Appearance, Category::Modules];

    fn label(self) -> &'static str {
        match self {
            Category::General => "General",
            Category::Appearance => "Appearance",
            Category::Modules => "Modules",
        }
    }

    /// The line under the page's title.
    fn summary(self) -> &'static str {
        match self {
            Category::General => "The interface language and how the file panes behave.",
            Category::Appearance => "How Cyberdog looks.",
            Category::Modules => "The programs Cyberdog works with.",
        }
    }
}

const LABEL: ColumnKey = ColumnKey::new("label");

/// Every setting, for the search: its category, its name and other words it answers to.
const SETTINGS: &[(Category, &str, &str)] = &[
    (Category::General, "Language", "language locale translation english deutsch français español italiano nederlands polski čeština slovenčina português"),
    (Category::General, "Date and time", "date time datetime format clock region locale 12-hour 24-hour iso day month year"),
    (Category::General, "Updates", "update updates version release upgrade new newer github check"),
    (Category::General, "Window", "tray taskbar notification area system tray minimize minimise close background icon keep running"),
    (Category::General, "Hidden files", "show hidden dot files dotfiles"),
    (Category::General, "Archives", "archive archives zip tar gz 7z rar compressed open folder extract"),
    (Category::Appearance, "Theme", "appearance light dark mode colour color system"),
    (Category::Appearance, "Graphics", "graphics renderer driver gpu video card vulkan directx dx12 d3d12 opengl gl metal wgpu resize ghost flicker"),
    (Category::Modules, "Status", "rclone version running start installed install winget download update uninstall remove"),
    (Category::Modules, "Program", "rclone exe executable binary path location"),
    (Category::Modules, "Configuration file", "rclone.conf config remotes connections path"),
];

/// Who put the rclone in use there, which says whether Cyberdog can update and remove it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// winget's `Rclone.Rclone` package.
    Winget,
    /// Downloaded by Cyberdog into its data folder.
    Downloaded,
    /// Anywhere else: beside cyberdog.exe, the program path set here, PATH or another package manager.
    Other,
}

/// What the Modules page shows about rclone, read fresh each frame.
pub struct RcloneInfo {
    pub running: bool,
    pub version: Option<String>,
    /// The executable in use, and where it came from.
    pub binary: Option<(PathBuf, Source)>,
    /// The config file rclone uses, once it said.
    pub config: Option<String>,
    pub connections: usize,
    /// No rclone program was found.
    pub missing: bool,
    /// Why rclone is not running, when it failed to start.
    pub error: Option<String>,
    /// The step of an install, update or start under way: its buttons wait.
    pub busy: Option<String>,
    pub winget: bool,
}

/// The settings the dialog edits; nothing changes in the app until Apply.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub show_hidden: bool,
    pub appearance: Appearance,
    /// The rclone program; `None` finds it.
    pub program: Option<PathBuf>,
    /// The rclone config file; `None` is rclone's default.
    pub config: Option<PathBuf>,
    /// The interface language's code; `None` follows the system.
    pub language: Option<String>,
    /// Look for a newer release when Cyberdog starts.
    pub check_updates: bool,
    /// Archives open as folders in the panes; else in the system's app for them.
    pub open_archives: bool,
    /// How dates and times show, as a `strftime` pattern; empty follows the system's region settings.
    pub date_format: String,
    /// The graphics interface the window draws with, from the next start.
    pub graphics: gui::ui::shell::app::Graphics,
    /// Closing the window hides it in the tray instead of quitting.
    pub close_to_tray: bool,
}

/// What the dialog asks the app to do.
pub enum PrefsAction {
    Close,
    /// Look for a newer release now and say what was found.
    CheckUpdates,
    /// Put these settings in force; rclone restarts if its program or config file changed.
    Apply(Settings),
    InstallWinget,
    Download,
    /// Update the rclone in use the way it was installed.
    Update,
    /// Remove the rclone in use (winget's package or the downloaded copy).
    Uninstall,
    /// Start rclone again after it failed to start.
    Start,
    /// Show this file or folder in the file manager.
    Reveal(PathBuf),
}

/// The dialog's own state while it is open.
pub struct Prefs {
    category: Category,
    search: String,
    /// The settings in force.
    saved: Settings,
    show_hidden: bool,
    appearance: Appearance,
    language: Option<String>,
    check_updates: bool,
    open_archives: bool,
    date_format: String,
    graphics: gui::ui::shell::app::Graphics,
    close_to_tray: bool,
    /// The custom pattern is being edited: its field shows even while it matches an offered one.
    custom_date: bool,
    program: String,
    config: String,
    confirm_uninstall: bool,
    /// Closing was asked with changes not applied: the footer asks what to do with them.
    confirm_close: bool,
}

impl Prefs {
    /// Opens on `category` with the settings in force.
    pub fn new(category: Category, saved: Settings) -> Self {
        let text = |p: &Option<PathBuf>| p.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
        Self {
            category,
            search: String::new(),
            show_hidden: saved.show_hidden,
            appearance: saved.appearance,
            language: saved.language.clone(),
            check_updates: saved.check_updates,
            open_archives: saved.open_archives,
            date_format: saved.date_format.clone(),
            graphics: saved.graphics,
            close_to_tray: saved.close_to_tray,
            custom_date: !saved.date_format.is_empty() && !crate::datetime::PRESETS.iter().any(|(p, _)| *p == saved.date_format),
            program: text(&saved.program),
            config: text(&saved.config),
            saved,
            confirm_uninstall: false,
            confirm_close: false,
        }
    }

    /// The settings as edited.
    fn draft(&self) -> Settings {
        let path = |t: &str| (!t.trim().is_empty()).then(|| PathBuf::from(t.trim()));
        Settings {
            show_hidden: self.show_hidden,
            appearance: self.appearance,
            program: path(&self.program),
            config: path(&self.config),
            language: self.language.clone(),
            check_updates: self.check_updates,
            open_archives: self.open_archives,
            // A custom pattern that does not parse is not put in force: the one in force stays.
            date_format: if self.date_format.trim().is_empty() || crate::datetime::valid(&self.date_format) { self.date_format.trim().to_string() } else { self.saved.date_format.clone() },
            graphics: self.graphics,
            close_to_tray: self.close_to_tray,
        }
    }

    fn changed(&self) -> bool {
        self.draft() != self.saved
    }

    /// Whether a setting named `label` with `words` answers the search.
    fn matches(&self, label: &str, words: &str) -> bool {
        let q = self.search.trim().to_lowercase();
        let shown = tr(label).to_lowercase();
        q.is_empty() || q.split_whitespace().all(|w| label.to_lowercase().contains(w) || shown.contains(w) || words.contains(w))
    }

    /// Whether the setting `label` of the shown category is listed under the search.
    fn shows(&self, label: &str) -> bool {
        SETTINGS.iter().any(|(c, l, w)| *c == self.category && *l == label && self.matches(l, w))
    }

    /// The categories with a setting that answers the search.
    fn categories(&self) -> Vec<Category> {
        Category::ALL.into_iter().filter(|c| SETTINGS.iter().any(|(sc, l, w)| sc == c && self.matches(l, w))).collect()
    }

    /// Shows the dialog; returns what was asked, in order.
    pub fn show(&mut self, ui: &mut Ui, rclone: &RcloneInfo) -> Vec<PrefsAction> {
        let mut open = true;
        let mut actions = Vec::new();
        let changed = self.changed();
        // Changes are discarded only when asked, so closing with some asks first.
        self.confirm_close &= changed;
        let buttons = if self.confirm_close {
            vec![
                FooterButton::new(tr("Discard Changes"), DialogRole::Destructive),
                FooterButton::new(tr("Keep Editing"), DialogRole::Cancel).stays_open(true),
                FooterButton::new(tr("Apply and Close"), DialogRole::Accept),
            ]
        } else {
            vec![FooterButton::new(tr("Close"), DialogRole::Cancel), FooterButton::new(tr("Apply"), DialogRole::Accept).enabled(changed).stays_open(true)]
        };
        let confirm = self.confirm_close;
        let mut dialog = Dialog::new(tr("Preferences")).opened(Bind::bound(&mut open)).buttons(buttons);
        if confirm {
            dialog = dialog.footer(|ui, _| {
                Text::new(tr("Your changes are not applied.")).tone(Tone::Warn).show(ui);
            });
        }
        let shown = dialog.show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                ui.vertical(|ui| {
                    ui.set_width(190.0);
                    // A content column: the list's rows take the column's width, so their hover spans it.
                    Stack::new().fill_width().show(ui, |ui, _| {
                        TextField::search(tr("Search settings"), Bind::bound(&mut self.search)).placeholder(tr("Search settings")).show(ui);
                        self.category_list(ui);
                    });
                });
                Divider::vertical().show(ui);
                ui.add_space(8.0);
                // One height for every category, whatever it holds: a long one scrolls inside it instead of
                // growing the window. The toolkit's scrolling body, not a bare egui::ScrollArea (see dialogs.rs).
                let height = (ui.ctx().content_rect().height() * 0.6).clamp(320.0, 520.0);
                ui.vertical(|ui| {
                    ui.set_width(LABEL_AND_FORM);
                    ui.set_min_height(height);
                    Stack::new().room_height(height).fill_width().show(ui, |ui, _| {
                        Stack::new().scroll(gui::ui::contract::Scroll::vertical()).fill_width().show(ui, |ui, _| {
                            page_title(ui, self.category);
                            let action = match self.category {
                                Category::General => self.general(ui),
                                Category::Appearance => self.appearance(ui),
                                Category::Modules => self.modules(ui, rclone),
                            };
                            actions.extend(action);
                        });
                    });
                });
            });
        });
        let apply = |p: &mut Self, actions: &mut Vec<PrefsAction>| {
            p.saved = p.draft();
            actions.push(PrefsAction::Apply(p.saved.clone()));
        };
        match (confirm, shown.output.picked) {
            (false, Some(1)) => apply(self, &mut actions),
            (true, Some(0)) => actions.push(PrefsAction::Close),
            (true, Some(1)) => self.confirm_close = false,
            (true, Some(2)) => {
                apply(self, &mut actions);
                actions.push(PrefsAction::Close);
            }
            // Close, the window's close box or Escape.
            _ if shown.output.picked.is_some() || shown.output.closed.is_some() => {
                if confirm {
                    // Escape while asking: back to editing.
                    self.confirm_close = false;
                } else if changed {
                    self.confirm_close = true;
                } else {
                    actions.push(PrefsAction::Close);
                }
            }
            _ => {}
        }
        actions
    }

    fn category_list(&mut self, ui: &mut Ui) {
        let shown = self.categories();
        if !shown.contains(&self.category)
            && let Some(first) = shown.first()
        {
            self.category = *first;
        }
        if shown.is_empty() {
            Text::new(tr("No setting matches.")).shade(Shade::Muted).show(ui);
            return;
        }
        let at = shown.iter().position(|c| *c == self.category);
        let mut selection = Selection::new(at.into_iter().collect(), at, at);
        let source = keyed(&shown[..], |c: &Category| *c as usize).with_text(|c: &Category| Cow::Owned(tr(c.label())));
        let out = List::<usize>::new(tr("Categories"))
            .id_salt("preference categories")
            .select(gui::ui::contract::SelectMode::Single)
            // A few rows inside a dialog that scrolls: the list takes their height instead of scrolling itself.
            .natural_height(true)
            // One column filling the width: rows as wide as the list, so the hover and the selection span it.
            .header(false)
            .columns(vec![ColumnSpec::new(LABEL, tr("Category"), ColumnWidth::fill(1.0))])
            .selection(Bind::bound(&mut selection))
            .show_items(ui, &source, &mut |key, icx| ListRow::new(tr(Category::ALL[*key].label())).cells(icx.cells()).state(icx.row.clone()));
        for event in out.events {
            if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                && let Some(&i) = keys.last()
            {
                self.category = Category::ALL[i];
                self.confirm_uninstall = false;
            }
        }
    }

    fn general(&mut self, ui: &mut Ui) -> Option<PrefsAction> {
        if self.shows("Language") {
            section(ui, "Interface");
            row(ui, "Language", |ui| {
                let mut choices = vec![Choice::new(String::new(), tr(&format!("Automatic ({})", i18n::system_name())))];
                choices.extend(i18n::languages().into_iter().map(|(code, name)| Choice::new(code, name)));
                let mut picked = self.language.clone().unwrap_or_default();
                Select::new(tr("Language"), Bind::bound(&mut picked), &choices).show(ui);
                self.language = (!picked.is_empty()).then_some(picked);
                help(ui, "Automatic follows the language of the operating system.");
            });
            ui.add_space(8.0);
        }
        if self.shows("Date and time") {
            self.date_row(ui);
            ui.add_space(8.0);
        }
        let mut action = None;
        if self.shows("Updates") {
            section(ui, "Updates");
            row(ui, "Updates", |ui| {
                Checkbox::new(Bind::bound(&mut self.check_updates)).label(tr("Check for updates when Cyberdog starts")).show(ui);
                help(ui, &format!("Version {}. Cyberdog looks for a newer release on GitHub.", crate::update::CURRENT));
                if Button::new(tr("Check Now")).show(ui).clicked() {
                    action = Some(PrefsAction::CheckUpdates);
                }
            });
            ui.add_space(8.0);
        }
        if self.shows("Window") {
            section(ui, "Window");
            row(ui, "Window", |ui| {
                Checkbox::new(Bind::bound(&mut self.close_to_tray)).label(tr("Keep running in the tray when the window is closed")).show(ui);
                help(ui, "Closing the window hides it; the tray icon opens it again.");
            });
        }
        section(ui, "File panes");
        if self.shows("Hidden files") {
            row(ui, "Hidden files", |ui| {
                Checkbox::new(Bind::bound(&mut self.show_hidden)).label(tr("Show hidden files")).show(ui);
                help(ui, "Files whose names start with a dot, and files the system marks hidden.");
            });
        }
        if self.shows("Archives") {
            row(ui, "Archives", |ui| {
                Checkbox::new(Bind::bound(&mut self.open_archives)).label(tr("Open archives like folders")).show(ui);
                help(ui, "ZIP, TAR, 7z and RAR files open in the pane, to browse and change like a folder. Off, they open in the system's app for them.");
            });
        }
        action
    }

    /// How dates and times show: the system's region settings, one of the offered formats, or a pattern of one's own.
    /// Each choice shows the time now in its format.
    fn date_row(&mut self, ui: &mut Ui) {
        const CUSTOM: &str = "custom";
        row(ui, "Date and time", |ui| {
            let mut choices = vec![Choice::new(String::new(), tr(&format!("Automatic ({})", crate::datetime::system_sample())))];
            for (pattern, name) in crate::datetime::PRESETS {
                let sample = crate::datetime::sample(pattern).unwrap_or_default();
                choices.push(Choice::new((*pattern).to_string(), format!("{sample} ({})", tr(name))));
            }
            choices.push(Choice::new(CUSTOM.to_string(), tr("Custom…")));
            let mut picked = if self.custom_date { CUSTOM.to_string() } else { self.date_format.clone() };
            let before = picked.clone();
            Select::new(tr("Date and time"), Bind::bound(&mut picked), &choices).show(ui);
            if picked != before {
                self.custom_date = picked == CUSTOM;
                if !self.custom_date {
                    self.date_format = picked;
                } else if self.date_format.is_empty() {
                    self.date_format = crate::datetime::ISO.to_string();
                }
            }
            if self.custom_date {
                TextField::new(tr("Pattern"), Bind::bound(&mut self.date_format)).mono().placeholder("%Y-%m-%d %H:%M").show(ui);
                match crate::datetime::sample(&self.date_format) {
                    // The sample is quoted so it is never taken for text to translate.
                    Some(sample) => help(ui, &format!("Shows as “{sample}”. %d day, %m month, %Y year, %H:%M time, %I and %p for 12-hour.")),
                    None => {
                        Text::new(tr("This pattern cannot be read.")).tone(Tone::Bad).show(ui);
                    }
                }
            } else {
                help(ui, "Automatic follows the region settings of the operating system.");
            }
        });
    }

    fn appearance(&mut self, ui: &mut Ui) -> Option<PrefsAction> {
        section(ui, "Theme");
        if self.shows("Theme") {
            row(ui, "Theme", |ui| {
                let choices: Vec<Choice<String>> = Appearance::ALL.iter().map(|a| Choice::new(a.name().to_string(), tr(a.label()))).collect();
                let mut picked = self.appearance.name().to_string();
                Select::new(tr("Theme"), Bind::bound(&mut picked), &choices).show(ui);
                self.appearance = Appearance::from_name(&picked);
                help(ui, "Match System follows the light or dark setting of the operating system.");
            });
        }
        section(ui, "Graphics");
        if self.shows("Graphics") {
            row(ui, "Graphics", |ui| {
                // The interfaces' own names are not translated.
                let choices: Vec<Choice<String>> = gui::ui::shell::app::Graphics::offered()
                    .iter()
                    .map(|g| Choice::new(g.key().to_string(), if *g == gui::ui::shell::app::Graphics::Auto { tr("Automatic") } else { g.name().to_string() }))
                    .collect();
                let mut picked = self.graphics.key().to_string();
                Select::new(tr("Graphics"), Bind::bound(&mut picked), &choices).show(ui);
                self.graphics = gui::ui::shell::app::Graphics::from_key(&picked);
                help(ui, "Takes effect when Cyberdog starts again.");
            });
        }
        None
    }

    fn modules(&mut self, ui: &mut Ui, r: &RcloneInfo) -> Option<PrefsAction> {
        let mut action = None;
        section(ui, "rclone");
        help(ui, "Connects to cloud storage and remote servers. Without it Cyberdog shows local files only.");
        ui.add_space(10.0);
        if self.shows("Status") {
            row(ui, "Status", |ui| action = self.status(ui, r));
        }
        if self.shows("Program") {
            let in_use = r.binary.as_ref().map(|(p, _)| p.clone());
            if let Some(p) = path_row(ui, "Program", &mut self.program, in_use.as_ref(), "Empty: found automatically.") {
                action = Some(PrefsAction::Reveal(p));
            }
        }
        if self.shows("Configuration file") {
            let in_use = r.config.as_ref().map(PathBuf::from);
            if let Some(p) = path_row(ui, "Configuration file", &mut self.config, in_use.as_ref(), "Empty: rclone's own default.") {
                action = Some(PrefsAction::Reveal(p));
            }
        }
        action
    }

    /// rclone's state, with what can be done about it: install it when missing, start it when it failed to start, and
    /// update or remove a copy Cyberdog manages.
    fn status(&mut self, ui: &mut Ui, r: &RcloneInfo) -> Option<PrefsAction> {
        let mut action = None;
        let source = r.binary.as_ref().map(|(_, s)| *s);
        let text = match (&r.busy, &r.version) {
            (Some(step), _) => Text::new(tr(step)),
            (None, Some(v)) => Text::new(tr(&format!("Running · {v} · {}", count(r.connections as u64, "{n} connection", "{n} connections")))).tone(Tone::Good),
            (None, None) if r.missing => Text::new(tr("Not installed")).tone(Tone::Warn),
            (None, None) => Text::new(tr("Not running")).tone(Tone::Bad),
        };
        line(ui, |ui| text.show(ui));
        if r.busy.is_some() {
            return None;
        }
        if let Some(e) = r.error.as_ref().filter(|_| !r.missing) {
            help(ui, e);
        }
        if self.confirm_uninstall {
            Text::new(tr("Uninstall rclone? Connections stay in the configuration file.")).tone(Tone::Warn).show(ui);
            Row::new().show(ui, |ui, _| {
                if Button::new(tr("Uninstall")).show(ui).clicked() {
                    self.confirm_uninstall = false;
                    action = Some(PrefsAction::Uninstall);
                }
                if Button::new(tr("Cancel")).show(ui).clicked() {
                    self.confirm_uninstall = false;
                }
            });
            return action;
        }
        Row::new().show(ui, |ui, _| {
            if r.missing {
                if r.winget && Button::new(tr("Install with winget")).show(ui).clicked() {
                    action = Some(PrefsAction::InstallWinget);
                }
                if Button::new(tr("Download from rclone.org")).show(ui).clicked() {
                    action = Some(PrefsAction::Download);
                }
            } else if !r.running {
                if Button::new(tr("Start")).show(ui).clicked() {
                    action = Some(PrefsAction::Start);
                }
            } else if matches!(source, Some(Source::Winget | Source::Downloaded)) {
                if Button::new(tr("Update")).show(ui).clicked() {
                    action = Some(PrefsAction::Update);
                }
                if Button::new(tr("Uninstall…")).show(ui).clicked() {
                    self.confirm_uninstall = true;
                }
            }
        });
        action
    }
}

/// The label column and the form column of a settings row.
pub(crate) const LABEL_AND_FORM: f32 = 150.0 + 12.0 + 400.0;

/// A path setting: the field (empty for automatic) and Open, and the path in use under them. Returns the path to show
/// when Open was clicked.
fn path_row(ui: &mut Ui, label: &str, text: &mut String, in_use: Option<&PathBuf>, empty: &str) -> Option<PathBuf> {
    let mut out = None;
    row(ui, label, |ui| {
        Row::new().show(ui, |ui, _| {
            TextField::new(tr(label), Bind::bound(text)).mono().placeholder(tr("Automatic")).show(ui);
            let shown = (!text.trim().is_empty()).then(|| PathBuf::from(text.trim())).or_else(|| in_use.cloned());
            if let Some(p) = shown
                && Button::new(tr("Open")).show(ui).clicked()
            {
                out = Some(p);
            }
        });
        Text::new(tr(empty)).shade(Shade::Muted).show(ui);
        if let Some(p) = in_use {
            // The path is quoted so it is never taken for text to translate.
            Text::new(tr(&format!("In use: “{}”", p.display()))).shade(Shade::Muted).show(ui);
        }
    });
    out
}

/// The category's name and what it covers, over a rule.
fn page_title(ui: &mut Ui, category: Category) {
    Text::new(tr(category.label())).role(TypeRole::Title).show(ui);
    ui.add_space(2.0);
    help(ui, category.summary());
    ui.add_space(8.0);
    Divider::horizontal().show(ui);
    ui.add_space(12.0);
}

/// The first line of a row's form column when it is text: as high as a field, the text centred on it, so it lines
/// up with the row's label the way a field does.
pub(crate) fn line<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(egui::vec2(width, FIELD_HEIGHT), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.set_min_size(egui::vec2(width, FIELD_HEIGHT));
        add(ui);
    });
}

/// A caption over a group of rows.
pub(crate) fn section(ui: &mut Ui, text: &str) {
    Text::new(tr(text)).role(TypeRole::SectionCaption).shade(Shade::Muted).show(ui);
    ui.add_space(8.0);
}

pub(crate) fn help(ui: &mut Ui, text: &str) {
    Text::new(tr(text)).shade(Shade::Muted).show(ui);
}

/// Opens `url` in the default web browser.
pub fn open_url(url: &str) -> std::io::Result<()> {
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    cmd.spawn().map(|_| ())
}

/// Shows `path` in the system's file manager: a file selected in its folder, a folder opened.
pub fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    let folder = path.is_dir();
    let mut cmd = if cfg!(windows) {
        let mut c = std::process::Command::new("explorer");
        if folder { c.arg(path) } else { c.arg(format!("/select,{}", path.display())) };
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        if folder { c.arg(path) } else { c.arg("-R").arg(path) };
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(if folder { path } else { path.parent().unwrap_or(path) });
        c
    };
    cmd.spawn().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_narrows_categories_and_settings() {
        let saved = Settings { show_hidden: false, appearance: Appearance::default(), program: None, config: None, language: None, date_format: String::new(), check_updates: true, open_archives: true, graphics: gui::ui::shell::app::Graphics::Auto, close_to_tray: false };
        let mut p = Prefs::new(Category::Modules, saved);
        assert_eq!(p.categories(), Category::ALL.to_vec());
        p.search = "dark".into();
        assert_eq!(p.categories(), vec![Category::Appearance]);
        p.search = "uninstall".into();
        assert_eq!(p.categories(), vec![Category::Modules]);
        assert!(p.shows("Status") && !p.shows("Program"));
        p.search = "hidden".into();
        assert_eq!(p.categories(), vec![Category::General]);
        p.search = "rclone.conf".into();
        assert!(p.shows("Configuration file"));
        p.search = "nothing like this".into();
        assert!(p.categories().is_empty());
    }

    #[test]
    fn edits_count_as_changes_until_they_match_again() {
        let saved = Settings { show_hidden: false, appearance: Appearance::default(), program: None, config: None, language: None, date_format: String::new(), check_updates: true, open_archives: true, graphics: gui::ui::shell::app::Graphics::Auto, close_to_tray: false };
        let mut p = Prefs::new(Category::General, saved);
        assert!(!p.changed());
        p.program = "  ".into();
        assert!(!p.changed(), "a blank path is the automatic one");
        p.program = "/opt/rclone".into();
        assert!(p.changed());
        p.program.clear();
        p.show_hidden = true;
        assert!(p.changed());
        p.show_hidden = false;
        assert!(!p.changed());
    }
}
