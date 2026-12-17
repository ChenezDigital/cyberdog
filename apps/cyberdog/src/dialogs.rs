//! The app's modal dialogs: name prompts, delete confirmation, the connection editor and getting rclone.

use crate::i18n::{count, tr};
use gui::behavior::{SelectionChange, keyed};
use gui::theme::variant::Tone;
use gui::ui::choice::Checkbox;
use gui::ui::contract::{CollectionEvent, Entry as Choice, Props as _, Show, ShowCollection as _};
use gui::ui::display::{Divider, Shade};
use gui::ui::dialog::Dialog;
use gui::ui::pickers::Select;
use gui::ui::sections::{DialogRole, FooterButton};
use gui::ui::tabs::{Tab, TabKind, TabStrip};
use cyberdog_rclone::{Location, OptionExample, Provider, ProviderOption, Secret};
use serde_json::{Map, Value};
use skeleton_ui::prelude::*;
use std::borrow::Cow;
use std::collections::BTreeMap;

/// What a dialog asks the app to do once accepted.
pub enum Action {
    Mkdir(Location),
    /// An empty file.
    NewFile(Location),
    Rename { from: Location, to: Location, is_dir: bool },
    Delete(Vec<(Location, bool)>),
    /// A new remote; `secrets` stay out of rclone.conf, in the system keyring if `save`.
    /// `two_factor`: Filen's two-factor code, for the sign-in that fetches its API key when none was given.
    /// `start`: the folder (an S3 or B2 bucket) opening the connection goes to.
    CreateRemote { name: String, kind: String, parameters: Map<String, Value>, secrets: Vec<Secret>, save: bool, two_factor: Option<String>, start: Option<String> },
    /// New settings for the connection `name`: `parameters` go to rclone.conf (an empty one clears it), `secrets` are
    /// the ones typed anew (the others are kept).
    /// `start`: for an S3 or B2 connection, the bucket it opens in (empty: none).
    UpdateRemote { name: String, parameters: Map<String, Value>, secrets: Vec<Secret>, save: bool, start: Option<String> },
    /// Passwords typed for a remote whose passwords are not in rclone.conf.
    Unlock { remote: String, secrets: Vec<Secret>, save: bool },
    DeleteRemote(String),
    /// Get rclone: winget where it can, else the release from rclone.org.
    InstallRclone,
    /// Write the preview's text back to its local file, encoded as the editor says.
    Save { at: Location, bytes: Vec<u8> },
    /// Open the file in the system's app for it; the dialog that asked stays open.
    OpenFile(Location),
    /// Compare `from` with `to` for a sync (again, after Swap Direction); the dialog stays open.
    PlanSync { from: Location, to: Location },
    /// Make `to` the same as `from`.
    Sync { from: Location, to: Location },
    /// Make the archive `at` holding `items` (none for an empty one).
    MakeArchive { at: Location, items: Vec<(Location, bool)> },
}

/// What the Properties dialog shows: a heading and groups of label–value lines.
struct PropertiesView {
    title: String,
    kind: String,
    /// Where it is and its size; its dates; its permissions.
    groups: [Vec<(&'static str, String)>; 3],
}

fn properties_view(p: &Properties) -> PropertiesView {
    use crate::model::human_size;
    let dirs = p.items.iter().filter(|(_, e)| e.is_dir).count();
    let file_bytes: u64 = p.items.iter().filter_map(|(_, e)| e.size).sum();
    let size = match &p.folders {
        _ if dirs == 0 => format!("{} ({} bytes)", human_size(file_bytes), crate::model::grouped(file_bytes)),
        None => "Counting…".to_string(),
        Some(Ok((files, bytes))) => format!(
            "{} ({} bytes) in {}",
            human_size(bytes + file_bytes),
            crate::model::grouped(bytes + file_bytes),
            count(*files + (p.items.len() - dirs) as u64, "{n} file", "{n} files")
        ),
        Some(Err(e)) => format!("Cannot count: {e}"),
    };
    let mut groups: [Vec<(&'static str, String)>; 3] = Default::default();
    match p.items.as_slice() {
        [(at, e)] => {
            groups[0].push(("Location", at.parent().map(|l| l.shown()).unwrap_or_else(|| at.shown())));
            groups[0].push(("Size", if e.is_dir || e.size.is_some() { size } else { "Unknown".into() }));
            if at.is_local() {
                local_rows(&crate::worker::local_path(at), &mut groups);
            }
            if let Some(t) = e.modified {
                // Created, Modified, Accessed: after the creation time when the disk tells one.
                let at = usize::from(groups[1].first().is_some_and(|(label, _)| *label == "Created"));
                groups[1].insert(at, ("Modified", crate::datetime::long(&t)));
            }
            PropertiesView {
                title: if at.path.is_empty() { at.shown() } else { e.name.clone() },
                kind: e.kind_text(),
                groups,
            }
        }
        items => {
            if let Some((at, _)) = items.first() {
                groups[0].push(("Location", at.parent().map(|l| l.shown()).unwrap_or_default()));
            }
            groups[0].push(("Size", size));
            // Both already in every catalog: the count of items, and the pane's own summary line.
            let summary = format!(
                "{}, {} · {}",
                count(dirs as u64, "{n} folder", "{n} folders"),
                count((items.len() - dirs) as u64, "{n} file", "{n} files"),
                human_size(file_bytes)
            );
            PropertiesView {
                title: tr(&count(items.len() as u64, "{n} item", "{n} items")),
                kind: summary,
                groups,
            }
        }
    }
}

/// One line of the Properties dialog: the label right-aligned and muted in a fixed column, the value selectable.
fn property_row(ui: &mut Ui, label: &str, value: &str) {
    const LABEL: f32 = 110.0;
    const VALUE: f32 = 320.0;
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        // Both columns from the top, so a label and its value share their first line.
        ui.allocate_ui_with_layout(egui::vec2(LABEL, 0.0), egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.set_min_width(LABEL);
            Text::new(tr(label)).shade(Shade::Muted).show(ui);
        });
        ui.vertical(|ui| {
            ui.set_width(VALUE);
            gui::ui::text::SelectableText::new(tr(label), value).show(ui);
        });
    });
}

/// What the disk tells of a local file beyond the listing: when it was created and accessed (into the dates), its
/// permissions, owner and link target (into the permissions).
fn local_rows(path: &std::path::Path, groups: &mut [Vec<(&'static str, String)>; 3]) {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return };
    let time = |t: std::io::Result<std::time::SystemTime>| t.ok().map(|t| crate::datetime::long(&chrono::DateTime::<chrono::Local>::from(t)));
    if let Some(t) = time(meta.created()) {
        groups[1].push(("Created", t));
    }
    if let Some(t) = time(meta.accessed()) {
        groups[1].push(("Accessed", t));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let mode = meta.permissions().mode();
        groups[2].push(("Permissions", format!("{} ({:o})", crate::owners::mode_text(mode), mode & 0o7777)));
        groups[2].push(("Owner", format!("{} : {}", crate::owners::user(meta.uid()), crate::owners::group(meta.gid()))));
    }
    #[cfg(not(unix))]
    groups[2].push(("Read-only", if meta.permissions().readonly() { "Yes".into() } else { "No".into() }));
    if meta.file_type().is_symlink() {
        groups[2].push(("Link to", std::fs::read_link(path).map(|p| p.display().to_string()).unwrap_or_default()));
    }
}

/// The dialog open over the window, at most one at a time.
pub enum Modal {
    /// New Folder, or New File with `file`; `taken`: the names already in the folder.
    NewFolder { inside: Location, name: String, taken: Vec<String>, file: bool },
    /// `taken`: the names already in the folder; `icon`: the panes' icon of the item; `about`: its type and size.
    Rename { from: Location, is_dir: bool, name: String, taken: Vec<String>, icon: gui::ui::primitives::IconSpec<'static>, about: String },
    /// `icon`, `title` and `about`: the card of what is deleted, one item's or the count of several.
    Delete { items: Vec<(Location, bool)>, icon: gui::ui::primitives::IconSpec<'static>, title: String, about: String },
    Connect(Box<Connect>),
    Unlock(Box<Unlock>),
    DeleteRemote { name: String },
    /// rclone is missing: offer to get it. `why` says what needed it; `winget`: the install tries winget first.
    InstallRclone { why: String, winget: bool },
    Preferences(Box<crate::prefs::Prefs>),
    Connections(Box<crate::connections::Connections>),
    Preview(Box<Preview>),
    Properties(Box<Properties>),
    Sync(Box<SyncDialog>),
    /// A message for the user to read and close: why an action did nothing, or what went wrong.
    Notice { text: String, error: bool },
    /// New Archive (no `items`) or Add to Archive: the archive's name, its format from the extension.
    NewArchive { inside: Location, name: String, taken: Vec<String>, items: Vec<(Location, bool)> },
}

impl Modal {
    /// The kind of dialog, as the id scope it is drawn in. Dialogs have no id of their own, so without a scope each
    /// would take the id of the one drawn in the same place before it, and with it the place that one was moved to:
    /// Edit Connection opened where Manage Connections had been dragged. In its own scope each opens centred, and
    /// keeps where it is moved while it stays open.
    pub fn kind(&self) -> &'static str {
        match self {
            Modal::NewFolder { .. } => "new-folder",
            Modal::Rename { .. } => "rename",
            Modal::Delete { .. } => "delete",
            Modal::Connect(_) => "connect",
            Modal::Unlock(_) => "unlock",
            Modal::DeleteRemote { .. } => "delete-connection",
            Modal::InstallRclone { .. } => "install-rclone",
            Modal::Preferences(_) => "preferences",
            Modal::Connections(_) => "connections",
            Modal::Preview(_) => "preview",
            Modal::Properties(_) => "properties",
            Modal::Sync(_) => "sync",
            Modal::Notice { .. } => "notice",
            Modal::NewArchive { .. } => "new-archive",
        }
    }
}

/// Synchronize Folders: the dry run of making `to` the same as `from`, to go ahead with or not.
pub struct SyncDialog {
    pub from: Location,
    pub to: Location,
    /// The comparison; `None` while it runs.
    pub plan: Option<Result<cyberdog_rclone::SyncPlan, String>>,
}

/// The most changes the sync dialog lists; the rest are counted.
const SYNC_LIST_MAX: usize = 500;

/// Synchronize Folders' From and To, in two aligned columns, the paths shortened in the middle to fit `width`.
fn sync_places(ui: &mut Ui, from: &Location, to: &Location, width: f32) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let label_w = ["From", "To"].iter().map(|l| ui.fonts_mut(|f| f.layout_no_wrap(tr(l), font.clone(), egui::Color32::WHITE).size().x)).fold(0.0, f32::max);
    let value_w = (width - label_w - 10.0).max(80.0);
    let line = ui.text_style_height(&egui::TextStyle::Body) + 2.0;
    egui::Grid::new("cyberdog.sync.places").num_columns(2).spacing([10.0, 4.0]).show(ui, |ui| {
        for (label, at) in [("From", from), ("To", to)] {
            ui.allocate_ui_with_layout(egui::vec2(label_w, line), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.set_min_width(label_w);
                Text::new(tr(label)).shade(Shade::Muted).show(ui);
            });
            ui.allocate_ui_with_layout(egui::vec2(value_w, line), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_max_width(value_w);
                Text::new(at.shown()).role(gui::theme::TypeRole::Mono).elide(gui::ui::display::Elide::Middle).show(ui);
            });
            ui.end_row();
        }
    });
}

/// The counts of what the sync does, each with its mark; bars while the folders are compared.
fn sync_summary(ui: &mut Ui, plan: Option<&Result<cyberdog_rclone::SyncPlan, String>>) {
    ui.horizontal(|ui| {
        ui.set_min_height(ui.text_style_height(&egui::TextStyle::Body) + 2.0);
        ui.spacing_mut().item_spacing.x = 16.0;
        match plan {
            None => {
                for w in [90.0, 100.0, 90.0] {
                    crate::preview::placeholder_line(ui, w);
                }
            }
            Some(Ok(p)) => {
                for (mark, n, one, other) in [
                    ('+', p.add.len(), "{n} file to copy", "{n} files to copy"),
                    ('*', p.replace.len(), "{n} file to replace", "{n} files to replace"),
                    ('-', p.delete.len(), "{n} file to delete", "{n} files to delete"),
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        change_mark(ui, mark);
                        let text = Text::new(tr(&count(n as u64, one, other)));
                        if n == 0 { text.shade(Shade::Muted).show(ui) } else { text.show(ui) };
                    });
                }
                Text::new(tr(&format!("{} unchanged", p.same))).shade(Shade::Muted).show(ui);
            }
            // The list says what went wrong.
            Some(Err(_)) => {}
        }
    });
}

/// A change's mark, as a commit lists files: `+` added (green), `~` replaced (amber), `−` deleted (red), in a
/// column of its own width.
fn change_mark(ui: &mut Ui, mark: char) {
    let (glyph, tone) = match mark {
        '+' => ("+", Tone::Good),
        '-' => ("−", Tone::Bad),
        _ => ("~", Tone::Warn),
    };
    let line = ui.text_style_height(&egui::TextStyle::Body);
    ui.allocate_ui_with_layout(egui::vec2(14.0, line), egui::Layout::top_down(egui::Align::Center), |ui| {
        ui.set_min_width(14.0);
        Text::new(glyph).role(gui::theme::TypeRole::Mono).tone(tone).show(ui);
    });
}

/// The changes, one per line as a commit lists files and with the panes' columns: the mark, the file's icon and path
/// (its folder muted, its name in the mark's colour), its type and its size; under a header, in a sunken box `height`
/// tall that scrolls. Pulsing rows while the folders are compared; the reason when they cannot be; a word when nothing
/// differs.
fn sync_list(ui: &mut Ui, plan: Option<&Result<cyberdog_rclone::SyncPlan, String>>, width: f32, height: f32, folders: (&Location, &Location), icons: &mut crate::icons::FileIcons) {
    const MARK: f32 = 14.0;
    const TYPE: f32 = 64.0;
    const SIZE: f32 = 76.0;
    const GAP: f32 = 8.0;
    let line = ui.text_style_height(&egui::TextStyle::Body) + 6.0;
    // The rows' width: the box's inside less its scroll bar.
    let inner = width - 16.0 - ui.spacing().scroll.bar_width - 4.0;
    let name_w = (inner - MARK - TYPE - SIZE - 3.0 * GAP).max(80.0);
    let cell = |ui: &mut Ui, w: f32, end: bool, add: &mut dyn FnMut(&mut Ui)| {
        let layout = if end { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
        ui.allocate_ui_with_layout(egui::vec2(w, line), layout, |ui| {
            ui.set_width(w);
            ui.set_height(line);
            add(ui);
        });
    };
    let look = gui::ui::style::StyleCx::of_env(ui.ctx(), &gui::ui::runtime::env::Env::of(ui)).surface(gui::ui::style::SurfaceKind::Sunken);
    let stroke = match look.edge {
        gui::ui::style::SurfaceEdge::Border(stroke) => stroke,
        _ => ui.visuals().widgets.noninteractive.bg_stroke,
    };
    egui::Frame::new().fill(look.fill).stroke(stroke).corner_radius(look.radius).inner_margin(8).show(ui, |ui| {
        ui.set_width(width - 16.0);
        ui.set_height(height);
        // The header, as the panes' columns are headed; it stays while the rows scroll.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            cell(ui, MARK, false, &mut |_| {});
            for (label, w, end) in [("Name", name_w, false), ("Type", TYPE, false), ("Size", SIZE, true)] {
                cell(ui, w, end, &mut |ui| {
                    Text::new(tr(label)).shade(Shade::Muted).show(ui);
                });
            }
        });
        let (rule, _) = ui.allocate_exact_size(egui::vec2(width - 16.0, 1.0), egui::Sense::hover());
        ui.painter().hline(rule.x_range(), rule.center().y, stroke);
        let rows_h = height - line - 8.0;
        Stack::new().room_height(rows_h).show(ui, |ui, _| {
            Stack::new().fill().scroll(gui::ui::contract::Scroll::vertical()).show(ui, |ui, _| {
                ui.set_min_width(inner);
                match plan {
                    None => {
                        for w in [0.55, 0.35, 0.7, 0.45, 0.6, 0.3, 0.5] {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = GAP;
                                cell(ui, MARK, false, &mut |ui| crate::preview::placeholder_line(ui, MARK));
                                cell(ui, name_w, false, &mut |ui| crate::preview::placeholder_line(ui, name_w * w));
                                cell(ui, TYPE, false, &mut |ui| crate::preview::placeholder_line(ui, TYPE * 0.6));
                                cell(ui, SIZE, true, &mut |ui| crate::preview::placeholder_line(ui, SIZE * 0.6));
                            });
                        }
                    }
                    Some(Err(e)) => {
                        Text::new(tr(&format!("Cannot compare the folders: {e}"))).tone(Tone::Bad).show(ui);
                    }
                    Some(Ok(p)) if p.is_empty() => {
                        Text::new(tr("The folders are already the same.")).tone(Tone::Good).show(ui);
                    }
                    Some(Ok(p)) => {
                        let changes = p.changes();
                        let mono = egui::TextStyle::Monospace.resolve(ui.style());
                        for (mark, path) in changes.iter().take(SYNC_LIST_MAX) {
                            let (folder, name) = path.rsplit_once('/').map_or(("", *path), |(d, n)| (d, n));
                            let entry = crate::model::FileEntry { name: name.to_string(), is_dir: false, size: p.sizes.get(*path).copied(), modified: None, ..Default::default() };
                            // The panes' icon of the file: from the source for what is copied, the destination for
                            // what is deleted.
                            let icon = icons.of(&entry, if *mark == '-' { folders.1 } else { folders.0 });
                            let tone = match mark {
                                '+' => Tone::Good,
                                '-' => Tone::Bad,
                                _ => Tone::Warn,
                            };
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = GAP;
                                cell(ui, MARK, false, &mut |ui| change_mark(ui, *mark));
                                cell(ui, name_w, false, &mut |ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    let icon = icon.clone();
                                    gui::ui::display::Picture::painter("", gui::ui::list::ThumbAspect::SQUARE, move |pcx, rect| pcx.with_draw(|draw| draw.icon(rect, &icon))).show(ui);
                                    ui.spacing_mut().item_spacing.x = 0.0;
                                    // The name whole where it fits; the folder before it takes what is left, shortened
                                    // in the middle.
                                    let name_px = ui.fonts_mut(|f| f.layout_no_wrap(name.to_string(), mono.clone(), egui::Color32::WHITE).size().x) + 2.0;
                                    if !folder.is_empty() {
                                        let room = (ui.available_width() - name_px).max(24.0);
                                        ui.scope(|ui| {
                                            ui.set_max_width(room);
                                            Text::new(format!("{folder}/")).role(gui::theme::TypeRole::Mono).shade(Shade::Muted).elide(gui::ui::display::Elide::Middle).show(ui);
                                        });
                                    }
                                    Text::new(name.to_string()).role(gui::theme::TypeRole::Mono).tone(tone).elide(gui::ui::display::Elide::End).show(ui);
                                });
                                cell(ui, TYPE, false, &mut |ui| {
                                    Text::new(tr(&entry.kind_text())).shade(Shade::Muted).elide(gui::ui::display::Elide::End).show(ui);
                                });
                                cell(ui, SIZE, true, &mut |ui| {
                                    let size = entry.size.map_or_else(|| "—".to_string(), crate::model::human_size);
                                    Text::new(size).show(ui);
                                });
                            });
                        }
                        if changes.len() > SYNC_LIST_MAX {
                            Text::new(tr(&format!("…and {} more", changes.len() - SYNC_LIST_MAX))).shade(Shade::Muted).show(ui);
                        }
                    }
                }
                // The scroller leaves out the last line it is given: an empty one, so every row shows.
                ui.add_space(line);
            });
        });
    });
}

/// One line under the list: the comparison running, files that could not be compared, or the warning that files
/// are deleted. Always a line, so the dialog does not grow when the comparison ends.
fn sync_status(ui: &mut Ui, plan: Option<&Result<cyberdog_rclone::SyncPlan, String>>) {
    Row::new().show(ui, |ui, _| {
        ui.set_min_height(ui.text_style_height(&egui::TextStyle::Body) + 6.0);
        match plan {
            None => {
                gui::ui::display::Spinner::new().show(ui);
                Text::new(tr("Comparing the folders…")).shade(Shade::Muted).show(ui);
            }
            Some(Ok(p)) if !p.delete.is_empty() => {
                Text::new(tr("Files only in the destination are deleted. This cannot be undone.")).tone(Tone::Warn).show(ui);
            }
            Some(Ok(p)) if !p.errors.is_empty() => {
                Text::new(tr(&count(p.errors.len() as u64, "{n} file could not be compared.", "{n} files could not be compared."))).tone(Tone::Warn).show(ui);
            }
            _ => {}
        }
    });
}

/// A file's text, shown and, for a local text file read whole, edited and saved.
pub struct Preview {
    pub at: Location,
    pub state: PreviewState,
    /// The editor of the file's text, once read.
    pub editor: Option<Box<crate::editor::Editor>>,
    /// The editor's last message (Not found, 3 replaced…), for the status line.
    pub note: Option<String>,
}

pub enum PreviewState {
    Loading,
    Ready { editable: bool, cut: bool },
    Binary,
    Failed(String),
}

impl Preview {
    pub fn loading(at: Location) -> Self {
        Self { at, state: PreviewState::Loading, editor: None, note: None }
    }

    /// The file's text arrived.
    pub fn loaded(&mut self, result: Result<crate::worker::Text, String>) {
        match result {
            Ok(t) if t.binary => self.state = PreviewState::Binary,
            Ok(t) => {
                self.state = PreviewState::Ready { editable: self.at.is_local() && !t.cut, cut: t.cut };
                // The file's name picks what the editor knows of it (comments, formatting, JSON).
                let mut editor = Box::new(crate::editor::Editor::new(&t.bytes, std::path::Path::new(self.at.name())));
                editor.focus();
                self.editor = Some(editor);
            }
            Err(e) => self.state = PreviewState::Failed(e),
        }
    }
}

/// What the Properties dialog shows: the picked entries, or the folder itself.
pub struct Properties {
    /// Each item: where it is and what the listing says of it.
    pub items: Vec<(Location, crate::model::FileEntry)>,
    /// The files in the folders among `items` and their size, once counted.
    pub folders: Option<Result<(u64, u64), String>>,
    /// The icon the panes show for the item: its file type's.
    pub icon: gui::ui::primitives::IconSpec<'static>,
}

/// Where an update offered in [`UpdatePrompt`] has got to.
pub enum UpdateStage {
    Offer,
    /// Downloading or checking; the text says how far.
    Working(String),
    /// In place of the running copy, at this path; a restart starts it.
    Installed(std::path::PathBuf),
    Failed(String),
}

/// The prompt for a newer release. The app holds it apart from the other dialogs and shows it while none of them is
/// open, so a release found at start-up waits for the dialog in front to close.
pub struct UpdatePrompt {
    pub release: crate::update::Release,
    pub stage: UpdateStage,
    /// How this copy is updated when another tool owns it (a development build, cargo, Homebrew): Cyberdog only
    /// tells, it does not replace the copy.
    pub managed: Option<String>,
    /// The command that updates such a copy, shown for the user to copy into a terminal.
    pub command: Option<String>,
    /// Whether the command was copied.
    pub copied: bool,
}

/// What the update prompt asks the app to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateAnswer {
    Install,
    /// Do not offer this version again.
    Skip,
    /// Close; the next start asks again.
    Later,
    /// Open the release's page.
    Notes,
    Restart,
    /// Copy the update command; the prompt does it and stays open.
    Copy,
}

impl UpdatePrompt {
    pub fn show(&mut self, ui: &mut Ui) -> Option<UpdateAnswer> {
        use crate::update::CURRENT;
        let mut open = true;
        let notes = || FooterButton::new(tr("Release Notes"), DialogRole::Other).stays_open(true);
        let (title, buttons, answers): (&str, Vec<FooterButton>, Vec<UpdateAnswer>) = match &self.stage {
            UpdateStage::Offer if self.command.is_some() => (
                "Update Available",
                vec![
                    notes(),
                    FooterButton::new(tr("Skip This Version"), DialogRole::Alternate),
                    FooterButton::new(tr("Later"), DialogRole::Cancel),
                    FooterButton::new(tr(if self.copied { "Copied" } else { "Copy Command" }), DialogRole::Accept).stays_open(true),
                ],
                vec![UpdateAnswer::Notes, UpdateAnswer::Skip, UpdateAnswer::Later, UpdateAnswer::Copy],
            ),
            UpdateStage::Offer if self.managed.is_some() => (
                "Update Available",
                vec![notes(), FooterButton::new(tr("Skip This Version"), DialogRole::Alternate), FooterButton::new(tr("Later"), DialogRole::Accept)],
                vec![UpdateAnswer::Notes, UpdateAnswer::Skip, UpdateAnswer::Later],
            ),
            UpdateStage::Offer => (
                "Update Available",
                vec![
                    notes(),
                    FooterButton::new(tr("Skip This Version"), DialogRole::Alternate),
                    FooterButton::new(tr("Later"), DialogRole::Cancel),
                    FooterButton::new(tr("Download and Install"), DialogRole::Accept).stays_open(true),
                ],
                vec![UpdateAnswer::Notes, UpdateAnswer::Skip, UpdateAnswer::Later, UpdateAnswer::Install],
            ),
            // The download goes on in the background when the prompt is hidden.
            UpdateStage::Working(_) => ("Update Available", vec![FooterButton::new(tr("Hide"), DialogRole::Cancel)], vec![UpdateAnswer::Later]),
            UpdateStage::Installed(_) => (
                "Update Installed",
                vec![FooterButton::new(tr("Later"), DialogRole::Cancel), FooterButton::new(tr("Restart Now"), DialogRole::Accept)],
                vec![UpdateAnswer::Later, UpdateAnswer::Restart],
            ),
            UpdateStage::Failed(_) => (
                "Update Failed",
                vec![notes(), FooterButton::new(tr("Close"), DialogRole::Accept)],
                vec![UpdateAnswer::Notes, UpdateAnswer::Later],
            ),
        };
        let version = self.release.version.to_string();
        let shown = Dialog::new(tr(title)).opened(Bind::bound(&mut open)).buttons(buttons).show(ui, |ui, _| {
            Stack::new().show(ui, |ui, _| match &self.stage {
                UpdateStage::Offer => {
                    Text::new(tr(&format!("Cyberdog {version} is available. You have {CURRENT}."))).show(ui);
                    if let Some(command) = &self.command {
                        Text::new(tr("This copy is updated by another tool. To update it, run this command in a terminal:")).shade(Shade::Muted).show(ui);
                        Text::new(command.clone()).role(gui::theme::TypeRole::Mono).show(ui);
                    } else if let Some(how) = &self.managed {
                        Text::new(tr(&format!("This copy is updated by another tool. Update it with “{how}”."))).shade(Shade::Muted).show(ui);
                    } else {
                        Text::new(tr("Cyberdog downloads it from GitHub, checks it and restarts when you are ready.")).shade(Shade::Muted).show(ui);
                    }
                }
                UpdateStage::Working(step) => {
                    Text::new(tr(&format!("Cyberdog {version} is available. You have {CURRENT}."))).show(ui);
                    Text::new(tr(step)).shade(Shade::Muted).show(ui);
                }
                UpdateStage::Installed(_) => {
                    Text::new(tr(&format!("Cyberdog {version} is installed. Restart Cyberdog to start using it."))).show(ui);
                }
                UpdateStage::Failed(e) => {
                    Text::new(tr(&format!("The update could not be installed: {e}"))).tone(Tone::Bad).show(ui);
                }
            });
        });
        match shown.output.picked {
            Some(i) if answers.get(i) == Some(&UpdateAnswer::Copy) => {
                if let Some(command) = &self.command {
                    ui.ctx().copy_text(command.clone());
                    self.copied = true;
                }
                None
            }
            Some(i) => answers.get(i).copied(),
            None => shown.output.closed.map(|_| UpdateAnswer::Later),
        }
    }
}

/// Shows `modal`; `Some(None)` closes it, `Some(Some(action))` closes it with an action, `None` keeps it open.
pub fn show(ui: &mut Ui, modal: &mut Modal, providers: &[Provider], icons: &mut crate::icons::FileIcons) -> Option<Option<Action>> {
    // Each modal is a fresh dialog: bound open state, so a closed one of the same title can open again.
    let mut open = true;
    let ok_cancel = |ok: &'static str, role| [FooterButton::new(tr(ok), role), FooterButton::new(tr("Cancel"), DialogRole::Cancel)];
    match modal {
        Modal::NewFolder { inside, name, taken, file } => {
            let check = check_name(name.trim(), taken, None);
            let buttons = [FooterButton::new(tr("Create"), DialogRole::Accept).enabled(!check.blocks()), FooterButton::new(tr("Cancel"), DialogRole::Cancel)];
            let (title, heading) = if *file { ("New File", "New file") } else { ("New Folder", "New folder") };
            let shown = Dialog::new(tr(title)).opened(Bind::bound(&mut open)).close_on_enter(true).buttons(buttons).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    // The icon of what the name makes, as it is typed: a file's by its extension.
                    let entry = crate::model::FileEntry { name: name.trim().to_string(), is_dir: !*file, size: None, modified: None, ..Default::default() };
                    let icon = icons.of(&entry, inside);
                    let title = if name.trim().is_empty() { tr(heading) } else { name.trim().to_string() };
                    let about = if *file { tr(&entry.kind_text()) } else { tr("Folder") };
                    name_card(ui, &icon, &title, &about, inside);
                    name_field(ui, "Name", name, &check);
                });
            });
            let name = name.trim();
            match shown.output.picked {
                Some(0) if !check.blocks() && *file => Some(Some(Action::NewFile(inside.join(name)))),
                Some(0) if !check.blocks() => Some(Some(Action::Mkdir(inside.join(name)))),
                Some(0) => None,
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::NewArchive { inside, name, taken, items } => {
            let mut check = check_name(name.trim(), taken, None);
            let kind = crate::archive::kind_of(name.trim()).filter(|k| *k != crate::archive::Kind::Rar);
            if !check.blocks() && kind.is_none() {
                let exts = crate::archive::WRITABLE.iter().map(|(_, e)| *e).collect::<Vec<_>>().join(" ");
                check = NameCheck::Error(tr(&format!("End the name with an archive extension: {exts}")));
            }
            let add = !items.is_empty();
            let (title, ok) = if add { ("Add to Archive", "Create") } else { ("New Archive", "Create") };
            let buttons = [FooterButton::new(tr(ok), DialogRole::Accept).enabled(!check.blocks()), FooterButton::new(tr("Cancel"), DialogRole::Cancel)];
            let shown = Dialog::new(tr(title)).opened(Bind::bound(&mut open)).close_on_enter(true).buttons(buttons).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    let shown_name = if name.trim().is_empty() { tr("New archive") } else { name.trim().to_string() };
                    let icon = icons.of(&crate::model::FileEntry { name: shown_name.clone(), is_dir: false, size: None, modified: None, ..Default::default() }, inside);
                    let format = kind.map(|_| {
                        let lower = name.trim().to_lowercase();
                        crate::archive::WRITABLE.iter().filter(|(_, e)| lower.ends_with(e)).max_by_key(|(_, e)| e.len()).map_or("", |(l, _)| *l)
                    });
                    let about = match items.as_slice() {
                        [] => format.map_or_else(|| tr("Archive"), |f| tr(&format!("{f} archive"))),
                        [(one, _)] => tr(&format!("With “{}”", one.name())),
                        _ => tr(&format!("With {}", tr(&count(items.len() as u64, "{n} item", "{n} items")))),
                    };
                    name_card(ui, &icon, &shown_name, &about, inside);
                    name_field(ui, "Name", name, &check);
                });
            });
            match shown.output.picked {
                Some(0) if !check.blocks() => Some(Some(Action::MakeArchive { at: inside.join(name.trim()), items: std::mem::take(items) })),
                Some(0) => None,
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::Rename { from, is_dir, name, taken, icon, about } => {
            let unchanged = name.trim() == from.name();
            let check = check_name(name.trim(), taken, Some(from.name()));
            let buttons = [FooterButton::new(tr("Rename"), DialogRole::Accept).enabled(!check.blocks() && !unchanged), FooterButton::new(tr("Cancel"), DialogRole::Cancel)];
            let shown = Dialog::new(tr("Rename")).opened(Bind::bound(&mut open)).close_on_enter(true).buttons(buttons).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    let folder = from.parent().unwrap_or_else(|| from.clone());
                    name_card(ui, icon, from.name(), about, &folder);
                    name_field(ui, "New name", name, &check);
                });
            });
            let name = name.trim();
            let to = from.parent().map(|p| p.join(name));
            match shown.output.picked {
                Some(0) if !check.blocks() && !unchanged => to.map(|to| Some(Action::Rename { from: from.clone(), to, is_dir: *is_dir })),
                Some(0) => None,
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::Delete { items, icon, title, about } => {
            let folders = items.iter().filter(|(_, d)| *d).count();
            let warning = match (items.len(), folders) {
                (1, 1) => tr("The folder is deleted with everything in it. This cannot be undone."),
                (_, 0) => tr("This cannot be undone."),
                _ => tr("Folders are deleted with everything in them. This cannot be undone."),
            };
            let shown = Dialog::new(tr("Delete")).opened(Bind::bound(&mut open)).buttons(ok_cancel("Delete", DialogRole::Destructive)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    let folder = items[0].0.parent().unwrap_or_else(|| items[0].0.clone());
                    name_card(ui, icon, title, about, &folder);
                    name_message(ui, &NameCheck::Warn(warning.clone()));
                });
            });
            match shown.output.picked {
                Some(0) => Some(Some(Action::Delete(std::mem::take(items)))),
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::Preview(p) => {
            use crate::editor::host::Content as _;
            let editable = matches!(p.state, PreviewState::Ready { editable: true, .. });
            let changed = editable && p.editor.as_ref().is_some_and(|e| e.is_dirty());
            let buttons: Vec<FooterButton> = if editable {
                vec![
                    FooterButton::new(tr("Open in App"), DialogRole::Other).stays_open(true),
                    FooterButton::new(tr("Close"), DialogRole::Cancel),
                    // Save keeps the editor open, as an editor's Save does.
                    FooterButton::new(tr("Save"), DialogRole::Accept).enabled(changed).stays_open(true),
                ]
            } else {
                vec![FooterButton::new(tr("Open in App"), DialogRole::Other).stays_open(true), FooterButton::new(tr("Close"), DialogRole::Accept)]
            };
            // One title and one id for the dialog while it is open: a title that changed with the text would make it a new
            // dialog, and the editor would lose the keyboard after the first character typed.
            let title = p.at.name().to_string();
            let mut save_key = false;
            let shown = Dialog::new(title)
                .id_salt(("cyberdog.preview", p.at.display()))
                // The editor takes the keyboard itself. The dialog's own pick (its Save button) would wait while
                // Save is off, then take the focus from the editor at the first character typed, which turns it on.
                .initial_focus(gui::ui::runtime::focus::Initial::Keep)
                .opened(Bind::bound(&mut open))
                .resizable(true)
                .roomy(true)
                .close_on_enter(false)
                .buttons(buttons)
                .show(ui, |ui, _| {
                // One size for the editor, from the window, whatever the file holds.
                let area = ui.ctx().content_rect();
                let (w, h) = ((area.width() * 0.75).clamp(480.0, 1400.0), (area.height() * 0.62).clamp(220.0, 900.0));
                // A file with nothing to show (not text, or not readable) gets a message's width, not the editor's.
                let message_only = matches!(p.state, PreviewState::Binary | PreviewState::Failed(_));
                Stack::new().show(ui, |ui, _| {
                    ui.set_width(if message_only { w.min(MESSAGE_WIDTH) } else { w });
                    Text::new(p.at.shown()).shade(Shade::Muted).elide(gui::ui::display::Elide::Middle).show(ui);
                    match &p.state {
                        PreviewState::Loading => {
                            Text::new(tr("Loading…")).shade(Shade::Muted).show(ui);
                        }
                        PreviewState::Binary => {
                            Text::new(tr("This file is not text. Open it in its app to see it.")).show(ui);
                        }
                        PreviewState::Failed(e) => {
                            Text::new(tr(&format!("Cannot read this file: {e}"))).tone(Tone::Bad).show(ui);
                        }
                        PreviewState::Ready { editable, cut } => {
                            if *cut {
                                Text::new(tr("Only the start of this large file is shown; it cannot be edited here.")).tone(Tone::Warn).show(ui);
                            } else if !editable {
                                Text::new(tr("Files on a connection are shown read-only.")).shade(Shade::Muted).show(ui);
                            }
                        }
                    }
                    let Some(editor) = p.editor.as_mut() else { return };
                    let mut cx = crate::editor::host::Cx::new(crate::editor::host::Colors::of(ui));
                    // The editor's commands by their keys.
                    let pressed = |ui: &mut Ui, m: egui::Modifiers, k: egui::Key| ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(m, k)));
                    let (cmd, shift) = (egui::Modifiers::COMMAND, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
                    let keys: [(egui::Modifiers, egui::Key, &str); 12] = [
                        (cmd, egui::Key::F, "text.find"),
                        (cmd, egui::Key::H, "text.replace"),
                        (cmd, egui::Key::G, "text.goto"),
                        (shift, egui::Key::Z, "edit.redo"),
                        (cmd, egui::Key::Z, "edit.undo"),
                        (cmd, egui::Key::Y, "edit.redo"),
                        (cmd, egui::Key::Slash, "text.comment"),
                        (cmd, egui::Key::CloseBracket, "text.indent"),
                        (cmd, egui::Key::OpenBracket, "text.outdent"),
                        // Not Alt+Z, as other editors have it: the window keeps Alt with a letter for its menus.
                        (shift, egui::Key::W, "text.wrap"),
                        (egui::Modifiers::SHIFT | egui::Modifiers::ALT, egui::Key::F, "text.format"),
                        (cmd | egui::Modifiers::ALT, egui::Key::Num0, "text.resetSize"),
                    ];
                    for (m, k, id) in keys {
                        if pressed(ui, m, k)
                            && editor.enabled(id)
                            && let Err(e) = editor.run(id, &serde_json::Value::Null, &mut cx)
                        {
                            cx.status(tr(&e));
                        }
                    }
                    save_key = editable && pressed(ui, cmd, egui::Key::S);
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
                    ui.scope_builder(egui::UiBuilder::new().id_salt("editor").max_rect(rect), |ui| {
                        ui.set_clip_rect(rect);
                        editor.view(ui, &mut cx);
                    });
                    // A thin edge around the text, as the toolkit's wells have.
                    ui.painter().rect_stroke(rect, 3.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
                    // The status line: the caret and the lines (and the editor's last message) at the start, the line
                    // endings and encoding to pick from at the end.
                    ui.horizontal(|ui| {
                        ui.set_width(w);
                        // One height for the row, the pickers' with their room around the text: both ends centre on it.
                        ui.set_min_height(ui.text_style_height(&egui::TextStyle::Body) + 10.0);
                        let dim = ui.visuals().weak_text_color();
                        ui.label(egui::RichText::new(editor.status_text()).color(dim));
                        if changed {
                            ui.label(egui::RichText::new(format!("  ·  • {}", tr("Unsaved changes"))).color(ui.visuals().warn_fg_color));
                        }
                        if let Some(note) = &p.note {
                            ui.label(egui::RichText::new(format!("  ·  {note}")).color(dim));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            // Laid out from the end edge: the encoding last, the line endings before it.
                            editor.encoding_choice(ui);
                            editor.endings_choice(ui);
                        });
                    });
                    if let Some(last) = cx.messages.pop() {
                        p.note = Some(last);
                    }
                });
            });
            let picked = shown.output.picked;
            let save = |p: &mut Preview| {
                let editor = p.editor.as_mut()?;
                let bytes = editor.save(std::path::Path::new(p.at.name())).ok()?;
                editor.saved();
                Some(Action::Save { at: p.at.clone(), bytes })
            };
            match (picked, editable) {
                // The app opens the file and keeps the preview open.
                (Some(0), _) => Some(Some(Action::OpenFile(p.at.clone()))),
                (Some(2), true) if changed => save(p).map(Some),
                (Some(2), _) => None,
                (Some(_), _) => Some(None),
                (None, true) if save_key && changed => save(p).map(Some),
                (None, _) => shown.output.closed.map(|_| None),
            }
        }
        Modal::Notice { text, error } => {
            let title = if *error { "Error" } else { "Information" };
            let shown = Dialog::new(tr(title)).opened(Bind::bound(&mut open)).close_on_enter(true).buttons([FooterButton::new(tr("OK"), DialogRole::Accept)]).show(ui, |ui, _| {
                // The icon and the text centred on each other, the text however many lines it takes.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (icon, (r, g, b)) = if *error { ("error", (220, 70, 70)) } else { ("info", (66, 150, 230)) };
                    let spec = gui::ui::primitives::IconSpec::svg(gui::behavior::IconId::new(icon)).data_color(crate::icons::tint(r, g, b));
                    gui::ui::display::Picture::painter("", gui::ui::list::ThumbAspect::SQUARE, move |pcx, rect| pcx.with_draw(|draw| draw.icon(rect, &spec)))
                        .extent(gui::ui::display::PictureSize::Thumb(gui::ui::list::ThumbSize::Small))
                        .show(ui);
                    ui.scope(|ui| {
                        ui.set_max_width(420.0);
                        Text::new(tr(text)).show(ui);
                    });
                });
            });
            match shown.output.picked {
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::Sync(d) => {
            let plan = d.plan.as_ref().and_then(|p| p.as_ref().ok());
            let ready = plan.is_some_and(|p| !p.is_empty());
            let deletes = plan.map_or(0, |p| p.delete.len());
            let go = FooterButton::new(tr("Synchronize"), if deletes > 0 { DialogRole::Destructive } else { DialogRole::Accept }).enabled(ready);
            let buttons = [FooterButton::new(tr("Swap Direction"), DialogRole::Other).stays_open(true).enabled(d.plan.is_some()), go, FooterButton::new(tr("Cancel"), DialogRole::Cancel)];
            let shown = Dialog::new(tr("Synchronize Folders")).opened(Bind::bound(&mut open)).close_on_enter(false).buttons(buttons).show(ui, |ui, _| {
                // One width and one list height whatever the comparison finds, so the dialog keeps its size when it
                // ends.
                let width = (ui.ctx().content_rect().width() * 0.6).clamp(420.0, 640.0);
                let list_h = (ui.ctx().content_rect().height() * 0.4).clamp(160.0, 340.0);
                ui.set_width(width);
                Stack::new().show(ui, |ui, _| {
                    ui.scope(|ui| {
                        ui.set_max_width(width);
                        Text::new(tr("Makes the destination the same as the source: copies what is new or changed and deletes what the source does not have.")).shade(Shade::Muted).show(ui);
                    });
                    sync_places(ui, &d.from, &d.to, width);
                    Divider::horizontal().show(ui);
                    sync_summary(ui, d.plan.as_ref());
                    sync_list(ui, d.plan.as_ref(), width, list_h, (&d.from, &d.to), icons);
                    sync_status(ui, d.plan.as_ref());
                });
            });
            match shown.output.picked {
                Some(0) => Some(Some(Action::PlanSync { from: d.to.clone(), to: d.from.clone() })),
                Some(1) if ready => Some(Some(Action::Sync { from: d.from.clone(), to: d.to.clone() })),
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::Properties(p) => {
            let view = properties_view(p);
            let shown = Dialog::new(tr("Properties")).opened(Bind::bound(&mut open)).close_on_enter(true).buttons([FooterButton::new(tr("Close"), DialogRole::Accept)]).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    // The item itself: its icon, its name large, its type under it.
                    Row::new().show(ui, |ui, _| {
                        let icon = &p.icon;
                        gui::ui::display::Picture::painter("", gui::ui::list::ThumbAspect::SQUARE, move |pcx, rect| pcx.with_draw(|draw| draw.icon(rect, icon)))
                            .extent(gui::ui::display::PictureSize::Thumb(gui::ui::list::ThumbSize::Large))
                            .show(ui);
                        Stack::new().gap(gui::ui::contract::Gap::None).show(ui, |ui, _| {
                            Text::new(view.title.clone()).role(gui::theme::TypeRole::Heading).elide(gui::ui::display::Elide::Middle).show(ui);
                            Text::new(tr(&view.kind)).shade(Shade::Muted).show(ui);
                        });
                    });
                    for group in view.groups.iter().filter(|g| !g.is_empty()) {
                        Divider::horizontal().show(ui);
                        for (label, value) in group {
                            property_row(ui, label, &tr(value));
                        }
                    }
                });
            });
            match shown.output.picked {
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::DeleteRemote { name } => {
            let shown = Dialog::new(tr("Delete Connection")).opened(Bind::bound(&mut open)).buttons(ok_cancel("Delete", DialogRole::Destructive)).show(ui, |ui, _| {
                Text::new(tr(&format!("Remove the connection “{name}” from the rclone configuration? Files on it are not touched."))).show(ui);
            });
            match shown.output.picked {
                Some(0) => Some(Some(Action::DeleteRemote(name.clone()))),
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        Modal::InstallRclone { why, winget } => {
            let how = if *winget {
                "Cyberdog installs it with winget (Windows Package Manager), which accepts the rclone package's and the winget \
                 source's agreements. If that fails, it downloads the current release from rclone.org instead and checks it \
                 against the release's SHA256 checksums."
            } else {
                "Cyberdog downloads the current release from rclone.org and checks it against the release's SHA256 checksums."
            };
            let shown = Dialog::new(tr("Install rclone")).opened(Bind::bound(&mut open)).close_on_enter(true).buttons(ok_cancel("OK", DialogRole::Accept)).show(ui, |ui, _| {
                Stack::new().show(ui, |ui, _| {
                    Text::new(tr(why)).show(ui);
                    Text::new(tr("Install it now?")).show(ui);
                    Text::new(tr("Cyberdog uses rclone for every connection (SFTP, S3, Google Drive and the rest). Local folders work without it.")).show(ui);
                    Text::new(tr(how)).shade(Shade::Muted).show(ui);
                });
            });
            match shown.output.picked {
                Some(0) => Some(Some(Action::InstallRclone)),
                Some(_) => Some(None),
                None => shown.output.closed.map(|_| None),
            }
        }
        // Shown by the app, which owns what Preferences acts on.
        Modal::Preferences(_) | Modal::Connections(_) => None,
        Modal::Connect(c) => c.show(ui, providers),
        Modal::Unlock(u) => u.show(ui),
    }
}

/// What is wrong with a file or folder name, or worth knowing about it, judged for every system the file might end up
/// on: Linux, macOS and Windows, and the services rclone reaches.
#[derive(Clone, Debug, PartialEq)]
pub enum NameCheck {
    Fine,
    /// Allowed, but worth knowing (hidden).
    Note(String),
    /// Allowed here, but a problem elsewhere (Windows, a case-blind disk).
    Warn(String),
    /// Not allowed: the button stays off.
    Error(String),
}

impl NameCheck {
    pub fn blocks(&self) -> bool {
        matches!(self, NameCheck::Error(_))
    }
}

/// The characters Windows does not allow in a name (with `/`, refused everywhere, and control characters).
const WINDOWS_FORBIDS: &[char] = &['<', '>', ':', '"', '\\', '|', '?', '*'];

/// Checks `name` for a folder holding `taken`; `current` is the item's own name when renaming it.
pub fn check_name(name: &str, taken: &[String], current: Option<&str>) -> NameCheck {
    if name.is_empty() {
        return NameCheck::Error(tr("Enter a name."));
    }
    if name == "." || name == ".." {
        return NameCheck::Error(tr("“.” and “..” cannot be used as names."));
    }
    if name.contains('/') || name.contains('\0') {
        return NameCheck::Error(tr("A name cannot contain “/”."));
    }
    if name.len() > 255 {
        return NameCheck::Error(tr("The name is too long: most disks allow at most 255 bytes."));
    }
    let others = || taken.iter().filter(|t| Some(t.as_str()) != current);
    if others().any(|t| t == name) {
        return NameCheck::Error(tr(&format!("“{name}” already exists here.")));
    }
    let mut bad: Vec<char> = name.chars().filter(|c| WINDOWS_FORBIDS.contains(c)).collect();
    bad.dedup();
    if !bad.is_empty() {
        let chars = bad.iter().map(|c| format!("{c}")).collect::<Vec<_>>().join(" ");
        let text = tr(&format!("Windows does not allow these characters in names: {chars}"));
        return if cfg!(windows) { NameCheck::Error(text) } else { NameCheck::Warn(text) };
    }
    if name.chars().any(char::is_control) {
        return NameCheck::Warn(tr("The name contains invisible control characters, which many apps and Windows refuse."));
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return NameCheck::Warn(tr("Windows does not allow a name to end with a dot or a space."));
    }
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0');
    if reserved {
        return NameCheck::Warn(tr(&format!("“{stem}” is a reserved name on Windows; such a file cannot be opened there.")));
    }
    if others().any(|t| t.to_lowercase() == name.to_lowercase()) {
        return NameCheck::Warn(tr("Another item here differs only in upper and lower case; Windows and macOS treat the two names as the same."));
    }
    if name.starts_with('.') {
        return NameCheck::Note(tr("Names starting with a dot are hidden on Linux and macOS."));
    }
    NameCheck::Fine
}

/// The width of the name dialogs' content: the same every time, whatever the name.
const NAME_DIALOG_WIDTH: f32 = 440.0;
/// The width of the file viewer when it shows only a message (a file that is not text): its path and a line.
const MESSAGE_WIDTH: f32 = 440.0;

/// The card at the top of a name dialog: the item's icon, large, beside its name (strong), a line about it (its type
/// and size, or what is being made) and the folder it is in (muted, shortened in the middle).
/// The folder line of the card in the Delete and name dialogs: written as the system writes paths (backslashes on
/// Windows).
fn card_folder(folder: &Location) -> String {
    folder.shown()
}

fn name_card(ui: &mut Ui,icon: &gui::ui::primitives::IconSpec<'static>, title: &str, about: &str, folder: &Location) {
    ui.set_width(NAME_DIALOG_WIDTH);
    Row::new().show(ui, |ui, _| {
        let icon = icon.clone();
        gui::ui::display::Picture::painter("", gui::ui::list::ThumbAspect::SQUARE, move |pcx, rect| pcx.with_draw(|draw| draw.icon(rect, &icon)))
            .extent(gui::ui::display::PictureSize::Thumb(gui::ui::list::ThumbSize::Large))
            .show(ui);
        Stack::new().gap(gui::ui::contract::Gap::None).show(ui, |ui, _| {
            ui.set_max_width(NAME_DIALOG_WIDTH - 80.0);
            Text::new(title.to_string()).role(gui::theme::TypeRole::BodyStrong).elide(gui::ui::display::Elide::Middle).show(ui);
            if !about.is_empty() {
                Text::new(about.to_string()).shade(Shade::Muted).show(ui);
            }
            Text::new(card_folder(folder)).shade(Shade::Muted).elide(gui::ui::display::Elide::Middle).show(ui);
        });
    });
    Divider::horizontal().show(ui);
}

/// A name dialog's field: its label over it, the field the dialog's width, and the message line under it.
fn name_field(ui: &mut Ui, label: &str, name: &mut String, check: &NameCheck) {
    Stack::new().gap(gui::ui::contract::Gap::Tight).show(ui, |ui, _| {
        Text::new(tr(label)).role(gui::theme::TypeRole::Label).shade(Shade::Muted).show(ui);
        TextField::new(tr(label), Bind::bound(name)).width_chars(64).select_on_focus().show(ui);
        name_message(ui, check);
    });
}

/// The line under a name field: what is wrong with the name (red), what to watch for (amber), or a note (muted), each
/// with its icon. Always one line high, so the dialog does not move as the name is typed.
fn name_message(ui: &mut Ui, check: &NameCheck) {
    let line = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
    ui.horizontal(|ui| {
        ui.set_min_height(line);
        ui.set_max_width(NAME_DIALOG_WIDTH);
        ui.spacing_mut().item_spacing.x = 6.0;
        let (icon, tint, text, tone) = match check {
            NameCheck::Error(e) => ("error", (220, 70, 70), e, Some(Tone::Bad)),
            NameCheck::Warn(w) => ("warning", (215, 150, 30), w, Some(Tone::Warn)),
            NameCheck::Note(n) => ("info", (130, 130, 140), n, None),
            NameCheck::Fine => return,
        };
        let (r, g, b) = tint;
        let spec = gui::ui::primitives::IconSpec::svg(gui::behavior::IconId::new(icon)).data_color(crate::icons::tint(r, g, b));
        gui::ui::display::Picture::painter("", gui::ui::list::ThumbAspect::SQUARE, move |pcx, rect| pcx.with_draw(|draw| draw.icon(rect, &spec))).show(ui);
        let text = Text::new(text.clone());
        match tone {
            Some(t) => text.tone(t).show(ui),
            None => text.shade(Shade::Muted).show(ui),
        };
    });
}

const LABEL_WIDTH: f32 = 150.0;
const FORM_WIDTH: f32 = 400.0;
const FIELD_CHARS: u16 = 48;
/// The height of a text field or select: a label is centred on it, not on the help under the field.
pub(crate) const FIELD_HEIGHT: f32 = 24.0;

/// One form row: a right-aligned label of fixed width, centred on the field, beside a column of `FORM_WIDTH`.
pub(crate) fn row(ui: &mut Ui, text: &str, field: impl FnOnce(&mut Ui)) {
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        ui.allocate_ui_with_layout(egui::vec2(LABEL_WIDTH, FIELD_HEIGHT), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.set_min_size(egui::vec2(LABEL_WIDTH, FIELD_HEIGHT));
            if !text.is_empty() {
                Text::new(crate::i18n::tr(text)).show(ui);
            }
        });
        ui.vertical(|ui| {
            ui.set_width(FORM_WIDTH);
            field(ui);
        });
    });
    ui.add_space(8.0);
}

/// A form row whose value is text, not a field: centred on a field's height beside its label, and set in as far as
/// a field's text is, so it lines up with the label and with the fields under it.
fn value_row(ui: &mut Ui, label: &str, value: String) {
    row(ui, label, |ui| {
        ui.allocate_ui_with_layout(egui::vec2(FORM_WIDTH, FIELD_HEIGHT), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_size(egui::vec2(FORM_WIDTH, FIELD_HEIGHT));
            ui.add_space(VALUE_INSET);
            Text::new(value).show(ui);
        });
    });
}

/// How far a field's text sits in from its edge: a [`value_row`]'s text is set in as far.
const VALUE_INSET: f32 = 6.0;

/// `key_file_pass` → `Key file pass`.
fn pretty(option: &str) -> String {
    let mut s = option.replace('_', " ");
    if let Some(first) = s.get(..1) {
        s.replace_range(..1, &first.to_uppercase());
    }
    s
}

/// The services the picker offers, in alphabetical order: every rclone back end, with the S3 back end split into its
/// providers (Cloudflare R2, Wasabi, MinIO…) so each is found by its own name. An S3 provider's key is `s3:<provider>`.
/// Back ends New Connection does not offer: ones that wrap another connection (a cache, checksums, chunks,
/// compression, several remotes as one, an alias, reading archives, which Cyberdog does itself), ones that are not
/// storage (memory, the local disk, which the Local tab is), an old name (`tardigrade` is Storj) and DOI datasets.
/// `crypt` stays: encrypting a connection is worth having. Connections of these kinds made elsewhere still show.
const NOT_OFFERED: &[&str] = &["cache", "hasher", "chunker", "compress", "combine", "union", "alias", "archive", "memory", "local", "tardigrade", "doi"];

/// S3 providers not offered: Autonomys Auto Drive and rclone's own test server.
const S3_NOT_OFFERED: &[&str] = &["Autonomys", "Rclone"];

/// The groups the service picker sorts services into, in order, and the back ends in each; S3's providers have
/// [`S3_GROUP`], and a back end in none of them goes under [`OTHER_GROUP`].
const SERVICE_GROUPS: &[(&str, &[&str])] = &[
    (
        "Cloud drives",
        &[
            "box", "dosya", "drime", "drive", "dropbox", "fichier", "filefabric", "filelu", "filen", "filescom", "gofile", "google photos",
            "hidrive", "huaweidrive", "iclouddrive", "internxt", "jottacloud", "kdrive", "koofr", "linkbox", "mailru", "mega", "onedrive",
            "opendrive", "pcloud", "pikpak", "pixeldrain", "premiumizeme", "protondrive", "putio", "quatrix", "seafile", "shade", "sharefile",
            "sugarsync", "ulozto", "yandex", "zoho",
        ],
    ),
    (S3_GROUP, &[]),
    ("Object storage", &["azureblob", "azurefiles", "b2", "google cloud storage", "netstorage", "oracleobjectstorage", "qingstor", "sia", "storj", "swift"]),
    ("Servers and protocols", &["ftp", "hdfs", "http", "sftp", "smb", "webdav"]),
    ("Media and archives", &["cloudinary", "imagekit", "internetarchive"]),
    ("Encryption", &["crypt"]),
];
const S3_GROUP: &str = "S3-compatible storage";
const OTHER_GROUP: &str = "Other";

/// The group of the service picker's entry `key` (`s3:<provider>` or a back end's name).
fn service_group(key: &str) -> &'static str {
    if key.starts_with("s3:") {
        return S3_GROUP;
    }
    SERVICE_GROUPS.iter().find(|(_, kinds)| kinds.contains(&key)).map_or(OTHER_GROUP, |(group, _)| group)
}

/// The service picker's names: short enough to show whole, the name people know the service by. Each with words the
/// search also matches, beside its rclone name and description: other names, owners, what it is used for.
const SERVICE_NAMES: &[(&str, &str, &str)] = &[
    ("azureblob", "Azure Blob Storage", "microsoft"),
    ("azurefiles", "Azure Files", "microsoft smb share"),
    ("b2", "Backblaze B2", "backblaze"),
    ("box", "Box", ""),
    ("cloudinary", "Cloudinary", "images media cdn"),
    ("crypt", "Encrypted folder", "crypt encrypt encryption password secure wrap"),
    ("dosya", "Dosya", "dosya.dev"),
    ("drime", "Drime", ""),
    ("drive", "Google Drive", "gdrive google workspace"),
    ("dropbox", "Dropbox", ""),
    ("fichier", "1Fichier", "fichier"),
    ("filefabric", "Enterprise File Fabric", "storagemadeeasy smestorage"),
    ("filelu", "FileLu", ""),
    ("filen", "Filen", "end-to-end encrypted"),
    ("filescom", "Files.com", "files"),
    ("ftp", "FTP", "ftps server"),
    ("gofile", "Gofile", ""),
    ("google cloud storage", "Google Cloud Storage", "gcs gcp google bucket"),
    ("google photos", "Google Photos", "pictures images"),
    ("hdfs", "Hadoop HDFS", "hadoop"),
    ("hidrive", "HiDrive", "strato ionos"),
    ("http", "HTTP", "web server url read-only"),
    ("huaweidrive", "Huawei Drive", "huawei cloud"),
    ("iclouddrive", "iCloud Drive", "apple icloud photos"),
    ("imagekit", "ImageKit", "images media cdn"),
    ("internetarchive", "Internet Archive", "archive.org wayback"),
    ("internxt", "Internxt", "drive"),
    ("jottacloud", "Jottacloud", "telia elkjop"),
    ("kdrive", "Infomaniak kDrive", "infomaniak"),
    ("koofr", "Koofr", "digi storage"),
    ("linkbox", "Linkbox", ""),
    ("mailru", "Mail.ru Cloud", "mail.ru vk"),
    ("mega", "MEGA", ""),
    ("netstorage", "Akamai NetStorage", "akamai"),
    ("onedrive", "OneDrive", "microsoft sharepoint office 365"),
    ("opendrive", "OpenDrive", ""),
    ("oracleobjectstorage", "Oracle Object Storage", "oracle oci bucket"),
    ("pcloud", "pCloud", ""),
    ("pikpak", "PikPak", ""),
    ("pixeldrain", "Pixeldrain", ""),
    ("premiumizeme", "premiumize.me", "premiumize"),
    ("protondrive", "Proton Drive", "proton encrypted"),
    ("putio", "put.io", "putio"),
    ("qingstor", "QingStor", "qingcloud"),
    ("quatrix", "Quatrix", "maytech"),
    ("seafile", "Seafile", "self-hosted"),
    ("sftp", "SFTP / SSH", "ssh scp server nas linux"),
    ("shade", "Shade", ""),
    ("sharefile", "ShareFile", "citrix"),
    ("sia", "Sia", "decentralized"),
    ("smb", "SMB / Windows share", "cifs samba windows nas network"),
    ("storj", "Storj", "decentralized tardigrade"),
    ("sugarsync", "SugarSync", ""),
    ("swift", "OpenStack Swift", "rackspace cloud files blomp ovh openstack"),
    ("ulozto", "Uloz.to", "ulozto"),
    ("webdav", "WebDAV", "nextcloud owncloud sharepoint server"),
    ("yandex", "Yandex Disk", "yandex"),
    ("zoho", "Zoho WorkDrive", "zoho"),
];

/// S3's providers' names in the service and provider pickers, by rclone's provider value, with search words.
const S3_NAMES: &[(&str, &str, &str)] = &[
    ("AWS", "Amazon S3", "amazon aws web services"),
    ("Alibaba", "Alibaba Cloud OSS", "aliyun"),
    ("ArvanCloud", "Arvan Cloud", ""),
    ("BizflyCloud", "Bizfly Cloud", ""),
    ("Cellar", "Clever Cloud Cellar", "clever cloud"),
    ("Ceph", "Ceph", "self-hosted radosgw"),
    ("ChinaMobile", "China Mobile Ecloud", ""),
    ("Cloudflare", "Cloudflare R2", "r2"),
    ("Cubbit", "Cubbit DS3", ""),
    ("DigitalOcean", "DigitalOcean Spaces", "spaces do"),
    ("Dreamhost", "DreamObjects", "dreamhost"),
    ("Exaba", "Exaba", ""),
    ("Fastly", "Fastly", ""),
    ("FileLu", "FileLu S5", ""),
    ("FlashBlade", "Pure Storage FlashBlade", "pure storage"),
    ("GCS", "Google Cloud Storage (S3)", "gcs gcp google"),
    ("HCP", "Hitachi Content Platform", "hitachi hcp"),
    ("Hetzner", "Hetzner", ""),
    ("HuaweiOBS", "Huawei OBS", "huawei cloud"),
    ("IBMCOS", "IBM Cloud Object Storage", "ibm cos"),
    ("IDrive", "IDrive e2", ""),
    ("IONOS", "IONOS Cloud", ""),
    ("ImpossibleCloud", "Impossible Cloud", ""),
    ("Infomaniak", "Infomaniak Swiss Backup", ""),
    ("Intercolo", "Intercolo", ""),
    ("Leviia", "Leviia", ""),
    ("Liara", "Liara", ""),
    ("Linode", "Linode", "akamai"),
    ("LyveCloud", "Seagate Lyve Cloud", "seagate"),
    ("Magalu", "Magalu Cloud", ""),
    ("Mega", "MEGA S4", "mega"),
    ("Minio", "MinIO", "self-hosted"),
    ("Neon", "Neon", ""),
    ("Netease", "NetEase NOS", ""),
    ("OVHcloud", "OVHcloud", "ovh"),
    ("Outscale", "OUTSCALE", "3ds dassault"),
    ("Petabox", "Petabox", ""),
    ("Qiniu", "Qiniu Kodo", ""),
    ("Rabata", "Rabata", ""),
    ("RackCorp", "RackCorp", ""),
    ("RelAix", "RelAix", ""),
    ("Scaleway", "Scaleway", ""),
    ("Scality", "Scality", "ring artesca"),
    ("SeaweedFS", "SeaweedFS", "self-hosted"),
    ("Selectel", "Selectel", ""),
    ("Servercore", "Servercore", ""),
    ("SpectraLogic", "Spectra BlackPearl", "spectra logic"),
    ("Storj", "Storj (S3)", "decentralized"),
    ("Synology", "Synology C2", "nas"),
    ("TencentCOS", "Tencent COS", "tencent cloud"),
    ("US3", "UCloud US3", "ucloud"),
    ("Wasabi", "Wasabi", ""),
    ("Zadara", "Zadara", ""),
    ("Zata", "Zata", ""),
    ("ZeroServices", "Zero Services", "zero-z3"),
    ("Other", "Other S3-compatible", "custom any generic"),
];

/// The short name and search words of the back end `p`: from [`SERVICE_NAMES`], else its description when that is
/// short, else its rclone name.
fn service_name(p: &Provider) -> (String, String) {
    let words = format!("{} {}", p.name, p.description);
    match SERVICE_NAMES.iter().find(|(name, _, _)| *name == p.name) {
        Some((_, short, extra)) => (short.to_string(), format!("{words} {extra}")),
        None => (whole_or(&p.description, &p.name), words),
    }
}

/// The short name and search words of S3's provider `value`, whose rclone help is `help`.
fn s3_name(value: &str, help: &str) -> (String, String) {
    let words = format!("s3 {value} {help}");
    match S3_NAMES.iter().find(|(v, _, _)| *v == value) {
        Some((_, short, extra)) => (short.to_string(), format!("{words} {extra}")),
        None => (whole_or(help, value), words),
    }
}

/// `text` when it is short enough to show whole (no `…` in a list), else `fallback`.
fn whole_or(text: &str, fallback: &str) -> String {
    let text = text.trim();
    let mut whole = if text.is_empty() || text.chars().count() > 32 { fallback.to_string() } else { text.to_string() };
    // The first letter in capitals, as rclone's own descriptions mostly are (`seafile` → `Seafile`).
    if let Some(first) = whole.chars().next() {
        whole.replace_range(..first.len_utf8(), &first.to_uppercase().to_string());
    }
    whole
}

/// The services New Connection offers, under a heading per group (cloud drives, S3-compatible storage, …), each
/// group alphabetical.
fn service_choices(providers: &[Provider]) -> Vec<Choice<String>> {
    // Key, shown name, search words.
    let mut out: Vec<(String, String, String)> = Vec::new();
    for p in providers.iter().filter(|p| offered(&p.name)) {
        if p.name != "s3" {
            let (name, words) = service_name(p);
            out.push((p.name.clone(), name, words));
            continue;
        }
        let kinds = p.options.iter().find(|o| o.name == "provider").and_then(|o| o.examples.as_ref());
        for e in kinds.into_iter().flatten().filter(|e| !e.value.is_empty() && !S3_NOT_OFFERED.contains(&e.value.as_str())) {
            let (name, words) = s3_name(&e.value, e.help.lines().next().unwrap_or("").trim());
            out.push((format!("s3:{}", e.value), name, words));
        }
    }
    out.sort_by(|a, b| crate::model::natural(&a.1, &b.1));
    let groups = SERVICE_GROUPS.iter().map(|(g, _)| *g).chain([OTHER_GROUP]);
    let mut choices = Vec::new();
    for group in groups {
        let mut members = out.iter().filter(|(key, _, _)| service_group(key) == group).peekable();
        if members.peek().is_some() {
            choices.push(Choice::heading(tr(group)));
            choices.extend(members.map(|(key, label, words)| Choice::new(key.clone(), label.clone()).keywords(words.clone())));
        }
    }
    choices
}

/// The service picker's entry `c` with its service's logo: `s3:<provider>` an S3 provider's, else the back end's.
fn with_logo(ctx: &egui::Context, c: &Choice<String>) -> Choice<String> {
    let key = c.value().cloned().unwrap_or_default();
    let (kind, s3) = match key.split_once(':') {
        Some((kind, provider)) => (kind, Some(provider)),
        None => (key.as_str(), None),
    };
    c.clone().icon(crate::connections::logo(ctx, kind, s3))
}

/// Whether New Connection offers the back end `name` (see [`NOT_OFFERED`]).
fn offered(name: &str) -> bool {
    !NOT_OFFERED.contains(&name)
}

/// A text placeholder for a setting where rclone has no example to show.
fn hint(kind: &str, provider: &str, option: &str) -> Option<&'static str> {
    match (kind, provider, option) {
        ("s3", "Cloudflare", "endpoint") => Some("https://<account id>.r2.cloudflarestorage.com"),
        _ => None,
    }
}

/// The two pages of the New Connection dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Page {
    Simple,
    Advanced,
}

/// One setting on the Simple page: an rclone option under a friendlier label, maybe prefilled.
struct Field {
    option: &'static str,
    label: &'static str,
    /// The starting value; the option's rclone default when empty.
    prefill: &'static str,
    /// Offer the option's examples as a list instead of a text field.
    pick: bool,
    /// The option is a URL entered as a server name: `https://` is added, and the prefill (the service's own
    /// server) is not saved.
    server: bool,
}

const fn f(option: &'static str, label: &'static str) -> Field {
    Field { option, label, prefill: "", pick: false, server: false }
}

impl Field {
    const fn prefill(self, prefill: &'static str) -> Self {
        Self { prefill, ..self }
    }
    const fn pick(self) -> Self {
        Self { pick: true, ..self }
    }
    const fn server(self, host: &'static str) -> Self {
        Self { prefill: host, server: true, ..self }
    }
}

/// The few settings a quick connection needs, per back end. Back ends not listed show rclone's basic options.
fn simple_fields(kind: &str) -> Option<&'static [Field]> {
    const SFTP: &[Field] = &[f("host", "Server"), f("port", "Port"), f("user", "Username"), f("pass", "Password"), f("key_file", "SSH key file")];
    const FTP: &[Field] = &[f("host", "Server"), f("port", "Port"), f("user", "Username"), f("pass", "Password"), f("explicit_tls", "Explicit TLS (FTPES)")];
    const SMB: &[Field] = &[f("host", "Server"), f("port", "Port"), f("user", "Username"), f("pass", "Password"), f("domain", "Domain")];
    const WEBDAV: &[Field] = &[f("url", "URL"), f("vendor", "Vendor").pick().prefill("other"), f("user", "Username"), f("pass", "Password")];
    // No Provider: the service picker names it (`s3:<provider>`), which sets it.
    const S3: &[Field] = &[
        f("access_key_id", "Access key ID"),
        f("secret_access_key", "Secret access key"),
        f("region", "Region"),
        f("endpoint", "Endpoint"),
    ];
    const B2: &[Field] = &[f("endpoint", "Server").server("api.backblazeb2.com"), f("account", "Key ID"), f("key", "Application key")];
    const AZURE: &[Field] = &[f("account", "Storage account"), f("key", "Access key")];
    const SWIFT: &[Field] = &[f("auth", "Auth URL"), f("user", "Username"), f("key", "API key / password"), f("tenant", "Tenant")];
    // The API key is fetched by signing in (see `cyberdog_rclone::filen`); it stays under Advanced for one already in hand.
    const FILEN: &[Field] = &[f("email", "Email"), f("password", "Password")];
    Some(match kind {
        "sftp" => SFTP,
        "ftp" => FTP,
        "smb" => SMB,
        "webdav" => WEBDAV,
        "s3" => S3,
        "b2" => B2,
        "azureblob" => AZURE,
        "swift" => SWIFT,
        "filen" => FILEN,
        k if OAUTH.contains(&k) || k == "local" => &[],
        _ => return None,
    })
}

/// Back ends whose top level is their buckets: New Connection offers a bucket to start in.
const BUCKETED: [&str; 2] = ["s3", "b2"];

/// Back ends that sign in through a browser.
const OAUTH: [&str; 7] = ["drive", "onedrive", "dropbox", "box", "pcloud", "google photos", "jottacloud"];

/// Back ends whose sign-in Connect does in the web browser, through `rclone authorize` (see
/// `cyberdog_rclone::authorize`). Jottacloud signs in another way: `rclone config` makes it.
pub const BROWSER_SIGN_IN: [&str; 10] = ["drive", "onedrive", "dropbox", "box", "pcloud", "google photos", "yandex", "zoho", "hidrive", "putio"];

/// An option whose value is `true` or `false`, shown as a checkbox.
fn is_bool(o: &ProviderOption) -> bool {
    matches!(o.default_str.as_str(), "true" | "false")
}

/// `api.example.com` from `https://user@api.example.com:443/path`.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['/', '?']).next().unwrap_or("");
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    rest.split(':').next().unwrap_or("")
}

fn with_scheme(url: &str) -> String {
    if url.contains("://") { url.to_string() } else { format!("https://{url}") }
}

/// The New Connection dialog: a name, a back end, then that back end's settings on a Simple and an Advanced page.
pub struct Connect {
    pub name: String,
    pub kind: String,
    /// Entered values by `provider.option`.
    values: BTreeMap<String, String>,
    page: Page,
    /// Keep passwords in the system keyring (otherwise they are asked once per session).
    save_password: bool,
    error: Option<String>,
    /// Remote names in use.
    taken: Vec<String>,
    /// The S3 provider whose fixed values were last filled in.
    prefilled_for: String,
    /// The values filled in for it, by key: replaced or cleared for the next provider unless edited since.
    prefilled: BTreeMap<String, String>,
    /// Filen's two-factor code, for the sign-in that fetches the API key; kept nowhere.
    two_factor: String,
    /// The bucket an S3 or B2 connection opens in, for a key that may not list the buckets.
    bucket: String,
    /// Editing the connection of this name, not making one: its name and service stay, empty secrets are kept.
    editing: Option<String>,
    /// The settings it had in rclone.conf, by option: one emptied is cleared there.
    original: BTreeMap<String, String>,
}

impl Connect {
    pub fn new(taken: Vec<String>) -> Self {
        Self { name: String::new(), kind: "sftp".into(), values: BTreeMap::new(), page: Page::Simple, save_password: true, error: None, taken, prefilled_for: String::new(), prefilled: BTreeMap::new(), two_factor: String::new(), bucket: String::new(), editing: None, original: BTreeMap::new() }
    }

    /// The form for editing the connection `name` with the settings `config` has in rclone.conf (`type` among them).
    /// Its secrets are not shown: their fields start empty, and an empty one keeps what is stored.
    pub fn edit(name: &str, config: &Map<String, Value>, provider: Option<&Provider>, save_password: bool, bucket: Option<&str>) -> Self {
        let mut c = Self::new(Vec::new());
        c.name = name.to_string();
        c.kind = config.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        c.save_password = save_password;
        c.editing = Some(name.to_string());
        c.bucket = bucket.unwrap_or_default().to_string();
        let secret = |k: &str| provider.is_some_and(|p| p.options.iter().any(|o| o.name == k && crate::secrets::is_secret(o)));
        for (k, v) in config.iter().filter(|(k, _)| k.as_str() != "type") {
            let Some(v) = v.as_str() else { continue };
            if !secret(k) {
                c.values.insert(c.key(k), v.to_string());
                c.original.insert(k.clone(), v.to_string());
            }
        }
        // The S3 provider's fixed values are the ones it has, not ones to fill in again.
        c.prefilled_for = c.value("provider").to_string();
        c
    }

    /// The picker's key for what is being set up: the back end, or `s3:<provider>`.
    fn service(&self) -> String {
        match self.kind.as_str() {
            "s3" => format!("s3:{}", if self.value("provider").is_empty() { "AWS" } else { self.value("provider") }),
            kind => kind.to_string(),
        }
    }

    fn set_service(&mut self, service: &str) {
        match service.strip_prefix("s3:") {
            Some(provider) => {
                self.kind = "s3".into();
                self.values.insert("s3.provider".into(), provider.to_string());
            }
            None => self.kind = service.to_string(),
        }
    }

    /// Fills the settings an S3 provider allows only one value for (`auto`, R2's region) once it is picked. A value
    /// filled for the previous provider is replaced or cleared; one typed in stays.
    fn prefill_provider(&mut self, p: &Provider) {
        let provider = self.value("provider").to_string();
        if self.kind != "s3" || provider == self.prefilled_for {
            return;
        }
        for (key, was) in std::mem::take(&mut self.prefilled) {
            if self.values.get(&key) == Some(&was) {
                self.values.remove(&key);
            }
        }
        for (o, _) in self.simple(p) {
            let only: Vec<_> = o.examples_for(&provider).into_iter().filter(|e| !e.value.is_empty()).collect();
            let key = self.key(&o.name);
            if o.name != "provider" && only.len() == 1 && self.values.get(&key).is_none_or(|v| v.trim().is_empty()) {
                self.values.insert(key.clone(), only[0].value.clone());
                self.prefilled.insert(key, only[0].value.clone());
            }
        }
        self.prefilled_for = provider;
    }

    fn key(&self, option: &str) -> String {
        format!("{}.{option}", self.kind)
    }

    fn value(&self, option: &str) -> &str {
        self.values.get(&self.key(option)).map_or("", |v| v.trim())
    }

    /// `p`'s options, once each, in the variant that applies to the chosen s3 `provider`.
    fn options<'p>(&self, p: &'p Provider) -> Vec<&'p ProviderOption> {
        let provider = self.value("provider");
        let mut out: Vec<&ProviderOption> = Vec::new();
        for o in p.options.iter().filter(|o| o.applies_to(provider)) {
            if !out.iter().any(|seen| seen.name == o.name) {
                out.push(o);
            }
        }
        out
    }

    /// The Simple page's settings: the curated ones, or rclone's basic options.
    fn simple<'p>(&self, p: &'p Provider) -> Vec<(&'p ProviderOption, Option<&'static Field>)> {
        let options = self.options(p);
        match simple_fields(&p.name) {
            Some(fields) => fields.iter().filter_map(|fld| options.iter().find(|o| o.name == fld.option).map(|o| (*o, Some(fld)))).collect(),
            None => options.into_iter().filter(|o| !o.advanced).map(|o| (o, None)).collect(),
        }
    }

    fn advanced<'p>(&self, p: &'p Provider) -> Vec<&'p ProviderOption> {
        let simple: Vec<&str> = self.simple(p).iter().map(|(o, _)| o.name.as_str()).collect();
        self.options(p).into_iter().filter(|o| !simple.contains(&o.name.as_str()) && !self.set_by_service(o)).collect()
    }

    /// Whether the service picker sets option `o` (an S3 connection's provider), so no page shows it. Its value is
    /// still saved with the others.
    fn set_by_service(&self, o: &ProviderOption) -> bool {
        self.kind == "s3" && o.name == "provider"
    }

    /// Where the connection goes, as a URL, for the back ends that have one.
    fn preview(&self) -> Option<String> {
        let v = |o| self.value(o);
        let server = |scheme: &str| {
            let host = v("host");
            (!host.is_empty()).then(|| {
                let user = if v("user").is_empty() { String::new() } else { format!("{}@", v("user")) };
                let port = if v("port").is_empty() { String::new() } else { format!(":{}", v("port")) };
                format!("{scheme}://{user}{host}{port}")
            })
        };
        match self.kind.as_str() {
            "sftp" => server("sftp"),
            "ftp" => server(if v("tls") == "true" || v("explicit_tls") == "true" { "ftps" } else { "ftp" }),
            "smb" => server("smb"),
            "webdav" | "http" => (!v("url").is_empty()).then(|| v("url").to_string()),
            "swift" => (!v("auth").is_empty()).then(|| v("auth").to_string()),
            "b2" => Some(with_scheme(if v("endpoint").is_empty() { "api.backblazeb2.com" } else { v("endpoint") })),
            "azureblob" => (!v("account").is_empty()).then(|| format!("https://{}.blob.core.windows.net", v("account"))),
            "s3" if !v("endpoint").is_empty() => Some(with_scheme(v("endpoint"))),
            "s3" if v("provider") == "AWS" => Some(format!("https://s3.{}.amazonaws.com", if v("region").is_empty() { "us-east-1" } else { v("region") })),
            _ => None,
        }
    }

    /// The name used when none is given: the server's, else the service's; unique.
    fn suggested_name(&self) -> String {
        let base = match self.kind.as_str() {
            "s3" if !self.value("provider").is_empty() => self.value("provider").to_lowercase(),
            "azureblob" if !self.value("account").is_empty() => self.value("account").to_string(),
            "b2" | "s3" | "azureblob" => self.kind.clone(),
            _ => self.preview().map_or_else(|| self.kind.clone(), |url| host_of(&url).to_string()),
        };
        let base: String = base.chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
        let base = if base.is_empty() { "remote".to_string() } else { base };
        let mut name = base.clone();
        let mut n = 2;
        while self.taken.contains(&name) {
            name = format!("{base}-{n}");
            n += 1;
        }
        name
    }

    /// One setting's row: a checkbox, a list of choices, or a text field, with the option's first help line.
    fn field(&mut self, ui: &mut Ui, o: &ProviderOption, fld: Option<&Field>, size: egui::Vec2) {
        let editing = self.editing.is_some();
        let key = self.key(&o.name);
        let prefill = fld.map(|f| f.prefill).filter(|p| !p.is_empty());
        let bool_option = is_bool(o);
        let provider = self.value("provider").to_string();
        let kind = self.kind.clone();
        let examples = o.examples_for(&provider);
        let value = self.values.entry(key).or_insert_with(|| match prefill {
            Some(p) => p.to_string(),
            None if fld.is_some() || bool_option => o.default_str.clone(),
            None => String::new(),
        });
        // rclone's own label and help, translated where the catalogs have them (`i18n/rclone/`); hovering the help shows
        // the option's rclone name, and its English help when translated, to look it up in rclone's documentation.
        let title = fld.map_or_else(|| crate::i18n::tr_plain(&pretty(&o.name)), |f| tr(f.label));
        let english = o.help.lines().next().unwrap_or("");
        let help = crate::i18n::tr_plain(english);
        let about = if help == english { o.name.clone() } else { format!("{}\n{english}", o.name) };
        let show_help = |ui: &mut Ui, help: String| {
            if !help.is_empty() {
                Text::new(help).shade(Shade::Faint).show(ui).on_hover_text(about.clone());
            }
        };
        if bool_option {
            row(ui, "", |ui| {
                let mut on = value == "true";
                Checkbox::new(Bind::bound(&mut on)).label(title.clone()).show(ui);
                *value = on.to_string();
                show_help(ui, help);
            });
            return;
        }
        let label = if o.required && o.default_str.is_empty() { format!("{title} *") } else { title.clone() };
        if fld.is_some_and(|f| f.pick) && !examples.is_empty() {
            let choices: Vec<Choice<String>> = examples
                .iter()
                .map(|e| {
                    // The whole help line is searched and shown on hover, where the label leaves it out.
                    let help = e.help.lines().next().unwrap_or("").trim();
                    Choice::new(e.value.clone(), example_label(e)).keywords(help.to_string()).description(help.to_string())
                })
                .collect();
            row(ui, &label, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                // A long list (S3's providers, regions) gets a search field.
                let select = Select::new(title.clone(), Bind::bound(value), &choices);
                let select = if choices.len() > 12 { select.searchable() } else { select };
                select.show_at(ui, rect);
            });
            return;
        }
        row(ui, &label, |ui| {
            let mut field = TextField::new(title.clone(), Bind::bound(value)).width_chars(FIELD_CHARS);
            if o.is_password || crate::secrets::is_secret(o) {
                field = field.masked();
                // Editing, an empty secret keeps the stored one: say so, so it is changed only when typed anew.
                if editing {
                    field = field.placeholder(tr("(unchanged)"));
                }
            } else if let Some(h) = hint(&kind, &provider, &o.name) {
                field = field.placeholder(h);
            } else if !o.default_str.is_empty() {
                field = field.placeholder(o.default_str.clone());
            } else if let Some(e) = examples.iter().find(|e| !e.value.is_empty()) {
                field = field.placeholder(e.value.clone());
            }
            field.show(ui);
            show_help(ui, help);
        });
    }

    fn show(&mut self, ui: &mut Ui, providers: &[Provider]) -> Option<Option<Action>> {
        let choices = service_choices(providers);
        let provider = providers.iter().find(|p| p.name == self.kind);
        if let Some(p) = provider {
            self.prefill_provider(p);
        }
        let mut open = true;
        let editing = self.editing.is_some();
        let accept = if editing { "Save" } else { "Connect" };
        let buttons = [FooterButton::new(tr(accept), DialogRole::Accept).stays_open(true), FooterButton::new(tr("Cancel"), DialogRole::Cancel)];
        let title = if editing { tr("Edit Connection") } else { tr("New Connection") };
        let shown = Dialog::new(title).opened(Bind::bound(&mut open)).close_on_enter(true).buttons(buttons).show(ui, |ui, _| {
            ui.set_width(FORM_WIDTH + LABEL_WIDTH + 24.0);
            if providers.is_empty() {
                Text::new(tr("Loading the list of services from rclone…")).show(ui);
                return;
            }
            // Fields are `FIELD_CHARS` wide; selects are put in exactly the size the Name field came out at.
            let mut size = egui::vec2(FORM_WIDTH, FIELD_HEIGHT);
            let suggested = self.suggested_name();
            if editing {
                // A connection keeps its name and its service; New Connection makes another.
                value_row(ui, "Name", self.name.clone());
                let s3 = (self.kind == "s3").then(|| self.value("provider"));
                let service = crate::connections::service_label(&self.kind, s3, provider);
                value_row(ui, "Service", service);
            } else {
                row(ui, "Name", |ui| {
                    let shown = TextField::new(tr("Name"), Bind::bound(&mut self.name)).placeholder(suggested).width_chars(FIELD_CHARS).show(ui);
                    size = shown.response.rect.size();
                });
            }
            if !editing {
            row(ui, "Service", |ui| {
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let mut service = self.service();
                let choices: Vec<Choice<String>> = choices.iter().map(|c| if c.value().is_some() { with_logo(ui.ctx(), c) } else { c.clone() }).collect();
                Select::new(tr("Service"), Bind::bound(&mut service), &choices)
                    .searchable()
                    .search_label(tr("Search services"))
                    .no_matches(tr("No service matches"))
                    .show_at(ui, rect);
                if service != self.service() {
                    self.set_service(&service);
                }
            });
            }
            let Some(p) = provider else { return };
            let tabs = [(Page::Simple, tr("Simple")), (Page::Advanced, tr("Advanced"))];
            let source = keyed(&tabs[..], |t: &(Page, String)| t.0).with_text(|t| Cow::Borrowed(t.1.as_str()));
            // The tabs start where the fields do.
            let out = ui
                .horizontal(|ui| {
                    ui.add_space(LABEL_WIDTH + 12.0 - ui.spacing().item_spacing.x);
                    TabStrip::new(tr("Settings")).kind(TabKind::Text).shown(self.page).natural_height(true).show_items(ui, &source, &mut |key, _| {
                        Tab::new(tr(if *key == Page::Simple { "Simple" } else { "Advanced" }))
                    })
                })
                .inner;
            for event in out.response.events {
                if let CollectionEvent::Selection { change: SelectionChange::Set(keys), .. } = event
                    && let Some(k) = keys.last()
                {
                    self.page = *k;
                }
            }
            ui.add_space(8.0);
            // The toolkit's scrolling body, at most half the window tall: a bare egui::ScrollArea registers its id on
            // each of the dialog's measuring sweeps, which egui's debug build flags as an ID clash.
            let most = ui.ctx().content_rect().height() * 0.5;
            Stack::new().room_height(most).show(ui, |ui, _| Stack::new().scroll(gui::ui::contract::Scroll::vertical()).show(ui, |ui, _| {
                match self.page {
                    Page::Simple => {
                        let simple = self.simple(p);
                        if simple.is_empty() {
                            let text = if BROWSER_SIGN_IN.contains(&p.name.as_str()) {
                                "This service signs in through your web browser: press Connect, then sign in and allow access in the page that opens."
                            } else if OAUTH.contains(&p.name.as_str()) {
                                "This service signs in through a web browser: press Connect. If that fails, run “rclone config” in a terminal once; the connection then shows up here."
                            } else {
                                "Nothing to set up: press Connect."
                            };
                            row(ui, "", |ui| {
                                Text::new(tr(text)).tone(Tone::Info).show(ui);
                            });
                        }
                        for (o, fld) in simple {
                            self.field(ui, o, fld, size);
                        }
                        if BUCKETED.contains(&self.kind.as_str()) {
                            row(ui, &tr("Bucket"), |ui| {
                                TextField::new(tr("Bucket"), Bind::bound(&mut self.bucket)).width_chars(FIELD_CHARS).placeholder("my-bucket").show(ui);
                                Text::new(tr("Optional: the bucket this connection opens in. Needed for a key that may use one bucket but not list them all."))
                                    .shade(Shade::Faint)
                                    .show(ui);
                            });
                        }
                        if !editing && self.kind == "filen" {
                            row(ui, &tr("2FA code"), |ui| {
                                TextField::new(tr("2FA code"), Bind::bound(&mut self.two_factor)).width_chars(FIELD_CHARS).placeholder("123456").show(ui);
                                Text::new(tr("Only if two-factor authentication is on. Connect signs in to Filen once to get the API key rclone needs.")).shade(Shade::Faint).show(ui);
                            });
                        }
                        if let Some(url) = self.preview() {
                            row(ui, "URL", |ui| {
                                ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    ui.set_min_size(size);
                                    // The toolkit's text, not an egui label: the dialog measures its body in passes, and a
                                    // selectable egui label would register its id in each ("Second use of widget ID").
                                    Text::new(url).role(gui::theme::TypeRole::Mono).shade(Shade::Muted).elide(gui::ui::display::Elide::End).show(ui);
                                });
                            });
                        }
                    }
                    Page::Advanced => {
                        let advanced = self.advanced(p);
                        if advanced.is_empty() {
                            row(ui, "", |ui| {
                                Text::new(tr("This service has no other settings.")).show(ui);
                            });
                        }
                        for o in advanced {
                            self.field(ui, o, None, size);
                        }
                    }
                }
            }));
            ui.separator();
            if p.options.iter().any(crate::secrets::is_secret) {
                row(ui, "", |ui| {
                    Checkbox::new(Bind::bound(&mut self.save_password)).label(tr("Save password in the system keyring")).show(ui);
                    let note = if self.save_password {
                        "Passwords and keys are stored in the system keyring."
                    } else {
                        "Passwords and keys are kept for this session only and asked again next time."
                    };
                    Text::new(tr(note)).shade(Shade::Faint).show(ui);
                });
            }
            if let Some(e) = &self.error {
                row(ui, "", |ui| {
                    Text::new(tr(e)).tone(Tone::Bad).show(ui);
                });
            }
        });
        match shown.output.picked {
            Some(0) => match self.validate(provider) {
                Ok(action) => Some(Some(action)),
                Err(e) => {
                    self.error = Some(e);
                    None
                }
            },
            Some(_) => Some(None),
            None => shown.output.closed.map(|_| None),
        }
    }

    fn validate(&self, provider: Option<&Provider>) -> Result<Action, String> {
        let typed = self.name.trim();
        let name = if typed.is_empty() { self.suggested_name() } else { typed.to_string() };
        let editing = self.editing.is_some();
        if !name.chars().all(|c| c.is_alphanumeric() || "-_. @".contains(c)) || name.starts_with('-') {
            return Err("Give the connection a name of letters, digits, “-”, “_” or “.”.".into());
        }
        if !editing && self.taken.contains(&name) {
            return Err(format!("A connection named “{name}” already exists."));
        }
        let p = provider.ok_or("Pick a service.")?;
        let simple = self.simple(p);
        let mut parameters = Map::new();
        let mut secrets = Vec::new();
        for o in self.options(p) {
            let fld = simple.iter().find(|(s, _)| s.name == o.name).and_then(|(_, f)| *f);
            let mut v = self.value(&o.name).to_string();
            if let Some(fld) = fld.filter(|f| f.server) {
                let host = host_of(&v);
                v = if host.is_empty() || host == fld.prefill { String::new() } else { with_scheme(&v) };
            }
            if v.is_empty() {
                // Filen's API key is fetched by signing in when it is left empty.
                let fetched = p.name == "filen" && o.name == "api_key";
                // Editing, an empty secret keeps the stored one; an emptied setting is cleared.
                let kept = editing && crate::secrets::is_secret(o);
                if editing && !kept && self.original.contains_key(&o.name) {
                    parameters.insert(o.name.clone(), Value::String(String::new()));
                }
                if o.required && o.default_str.is_empty() && !fetched && !kept {
                    let label = fld.map_or_else(|| pretty(&o.name), |f| f.label.to_string());
                    return Err(format!("“{label}” is required."));
                }
                continue;
            }
            if v == o.default_str {
                // Back to the default: an edited connection's own value goes from rclone.conf.
                if editing && self.original.get(&o.name).is_some_and(|was| *was != v) {
                    parameters.insert(o.name.clone(), Value::String(String::new()));
                }
                continue;
            }
            if crate::secrets::is_secret(o) {
                secrets.push(Secret { key: o.name.clone(), value: v, password: o.is_password });
            } else {
                parameters.insert(o.name.clone(), Value::String(v));
            }
        }
        if editing {
            let start = BUCKETED.contains(&p.name.as_str()).then(|| self.bucket.trim().trim_matches('/').to_string());
            return Ok(Action::UpdateRemote { name, parameters, secrets, save: self.save_password, start });
        }
        let two_factor = (p.name == "filen").then(|| self.two_factor.trim().to_string()).filter(|c| !c.is_empty());
        let start = BUCKETED.contains(&p.name.as_str()).then(|| self.bucket.trim().trim_matches('/').to_string()).filter(|b| !b.is_empty());
        Ok(Action::CreateRemote { name, kind: p.name.clone(), parameters, secrets, save: self.save_password, two_factor, start })
    }

    /// The connection being edited, when this is the edit form.
    pub fn editing(&self) -> Option<&str> {
        self.editing.as_deref()
    }

    pub fn failed(&mut self, error: String) {
        self.error = Some(error);
    }
}

/// `us-east-1 · US East (N. Virginia)`: an example's value and the first line of its help, or the value alone when
/// the two would not fit whole (the help is then searched and shown on hover, never cut short with `…`).
fn example_label(e: &OptionExample) -> String {
    let help = e.help.lines().next().unwrap_or("").trim();
    match (e.value.is_empty(), help.is_empty()) {
        (true, _) => help.to_string(),
        (false, true) => e.value.clone(),
        (false, false) if help.eq_ignore_ascii_case(&e.value) => e.value.clone(),
        (false, false) => {
            let both = format!("{} · {help}", e.value);
            if both.chars().count() > 46 { e.value.clone() } else { both }
        }
    }
}

/// Asks for the passwords of a connection whose passwords are not in rclone.conf.
pub struct Unlock {
    pub remote: String,
    /// Option, whether rclone obscures it, the value typed.
    fields: Vec<(String, bool, String)>,
    save: bool,
}

impl Unlock {
    pub fn new(remote: String, keys: impl IntoIterator<Item = (String, bool)>, save: bool) -> Self {
        Self { remote, fields: keys.into_iter().map(|(k, p)| (k, p, String::new())).collect(), save }
    }

    fn show(&mut self, ui: &mut Ui) -> Option<Option<Action>> {
        let mut open = true;
        let buttons = [FooterButton::new(tr("Connect"), DialogRole::Accept), FooterButton::new(tr("Cancel"), DialogRole::Cancel)];
        let shown = Dialog::new(tr("Password Needed")).opened(Bind::bound(&mut open)).close_on_enter(true).buttons(buttons).show(ui, |ui, _| {
            ui.set_width(FORM_WIDTH + LABEL_WIDTH + 24.0);
            row(ui, "", |ui| {
                Text::new(tr(&format!("Enter the credentials for “{}”.", self.remote))).show(ui);
            });
            for (key, _, value) in &mut self.fields {
                let title = pretty(key);
                row(ui, &title, |ui| {
                    TextField::new(title.clone(), Bind::bound(value)).masked().width_chars(FIELD_CHARS).show(ui);
                });
            }
            row(ui, "", |ui| {
                Checkbox::new(Bind::bound(&mut self.save)).label(tr("Save in the system keyring")).show(ui);
            });
        });
        match shown.output.picked {
            Some(0) => {
                let secrets = self.fields.iter().map(|(key, password, value)| Secret { key: key.clone(), value: value.clone(), password: *password }).collect();
                Some(Some(Action::Unlock { remote: self.remote.clone(), secrets, save: self.save }))
            }
            Some(_) => Some(None),
            None => shown.output.closed.map(|_| None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Editing an S3 connection shows its bucket, and Save gives the bucket as typed (empty: none); other kinds have
    /// none to give.
    #[test]
    fn editing_keeps_the_bucket() {
        let s3: Provider = serde_json::from_value(serde_json::json!({ "Name": "s3", "Options": [{ "Name": "provider" }, { "Name": "endpoint" }] })).unwrap();
        let mut config = Map::new();
        for (k, v) in [("type", "s3"), ("provider", "Cloudflare"), ("endpoint", "https://x.r2.cloudflarestorage.com")] {
            config.insert(k.into(), Value::String(v.into()));
        }
        let mut c = Connect::edit("cloudflare", &config, Some(&s3), true, Some("2soul"));
        assert_eq!(c.bucket, "2soul");
        let Ok(Action::UpdateRemote { start, .. }) = c.validate(Some(&s3)) else { panic!("an update") };
        assert_eq!(start.as_deref(), Some("2soul"));
        c.bucket = " /photos/ ".into();
        let Ok(Action::UpdateRemote { start, .. }) = c.validate(Some(&s3)) else { panic!("an update") };
        assert_eq!(start.as_deref(), Some("photos"), "trimmed of spaces and slashes");
        c.bucket.clear();
        let Ok(Action::UpdateRemote { start, .. }) = c.validate(Some(&s3)) else { panic!("an update") };
        assert_eq!(start.as_deref(), Some(""), "cleared");
        let sftp: Provider = serde_json::from_value(serde_json::json!({ "Name": "sftp", "Options": [{ "Name": "host" }] })).unwrap();
        let mut box_config = Map::new();
        box_config.insert("type".into(), Value::String("sftp".into()));
        box_config.insert("host".into(), Value::String("h".into()));
        let Ok(Action::UpdateRemote { start, .. }) = Connect::edit("nas", &box_config, Some(&sftp), true, None).validate(Some(&sftp)) else { panic!() };
        assert_eq!(start, None, "no bucket for SFTP");
    }

    /// New Connection offers storage, not the helper back ends, nor S3 providers it leaves out.
    #[test]
    fn the_service_list_leaves_out_helpers() {
        let providers: Vec<Provider> = serde_json::from_value(serde_json::json!([
            { "Name": "box", "Description": "Box" },
            { "Name": "hasher", "Description": "Better checksums for other remotes" },
            { "Name": "cache", "Description": "Cache a remote" },
            { "Name": "crypt", "Description": "Encrypt/Decrypt a remote" },
            { "Name": "s3", "Description": "S3", "Options": [{ "Name": "provider", "Examples": [
                { "Value": "Autonomys", "Help": "Autonomys Auto Drive" },
                { "Value": "Cloudflare", "Help": "Cloudflare R2 Storage" },
            ] }] },
        ]))
        .unwrap();
        let keys: Vec<String> = service_choices(&providers).iter().filter_map(|c| c.value().cloned()).collect();
        assert!(keys.contains(&"box".to_string()) && keys.contains(&"crypt".to_string()) && keys.contains(&"s3:Cloudflare".to_string()), "{keys:?}");
        assert!(!keys.iter().any(|k| k == "hasher" || k == "cache" || k == "s3:Autonomys"), "{keys:?}");
    }

    /// Editing a connection: its settings are filled in, its secrets are not; Save clears an emptied setting, keeps an
    /// empty secret, and keeps the name though another connection has it.
    #[test]
    fn editing_a_connection() {
        let sftp: Provider = serde_json::from_value(serde_json::json!({
            "Name": "sftp",
            "Options": [
                { "Name": "host", "Required": true },
                { "Name": "user" },
                { "Name": "port", "DefaultStr": "22" },
                { "Name": "pass", "IsPassword": true },
            ],
        }))
        .unwrap();
        let mut config = Map::new();
        for (k, v) in [("type", "sftp"), ("host", "example.org"), ("user", "me"), ("port", "2222"), ("pass", "obscured")] {
            config.insert(k.into(), Value::String(v.into()));
        }
        let mut c = Connect::edit("box", &config, Some(&sftp), true, None);
        assert_eq!((c.kind.as_str(), c.value("host"), c.value("user"), c.value("port")), ("sftp", "example.org", "me", "2222"));
        assert_eq!(c.value("pass"), "", "a secret is not shown");
        c.taken = vec!["box".into()];
        c.values.insert(c.key("user"), String::new());
        c.values.insert(c.key("port"), "22".into());
        let Ok(Action::UpdateRemote { name, parameters, secrets, .. }) = c.validate(Some(&sftp)) else { panic!("an update") };
        assert_eq!(name, "box");
        assert_eq!(parameters.get("host"), Some(&Value::String("example.org".into())));
        assert_eq!(parameters.get("user"), Some(&Value::String(String::new())), "emptied: cleared");
        assert_eq!(parameters.get("port"), Some(&Value::String(String::new())), "back to the default: cleared");
        assert!(!parameters.contains_key("pass") && secrets.is_empty(), "an empty secret keeps the stored one");
        c.values.insert(c.key("pass"), "new".into());
        let Ok(Action::UpdateRemote { secrets, .. }) = c.validate(Some(&sftp)) else { panic!("an update") };
        assert_eq!(secrets.iter().map(|s| (s.key.as_str(), s.value.as_str())).collect::<Vec<_>>(), vec![("pass", "new")]);
    }

    /// The card's folder line, for the folder of a file in WSL, on a drive and on a connection.
    #[test]
    fn card_folder_reads_as_the_system_writes_paths() {
        let remote = Location::new("gdrive:", "photos/2024");
        assert_eq!(card_folder(&remote), "gdrive:photos/2024");
        if cfg!(windows) {
            let in_wsl = Location::local(std::path::Path::new(r"\\wsl.localhost\Ubuntu\var\www\sing")).join("New Archive.zip");
            assert_eq!(card_folder(&in_wsl.parent().unwrap()), r"\\wsl.localhost\Ubuntu\var\www\sing");
            let on_c = Location::local(std::path::Path::new(r"C:\Users\me")).join("notes.txt");
            assert_eq!(card_folder(&on_c.parent().unwrap()), r"C:\Users\me");
            assert_eq!(card_folder(&Location::new(r"C:\", "")), r"C:\");
        } else {
            assert_eq!(card_folder(&Location::local(std::path::Path::new("/home/me"))), "/home/me");
        }
    }

    /// Names are judged for every system: errors block, warnings and notes do not.
    #[test]
    fn checks_names_for_every_system() {
        let taken = vec!["notes.txt".to_string(), "Photos".to_string()];
        let check = |n: &str| check_name(n, &taken, None);
        assert!(check("").blocks());
        assert!(check("..").blocks());
        assert!(check("a/b").blocks());
        assert!(check(&"x".repeat(256)).blocks());
        assert!(check("notes.txt").blocks(), "a name taken");
        assert!(!check_name("notes.txt", &taken, Some("notes.txt")).blocks(), "its own name is not taken");
        // Windows' characters: refused on Windows, a warning elsewhere, naming the characters found.
        match check("what? <draft>") {
            NameCheck::Error(e) | NameCheck::Warn(e) => assert!(e.contains("? < >"), "{e}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(check("a:b").blocks(), cfg!(windows));
        assert!(matches!(check("report."), NameCheck::Warn(_)));
        assert!(matches!(check("CON.txt"), NameCheck::Warn(_)));
        assert!(matches!(check("com1"), NameCheck::Warn(_)));
        assert_eq!(check("COM0"), NameCheck::Fine);
        assert!(matches!(check("photos"), NameCheck::Warn(_)), "differs only in case");
        assert!(matches!(check("tab\there"), NameCheck::Warn(_)));
        assert!(matches!(check(".config"), NameCheck::Note(_)));
        assert_eq!(check("Holiday 2024.jpg"), NameCheck::Fine);
        // Renaming to another case of its own name is fine.
        assert_eq!(check_name("photos", &taken, Some("Photos")), NameCheck::Fine);
    }

    fn provider(json: serde_json::Value) -> Provider {
        serde_json::from_value(json).unwrap()
    }

    fn s3() -> Provider {
        provider(serde_json::json!({ "Name": "s3", "Description": "Amazon S3 Compliant Storage Providers", "Options": [
            { "Name": "provider", "Examples": [
                { "Value": "AWS", "Help": "Amazon Web Services (AWS) S3" },
                { "Value": "Cloudflare", "Help": "Cloudflare R2 Storage" },
                { "Value": "Wasabi", "Help": "Wasabi Object Storage" },
            ]},
            { "Name": "access_key_id" },
            { "Name": "secret_access_key" },
            { "Name": "region", "Provider": "AWS,Cloudflare", "Examples": [
                { "Value": "us-east-1", "Provider": "AWS" },
                { "Value": "eu-west-1", "Provider": "AWS" },
                { "Value": "auto", "Provider": "Cloudflare" },
            ]},
            { "Name": "endpoint" },
        ]}))
    }

    /// Names show whole, and the search finds a service by its other names and its rclone name.
    #[test]
    fn service_names_are_whole_and_searchable() {
        let list = [provider(serde_json::json!({ "Name": "drive", "Description": "Google Drive" })), s3()];
        for c in service_choices(&list).iter().filter(|c| c.value().is_some()) {
            assert!(!c.label().as_str().contains('…'), "{} is cut", c.label().as_str());
        }
        let words = |key: &str| service_choices(&list).into_iter().find(|c| c.value().map(String::as_str) == Some(key)).and_then(|c| c.keyword_text().map(|k| k.as_str().to_owned()));
        assert!(words("drive").is_some_and(|w| w.contains("gdrive") && w.contains("drive")));
        assert!(words("s3:Cloudflare").is_some_and(|w| w.contains("r2") && w.contains("Cloudflare R2 Storage") && w.contains("s3")));
        // Every short name fits the picker whole.
        for (_, name, _) in SERVICE_NAMES.iter().chain(S3_NAMES) {
            assert!(name.chars().count() <= 32, "{name} is long");
        }
    }

    #[test]
    fn services_are_grouped_and_alphabetical_with_s3_providers_by_name() {
        let list = [provider(serde_json::json!({ "Name": "sftp", "Description": "SSH/SFTP" })), s3(), b2(), provider(serde_json::json!({ "Name": "seafile", "Description": "seafile" }))];
        let labels: Vec<String> = service_choices(&list).iter().map(|c| c.label().as_str().to_string()).collect();
        assert_eq!(
            labels,
            [
                "Cloud drives",
                "Seafile",
                "S3-compatible storage",
                "Amazon S3",
                "Cloudflare R2",
                "Wasabi",
                "Object storage",
                "Backblaze B2",
                "Servers and protocols",
                "SFTP / SSH",
            ]
        );
    }

    /// The service picker sets an S3 connection's provider: no page shows it, and it is saved.
    #[test]
    fn the_s3_provider_comes_from_the_service() {
        let p = s3();
        let mut c = Connect::new(Vec::new());
        c.set_service("s3:Cloudflare");
        assert!(c.simple(&p).iter().all(|(o, _)| o.name != "provider"), "not on Simple");
        assert!(c.advanced(&p).iter().all(|o| o.name != "provider"), "not on Advanced");
        let Ok(Action::CreateRemote { parameters, .. }) = c.validate(Some(&p)) else { panic!("a connection") };
        assert_eq!(parameters.get("provider").and_then(Value::as_str), Some("Cloudflare"));
    }

    #[test]
    fn picking_an_s3_provider_fills_its_only_region() {
        let p = s3();
        let mut c = Connect::new(Vec::new());
        c.set_service("s3:Cloudflare");
        assert_eq!((c.kind.as_str(), c.service().as_str()), ("s3", "s3:Cloudflare"));
        c.prefill_provider(&p);
        assert_eq!(c.value("region"), "auto");
        // AWS has several regions: the one filled for Cloudflare goes.
        c.set_service("s3:AWS");
        c.prefill_provider(&p);
        assert_eq!(c.value("region"), "");
        // A region typed in stays when the provider changes.
        c.values.insert("s3.region".into(), "eu-west-1".into());
        c.set_service("s3:Cloudflare");
        c.prefill_provider(&p);
        assert_eq!(c.value("region"), "eu-west-1");
    }

    fn b2() -> Provider {
        provider(serde_json::json!({ "Name": "b2", "Options": [
            { "Name": "account", "Required": true },
            { "Name": "key", "Required": true, "Sensitive": true },
            { "Name": "endpoint", "Advanced": true },
            { "Name": "hard_delete", "DefaultStr": "false" },
        ]}))
    }

    fn create(c: &Connect, p: &Provider) -> (String, Map<String, Value>, Vec<Secret>) {
        match c.validate(Some(p)) {
            Ok(Action::CreateRemote { name, parameters, secrets, .. }) => (name, parameters, secrets),
            Ok(_) => panic!("not a new remote"),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn b2_keeps_its_own_server_and_the_key_out_of_the_config() {
        let p = b2();
        let mut c = Connect::new(vec!["b2".into()]);
        c.kind = "b2".into();
        assert!(c.validate(Some(&p)).is_err(), "key ID is required");
        for (k, v) in [("endpoint", "api.backblazeb2.com"), ("account", "id"), ("key", "s3cret"), ("hard_delete", "false")] {
            c.values.insert(format!("b2.{k}"), v.into());
        }
        let (name, parameters, secrets) = create(&c, &p);
        assert_eq!(name, "b2-2");
        assert_eq!(Value::Object(parameters), serde_json::json!({ "account": "id" }));
        assert_eq!(secrets, vec![Secret { key: "key".into(), value: "s3cret".into(), password: false }]);
        c.values.insert("b2.endpoint".into(), "b2.example.com".into());
        assert_eq!(create(&c, &p).1["endpoint"], "https://b2.example.com");
        assert_eq!(c.preview().as_deref(), Some("https://b2.example.com"));
    }

    #[test]
    fn sftp_url_and_name_come_from_the_server() {
        let p = provider(serde_json::json!({ "Name": "sftp", "Options": [
            { "Name": "host", "Required": true },
            { "Name": "user", "DefaultStr": "me" },
            { "Name": "port", "DefaultStr": "22" },
            { "Name": "pass", "IsPassword": true },
        ]}));
        let mut c = Connect::new(Vec::new());
        for (k, v) in [("host", "files.example.com"), ("user", "me"), ("port", "22"), ("pass", "pw")] {
            c.values.insert(format!("sftp.{k}"), v.into());
        }
        assert_eq!(c.preview().as_deref(), Some("sftp://me@files.example.com:22"));
        let (name, parameters, secrets) = create(&c, &p);
        assert_eq!(name, "files.example.com");
        assert_eq!(Value::Object(parameters), serde_json::json!({ "host": "files.example.com" }));
        assert_eq!(secrets, vec![Secret { key: "pass".into(), value: "pw".into(), password: true }]);
    }

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://u@h.example:8080/x"), "h.example");
        assert_eq!(host_of("h.example"), "h.example");
    }
}
