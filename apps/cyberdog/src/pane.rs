//! One side of the window: a strip of tabs (the local disks first, then one per connection), and for the shown tab
//! a drive picker, a path bar and the table of the folder's entries.

use crate::dnd::{self, FileDrag};
use crate::i18n::{count, tr};
use crate::drives::{self, Drive};
use crate::icons::FileIcons;
use crate::model::{self, FileEntry, PARENT, SortBy};
use gui::behavior::{ColumnKey, ColumnWidth, CopyKeys, IconId, Selection, keyed};
use gui::ui::contract::{Props as _, CollectionEvent, ColumnEvent, ColumnLayout, ColumnSort, ColumnSpec, DropKind, DropPlace, Entry as Choice, ListDrag, ShowCollection as _};
use gui::keymap::{Chord, Key, Mods};
use gui::ui::list::ListRow;
use gui::ui::runtime::drag::OsFiles;
use gui::ui::runtime::keys;
use gui::ui::pickers::Select;
use gui::ui::primitives::IconSpec;
use gui::ui::table::Table;
use gui::ui::tabs::{DocumentTab, DocumentTabs, DocumentTabsEvent};
use cyberdog_rclone::{Location, Remote};
use skeleton_ui::prelude::*;
use std::collections::HashSet;
use std::sync::Arc;

const NAME: ColumnKey = ColumnKey::new("name");
const KIND: ColumnKey = ColumnKey::new("kind");
const SIZE: ColumnKey = ColumnKey::new("size");
const MODIFIED: ColumnKey = ColumnKey::new("modified");
/// What the path bar shows during a search, before the words searched for; typed there, it runs a search.
const SEARCH_PREFIX: &str = "search:";

const PERMISSIONS: ColumnKey = ColumnKey::new("permissions");
const OWNER: ColumnKey = ColumnKey::new("owner");

/// The file table's columns as they first show: Permissions and Owner hidden until picked in the header's menu.
pub fn default_columns() -> ColumnLayout {
    ColumnLayout { hidden: vec![PERMISSIONS, OWNER], ..ColumnLayout::default() }
}
/// A search's finds: the folder each one is in, under the folder searched.
const FOLDER: ColumnKey = ColumnKey::new("folder");

/// How long a listing runs before the table says "Loading…", and how long the note takes to fade in.
const LOADING_NOTE_AFTER: std::time::Duration = std::time::Duration::from_millis(100);
const LOADING_NOTE_FADE: f32 = 0.15;

/// The value of the tab strip's connection picker that opens the New Connection dialog.
pub const NEW_CONNECTION: &str = "+new";

#[derive(Clone, Debug, PartialEq)]
pub enum Listing {
    Loading,
    Ready,
    Failed(String),
}

pub struct Pane {
    /// Identifies the tab in listings that come back after it moved or closed.
    pub id: u64,
    pub at: Location,
    /// Every entry of the folder, unsorted.
    all: Vec<FileEntry>,
    /// What the table shows: sorted, hidden files filtered, `..` first.
    pub shown: Vec<FileEntry>,
    /// The names of the folders among `shown`, which a row drag carries off the UI thread's borrow.
    dirs: Arc<HashSet<String>>,
    pub selection: Selection<String>,
    pub sort: SortBy,
    pub descending: bool,
    /// The file table's column order, widths and hidden columns, as the user arranged them.
    pub columns: ColumnLayout,
    pub listing: Listing,
    /// Bumped by each navigation so a slow, stale listing is dropped.
    pub generation: u64,
    path_text: String,
    /// The crumbs over the files, and the text field they turn into.
    pub address: crate::address::AddressBar,
    drive: String,
    /// The bucket the bucket picker shows, on a connection whose top level is its buckets; empty for all of them.
    bucket: String,
    /// The tab is on such a connection: the bucket is picked beside the path bar, which holds the path inside it.
    bucketed: bool,
    /// The row to scroll to and select once the listing arrives (the folder we came up from).
    reveal: Option<String>,
    /// The row to scroll into view in the next frame.
    scroll_to: Option<String>,
    /// When the listing running started: "Loading…" shows only for a slow one.
    loading_since: std::time::Instant,
    /// The pane moved to another folder: once the listing arrives, the cursor goes to the folder it remembers there,
    /// else onto `..` with nothing selected.
    moved: bool,
    /// For each folder the pane went into another from, the one it went into: going back up highlights it again, at
    /// every level of the way taken.
    history: std::collections::HashMap<Location, String>,
    /// The frame in which the pane last asked to go elsewhere: a later pass of the same frame, which sees the same
    /// Enter or Backspace again, does not go a second time.
    navigated_at: Option<u64>,
    /// An item just made or renamed here: the first listing that holds it selects it.
    made: Option<String>,
    /// Where to go when the place just entered cannot be listed; cleared once a listing succeeds.
    pub fallback: Option<Fallback>,
    /// A listing of this tab was asked for. A tab not yet shown waits: its connection is reached when it is.
    pub listed: bool,
    /// Archives open as folders on Enter or a double click (the app's setting, given each frame).
    pub open_archives: bool,
    /// The frame in which the pane last opened a file in its app.
    opened_at: Option<u64>,
    /// The file table's widget id, known after its first frame: the pane's keys only act while it has focus.
    table_id: Option<egui::Id>,
    /// Give the table keyboard focus in the next frame.
    focus_table: bool,
    /// The search whose finds the pane shows in place of its folder's items, named by their paths under it.
    search: Option<String>,
    /// The search box's text.
    search_text: String,
    /// Set to stop the search running (a local one checks it between folders).
    search_stop: Arc<std::sync::atomic::AtomicBool>,
    /// Give the search box keyboard focus in the next frame.
    focus_search: bool,
}

/// A side of the window, for the arrow keys that switch panes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// What the user did to a pane this frame.
#[derive(Default)]
pub struct PaneOutput {
    pub navigate: Option<Location>,
    /// Home pressed: the home folder, or the connection's start.
    pub home: bool,
    /// Any click or key in the pane: it becomes the active one.
    pub touched: bool,
    pub delete: bool,
    /// A column header was clicked: the rows were sorted again.
    pub sorted: bool,
    /// Left or Right pressed in the table: make that pane the active one.
    pub switch: Option<Side>,
    /// Files dropped on a folder row or `..`.
    pub drops: Vec<dnd::Drop>,
    /// A file double-clicked or entered with Enter: open it in the system's app for it.
    pub open: Option<Location>,
    /// Open With in the right-click menu: the file and how to open it.
    pub open_with: Option<(Location, OpenWith)>,
    /// New Archive (`false`) or Add to Archive (`true`) picked in the right-click menu, with the extension of the
    /// format picked.
    pub archive: Option<ArchivePick>,
    /// The address bar's refresh: list the folder again.
    pub refresh: bool,
    /// Search the folder for this text; empty: the search ended, list the folder again.
    pub search: Option<String>,
    /// Places whose folders the address bar's menus need listed.
    pub list_folders: Vec<Location>,
}

/// New Archive (`false`) or Add to Archive (`true`), and the extension of the format picked.
pub type ArchivePick = (bool, &'static str);

/// How Open With opens a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenWith {
    /// In the app of this desktop file id.
    App(String),
    /// Through the system's own chooser (Windows).
    Chooser,
}

impl Pane {
    /// Selects every entry except `..`.
    pub fn select_all(&mut self) {
        let items: Vec<String> = self.shown.iter().filter(|e| e.name != PARENT).map(|e| e.name.clone()).collect();
        let lead = items.first().cloned();
        self.selection = Selection::new(items, lead.clone(), lead);
    }

    /// Moves keyboard focus to the file table in the next frame.
    pub fn focus(&mut self) {
        self.focus_table = true;
    }

    /// Selects `name` alone and scrolls it into view.
    /// Puts the cursor on the first item after `..`, or on `..` in an empty folder.
    pub fn select_first(&mut self) {
        let first = self.shown.iter().find(|e| !e.is_parent()).or_else(|| self.shown.first()).map(|e| e.name.clone());
        if let Some(name) = first {
            self.highlight(name);
        }
    }

    /// Nothing selected, the cursor on `..` (in a folder that has one).
    fn cursor_on_parent(&mut self) {
        let parent = self.shown.first().filter(|e| e.is_parent()).map(|e| e.name.clone());
        self.scroll_to = parent.clone();
        self.selection = Selection::new(Vec::new(), parent.clone(), parent);
    }

    /// [`select_first`](Self::select_first) when the pane has no cursor at all: a pane the arrow keys switch to has one.
    pub fn select_first_if_none(&mut self) {
        // A pane whose cursor is on `..` keeps it: Down picks the first item from there. Only a pane with no cursor at
        // all (a folder at the root of its drive, which has no `..`) gets its first item selected.
        if self.selection.items.is_empty() && self.selection.lead.is_none() {
            self.select_first();
        }
    }

    fn highlight(&mut self, name: String) {
        self.scroll_to = Some(name.clone());
        self.selection = Selection::single(name);
    }

    /// The table's own keys, claimed from the runtime so the table never sees them: Backspace goes up a folder, Delete
    /// deletes, Left and Right switch panes. Up and Down are the table's: a listed folder always has a cursor (`set_entries`).
    fn keys(&mut self, ui: &Ui, out: &mut PaneOutput) {
        let Some(table) = self.table_id else { return };
        let ctx = ui.ctx();
        let pressed = |key| keys::take_claimed(ctx, table, Chord { mods: Mods::NONE, key });
        // One navigation a frame: a frame's later passes see its keys again, and the table already lists the new folder.
        let navigated = self.navigated_at == Some(ctx.cumulative_frame_nr());
        let back = pressed(Key::Backspace);
        if back && self.search.is_some() {
            out.touched = true;
            out.search = Some(String::new());
        } else if back && !navigated {
            out.touched = true;
            out.navigate = self.at.parent();
        }
        // Delete asks to delete the picked items. Not with Backspace in the same press: a keyboard with one delete key
        // (a Mac laptop's) reads it as both, and there it goes up a folder.
        if !back && pressed(Key::Delete) {
            out.touched = true;
            out.delete = true;
        }
        if pressed(Key::Left) {
            out.switch = Some(Side::Left);
        }
        if pressed(Key::Right) {
            out.switch = Some(Side::Right);
        }
    }

    /// The right-click menu of the table: for the row clicked (and the rows picked with it), or for the folder when
    /// the click was on empty space or `..`. Its rows run the app's commands, on the pane the click made active.
    fn context_menu(&self, ui: &mut Ui, table: &egui::Response, row: Option<&str>) -> (Option<(Location, OpenWith)>, Option<ArchivePick>) {
        use gui::ui::display::Divider;
        use gui::ui::menu::{Menu, MenuItem};
        let item = |ui: &mut Ui, id: &'static str| {
            MenuItem::command(CommandRef::new(id)).show(ui);
        };
        let entry = row.filter(|r| *r != PARENT).and_then(|r| self.entry(r));
        let local = self.at.is_local();
        let mut open_with = None;
        let mut archive = None;
        // New Archive or Add to Archive, then a format: not inside an archive, where none can be made.
        let formats = |ui: &mut Ui, add: bool, archive: &mut Option<ArchivePick>| {
            if self.at.is_archive() {
                return;
            }
            Menu::submenu_row(ui, tr(if add { "Add to Archive" } else { "New Archive" }), |ui, _| {
                for (label, ext) in crate::archive::WRITABLE {
                    if MenuItem::new(format!("{label}  ({ext})")).show(ui).ran {
                        *archive = Some((add, *ext));
                    }
                }
            });
        };
        Menu::context(tr("Files"), table).show(ui, |ui, _| match entry {
            Some(e) => {
                item(ui, crate::cmd::OPEN);
                if !e.is_dir && crate::openwith::LISTS {
                    // The apps for the file's type, the default first; the list is read once and kept.
                    Menu::submenu_row(ui, tr("Open With"), |ui, _| {
                        let apps = crate::openwith::apps_for(&e.name);
                        if apps.is_empty() {
                            MenuItem::new(tr("No apps for this kind of file")).enabled(false).show(ui);
                        }
                        for app in apps {
                            let label = if app.default { tr(&format!("{} (default)", app.name)) } else { app.name.clone() };
                            if MenuItem::new(label).show(ui).ran {
                                open_with = Some((self.at.join(&e.name), OpenWith::App(app.id)));
                            }
                        }
                    });
                }
                if !e.is_dir && crate::openwith::CHOOSER && MenuItem::new(tr("Open With…")).show(ui).ran {
                    open_with = Some((self.at.join(&e.name), OpenWith::Chooser));
                }
                if !e.is_dir && !self.at.is_archive() && crate::archive::kind_of(&e.name).is_some() {
                    item(ui, crate::cmd::EXTRACT_HERE);
                    item(ui, crate::cmd::EXTRACT_FOLDER);
                }
                if !e.is_dir {
                    item(ui, crate::cmd::PREVIEW);
                }
                formats(ui, true, &mut archive);
                Divider::horizontal().show(ui);
                item(ui, crate::cmd::COPY);
                item(ui, crate::cmd::MOVE);
                Divider::horizontal().show(ui);
                item(ui, crate::cmd::RENAME);
                item(ui, crate::cmd::DELETE);
                Divider::horizontal().show(ui);
                item(ui, crate::cmd::COPY_PATH);
                if local {
                    item(ui, crate::cmd::REVEAL);
                }
                Divider::horizontal().show(ui);
                item(ui, crate::cmd::PROPERTIES);
            }
            None => {
                item(ui, crate::cmd::MKDIR);
                item(ui, crate::cmd::NEW_FILE);
                formats(ui, false, &mut archive);
                item(ui, crate::cmd::REFRESH);
                item(ui, crate::cmd::SELECT_ALL);
                item(ui, crate::cmd::HIDDEN);
                Divider::horizontal().show(ui);
                if local {
                    item(ui, crate::cmd::REVEAL_FOLDER);
                }
                item(ui, crate::cmd::FOLDER_PROPERTIES);
            }
        });
        (open_with, archive)
    }

    /// "Loading…" where the first row would be, once a listing has run for [`LOADING_NOTE_AFTER`], fading in: a local
    /// folder, which lists within a frame or two, shows nothing at all, and nothing above the table ever moves.
    fn loading_note(&self, ui: &Ui, table: egui::Rect) {
        if self.listing != Listing::Loading || !self.shown.is_empty() {
            return;
        }
        let waited = self.loading_since.elapsed();
        let Some(shown_for) = waited.checked_sub(LOADING_NOTE_AFTER) else {
            ui.ctx().request_repaint_after(LOADING_NOTE_AFTER - waited);
            return;
        };
        let fade = (shown_for.as_secs_f32() / LOADING_NOTE_FADE).min(1.0);
        if fade < 1.0 {
            ui.ctx().request_repaint();
        }
        // Below the header row, inset as the rows' text is.
        let at = table.min + egui::vec2(8.0, 32.0);
        let color = crate::address::look(ui).faint.gamma_multiply(fade);
        let note = if self.search.is_some() { tr("Searching…") } else { tr("Loading…") };
        ui.painter().text(at, egui::Align2::LEFT_TOP, note, crate::address::look(ui).font, color);
    }

    /// "Nothing found" on a search's first row, in italics, where the finds would start.
    fn nothing_found(&self, ui: &Ui, table: egui::Rect) {
        if self.search.is_none() || self.listing != Listing::Ready || !self.shown.is_empty() {
            return;
        }
        let format = egui::TextFormat { font_id: crate::address::look(ui).font, color: crate::address::look(ui).faint, italics: true, ..Default::default() };
        let galley = ui.painter().layout_job(egui::text::LayoutJob::single_section(tr("Nothing found"), format));
        // Below the header row, inset as the rows' text is, as "Searching…" is.
        ui.painter().galley(table.min + egui::vec2(8.0, 32.0), galley, egui::Color32::PLACEHOLDER);
    }

    /// Claims the next frame's pane keys while the table is the focused component.
    fn claim_keys(&self, ctx: &egui::Context, table: egui::Id) {
        for key in [Key::Backspace, Key::Delete, Key::Left, Key::Right] {
            keys::claim(ctx, table, Chord { mods: Mods::NONE, key });
        }
    }

    pub fn new(id: u64, at: Location) -> Self {
        Self {
            id,
            path_text: at.shown(),
            address: crate::address::AddressBar::default(),
            at,
            all: Vec::new(),
            shown: Vec::new(),
            dirs: Arc::default(),
            selection: Selection::default(),
            sort: SortBy::Name,
            descending: false,
            columns: default_columns(),
            listing: Listing::Loading,
            generation: 0,
            drive: String::new(),
            bucket: String::new(),
            bucketed: false,
            reveal: None,
            scroll_to: None,
            loading_since: std::time::Instant::now(),
            // The first listing is a folder arrived at.
            moved: true,
            history: std::collections::HashMap::new(),
            navigated_at: None,
            made: None,
            fallback: None,
            listed: false,
            open_archives: true,
            opened_at: None,
            table_id: None,
            focus_table: false,
            search: None,
            search_text: String::new(),
            search_stop: Arc::default(),
            focus_search: false,
        }
    }

    /// Moves to `to` and starts a new listing; returns its generation.
    pub fn go(&mut self, to: Location) -> u64 {
        if to != self.at {
            // The way taken: a folder entered from here, and the child of `to` this folder lies in when going up.
            if let Some(child) = child_toward(&self.at, &to) {
                self.history.insert(self.at.clone(), child);
            }
            if let Some(child) = child_toward(&to, &self.at) {
                self.history.insert(to.clone(), child);
            }
            self.reveal = self.history.get(&to).cloned();
            // Back to here, on the same row, should `to` turn out not to list (a mistyped path, a folder gone).
            let lead = self.selection.lead.clone().filter(|l| l != PARENT);
            self.fallback = Some(Fallback::Back(self.at.clone(), lead));
            self.moved = true;
            self.selection = Selection::default();
            self.all.clear();
            self.shown.clear();
        }
        self.at = to;
        self.stop_search();
        self.search_text.clear();
        self.address.moved();
        self.path_text = self.path_shown();
        self.listing = Listing::Loading;
        self.loading_since = std::time::Instant::now();
        self.generation += 1;
        self.generation
    }

    /// The search the pane shows the finds of, if any.
    pub fn searching(&self) -> Option<&str> {
        self.search.as_deref()
    }

    /// Starts showing what a search for `query` under this folder finds; returns the listing's generation, and the
    /// flag that stops the search.
    pub fn start_search(&mut self, query: String) -> (u64, Arc<std::sync::atomic::AtomicBool>) {
        self.stop_search();
        self.search_text.clone_from(&query);
        self.search = Some(query);
        self.path_text = self.path_shown();
        // A search that fails says so in the pane; it does not go back anywhere.
        self.fallback = None;
        self.selection = Selection::default();
        self.all.clear();
        self.shown.clear();
        self.moved = true;
        self.listing = Listing::Loading;
        self.loading_since = std::time::Instant::now();
        self.generation += 1;
        (self.generation, self.search_stop.clone())
    }

    /// The search the pane shows, run again (after a refresh, or a change in the folder).
    pub fn search_again(&mut self) -> Option<(String, u64, Arc<std::sync::atomic::AtomicBool>)> {
        let query = self.search.clone()?;
        self.search_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.search_stop = Arc::default();
        Some((query, self.generation, self.search_stop.clone()))
    }

    /// More of what the search found: shown while it goes on.
    pub fn add_finds(&mut self, items: Vec<FileEntry>, show_hidden: bool) {
        self.all.extend(items);
        self.refilter(show_hidden);
    }

    /// The search went through everything.
    pub fn finish_search(&mut self) {
        self.listing = Listing::Ready;
        self.moved = false;
    }

    /// Leaves the search: the folder's own items show again once listed.
    pub fn end_search(&mut self) {
        self.stop_search();
        self.search_text.clear();
        self.path_text = self.path_shown();
        self.selection = Selection::default();
        self.moved = true;
    }

    fn stop_search(&mut self) {
        self.search_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        self.search_stop = Arc::default();
        self.search = None;
    }

    /// Puts the keyboard focus in the search box.
    pub fn focus_search(&mut self) {
        self.focus_search = true;
    }

    /// Back in `back` after the place entered from it failed to list, the cursor on `row` again; the failed way is
    /// not remembered.
    pub fn return_to(&mut self, back: Location, row: Option<String>) {
        self.go(back.clone());
        self.fallback = None;
        match &row {
            Some(r) => self.history.insert(back, r.clone()),
            None => self.history.remove(&back),
        };
        self.reveal = row;
    }

    /// Takes a listing. A failed one of a place just entered gives back where to go instead, with the error; the
    /// pane then shows nothing new.
    /// Selects the item `name` (just made or renamed in this folder) once a listing shows it.
    pub fn select_when_listed(&mut self, name: &str) {
        self.made = Some(name.to_string());
    }

    pub fn set_entries(&mut self, result: Result<Vec<FileEntry>, String>, show_hidden: bool) -> Option<(Fallback, String)> {
        match result {
            Ok(entries) => {
                self.fallback = None;
                self.all = entries;
                self.listing = Listing::Ready;
            }
            Err(e) if self.fallback.is_some() => return self.fallback.take().map(|f| (f, e)),
            Err(e) => {
                self.all.clear();
                self.listing = Listing::Failed(e);
            }
        }
        self.refilter(show_hidden);
        // An item just made is kept for until a listing shows it: one that came before it was there does not drop it.
        let made = self.made.clone().filter(|n| self.shown.iter().any(|e| &e.name == n));
        if let Some(name) = made {
            self.made = None;
            self.reveal = None;
            self.highlight(name);
        } else if let Some(name) = self.reveal.take().filter(|n| self.shown.iter().any(|e| &e.name == n)) {
            self.highlight(name);
        } else if std::mem::take(&mut self.moved) {
            // A folder new to this way: nothing selected, the cursor on `..`, so Enter goes back and Down picks the
            // first item.
            self.cursor_on_parent();
        } else {
            let keep: Vec<String> = self.selection.items.iter().filter(|n| self.shown.iter().any(|e| &e.name == *n)).cloned().collect();
            let lead = self.selection.lead.clone().filter(|l| keep.contains(l) || l == PARENT);
            self.selection = Selection::new(keep, lead.clone(), lead);
        }
        self.moved = false;
        None
    }

    pub fn refilter(&mut self, show_hidden: bool) {
        let mut shown: Vec<FileEntry> = self.all.iter().filter(|e| show_hidden || !e.is_hidden()).cloned().collect();
        // A search's finds have no `..`: Backspace leaves the search.
        if self.at.parent().is_some() && self.search.is_none() {
            shown.push(FileEntry::parent());
        }
        model::sort(&mut shown, self.sort, self.descending);
        self.dirs = Arc::new(shown.iter().filter(|e| e.is_dir && !e.is_parent()).map(|e| e.name.clone()).collect());
        self.shown = shown;
    }

    /// The entries the user picked, without `..`; the row under the cursor when nothing is selected.
    pub fn picked(&self) -> Vec<&FileEntry> {
        let mut out: Vec<&FileEntry> = self.shown.iter().filter(|e| !e.is_parent() && self.selection.contains(&e.name)).collect();
        if out.is_empty()
            && let Some(lead) = &self.selection.lead
        {
            out.extend(self.shown.iter().filter(|e| !e.is_parent() && &e.name == lead));
        }
        out
    }

    /// The entry under the cursor (the lead row), not `..`.
    pub fn cursor_entry(&self) -> Option<&FileEntry> {
        self.selection.lead.as_deref().filter(|name| *name != PARENT).and_then(|name| self.entry(name))
    }

    /// The names in the folder, hidden ones too: what a new name must not repeat.
    pub fn names(&self) -> Vec<String> {
        self.all.iter().map(|e| e.name.clone()).collect()
    }

    pub fn entry(&self, name: &str) -> Option<&FileEntry> {
        self.shown.iter().find(|e| e.name == name)
    }

    /// `3 folders, 12 files` or `2 of 15 selected · 4.1 MB`.
    pub fn summary(&self) -> String {
        let items: Vec<&FileEntry> = self.shown.iter().filter(|e| !e.is_parent()).collect();
        let picked: Vec<&FileEntry> = items.iter().copied().filter(|e| self.selection.contains(&e.name)).collect();
        let bytes = |v: &[&FileEntry]| model::human_size(v.iter().filter_map(|e| e.size).sum());
        if picked.is_empty() && self.search.is_some() {
            let found = format!("{} · {}", count(items.len() as u64, "{n} item found", "{n} items found"), bytes(&items));
            if self.listing == Listing::Loading { format!("{} {found}", tr("Searching…")) } else { found }
        } else if picked.is_empty() {
            let dirs = items.iter().filter(|e| e.is_dir).count();
            let (dirs, files) = (dirs as u64, (items.len() - dirs) as u64);
            format!("{}, {} · {}", count(dirs, "{n} folder", "{n} folders"), count(files, "{n} file", "{n} files"), bytes(&items))
        } else {
            format!("{} of {} selected · {}", picked.len(), items.len(), bytes(&picked))
        }
    }

    /// The tab's label: `Local (C:)` for the local disks, the connection's name for a connection.
    pub fn label(&self, drives: &[Drive]) -> String {
        match self.at.remote_name() {
            Some(name) => name.to_string(),
            None => match drives::of(drives, &self.at) {
                Some(d) => tr(&format!("Local ({})", d.label)),
                None => tr("Local"),
            },
        }
    }

    /// The path bar's text: the place on this computer; on a connection, the path inside it (`/docs/2024`), as its
    /// tab already names it; on a bucketed one, the path inside the bucket (`/site/img`).
    fn path_shown(&self) -> String {
        // A search reads as what one types to run it.
        if let Some(query) = &self.search {
            return format!("{SEARCH_PREFIX}{query}");
        }
        if self.at.outer_is_local() {
            return self.at.shown();
        }
        let text = self.at.display();
        let rest = text.strip_prefix(&self.at.fs).unwrap_or(&text).trim_start_matches('/');
        let inside = if self.bucketed { rest.split_once('/').map_or("", |(_, inside)| inside) } else { rest };
        format!("/{inside}")
    }

    /// The place a path typed into the path bar names: on a connection, a path without a `name:` is inside it (on a
    /// bucketed one, inside the bucket shown, or the top level when it shows all of them, so `/my-bucket/x` reaches a
    /// bucket); a full place still goes anywhere.
    fn typed_place(&self, home: &std::path::Path) -> Option<Location> {
        let t = self.path_text.trim();
        if !self.at.outer_is_local() && !t.is_empty() && !t.contains(':') && !t.starts_with('~') && !t.starts_with(r"\\") {
            let inside = t.replace('\\', "/");
            let inside = inside.trim_matches('/');
            let path = if !self.bucketed || self.bucket.is_empty() {
                inside.to_string()
            } else if inside.is_empty() {
                self.bucket.clone()
            } else {
                format!("{}/{inside}", self.bucket)
            };
            return Some(Location::new(&self.at.fs, path));
        }
        Location::parse(t, home)
    }

    /// The address bar: crumbs from the drive or the connection down to here, the common places and the drives
    /// behind its first arrow, the places recently visited behind its last.
    fn address(&mut self, ui: &mut Ui, drives: &[Drive], home: &std::path::Path, recent: &[Location]) -> crate::address::AddressOut {
        let at = self.at.clone();
        let root = match at.remote_name() {
            Some(name) => name.to_string(),
            None if at.fs == "/" => "/".to_string(),
            None => drives::of(drives, &at).map_or_else(|| at.fs.trim_end_matches(['\\', '/']).to_string(), |d| tr(&d.label)),
        };
        let icon = if at.is_archive() {
            IconSpec::svg(IconId::new("folder"))
        } else if self.bucketed && !at.path.is_empty() {
            IconSpec::svg(IconId::new("storage_bucket"))
        } else if !at.outer_is_local() {
            IconSpec::svg(IconId::new("cloud"))
        } else {
            IconSpec::svg(IconId::new("folder"))
        };
        // This computer's common places (Home, Desktop, Documents, …) for a local tab; the drives are in the drive picker
        // beside the bar. A connection has none: its places are its own folders, which the crumbs reach.
        let places: Vec<(String, Location)> = if at.outer_is_local() {
            crate::places::quick(home).iter().map(|(name, path)| (tr(name), Location::local(path))).collect()
        } else {
            Vec::new()
        };
        let fs = at.fs.clone();
        // A recent place on this connection reads as the path inside it, as the path bar has it; a local one in full.
        let label = move |l: &Location| {
            if l.outer_is_local() {
                return l.shown();
            }
            let text = l.display();
            let rest = text.strip_prefix(&fs).unwrap_or(&text).trim_start_matches('/');
            format!("/{rest}")
        };
        let search = self.search.as_ref().map(|q| format!("{SEARCH_PREFIX}{q}"));
        let input = crate::address::AddressIn { at: &at, root, icon, places, recent, search: search.as_deref(), text: &mut self.path_text, label: &label };
        self.address.show(ui, input)
    }

    /// Shows the tab. `buckets` is the bucket picker's list when the tab is on a connection whose top level is its
    /// buckets (S3, B2, …), `None` elsewhere.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        id: &str,
        active: bool,
        drives: &[Drive],
        buckets: Option<&[String]>,
        home: &std::path::Path,
        icons: &mut FileIcons,
        recent: &[Location],
    ) -> PaneOutput {
        let mut out = PaneOutput::default();
        // A connection with buckets picks one, as a local tab picks a drive; the path bar holds the path inside it.
        if buckets.is_some() != self.bucketed {
            self.bucketed = buckets.is_some();
            self.path_text = self.path_shown();
        }
        self.bucket = if self.bucketed { self.at.path.split('/').next().unwrap_or_default().to_string() } else { String::new() };
        let bucket_before = self.bucket.clone();
        let bucket = || IconSpec::svg(IconId::new("storage_bucket"));
        let mut bucket_choices = vec![Choice::new(String::new(), tr("All buckets")).icon(IconSpec::svg(IconId::new("cloud")))];
        bucket_choices.extend(buckets.unwrap_or_default().iter().map(|b| Choice::new(b.clone(), b.clone()).icon(bucket())));
        if !bucket_choices.iter().any(|c| c.value() == Some(&self.bucket)) {
            bucket_choices.push(Choice::new(self.bucket.clone(), self.bucket.clone()).icon(bucket()));
        }
        // The local tab picks a drive; a connection's tab is its own drive.
        let local = self.at.is_local();
        self.drive = drives::of(drives, &self.at).map(Drive::key).unwrap_or_default();
        let mut choices: Vec<Choice<String>> = drives.iter().map(|d| Choice::new(d.key(), tr(&d.label))).collect();
        if !choices.iter().any(|d| d.value() == Some(&self.drive)) {
            choices.push(Choice::new(self.drive.clone(), self.drive.clone()));
        }
        let drive_before = self.drive.clone();
        ui.push_id(id, |ui| {
            // One row, as Explorer has it: the drive (or bucket) picker, Parent folder and Home, the address bar, and
            // the search box at the end.
            let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
            let gap = ui.spacing().item_spacing.x;
            let mut lead = ui.new_child(egui::UiBuilder::new().id_salt("lead").max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)));
            {
                let ui = &mut lead;
                {
                    if local {
                        // As wide as the drive it shows ("C:"); the open list as wide as its longest entry
                        // ("docker-desktop (WSL)"), measured in the body font, plus the room of a row's mark and padding.
                        let font = crate::address::look(ui).font;
                        let widest = drives
                            .iter()
                            .map(|d| d.label.as_str())
                            .chain([self.drive.as_str()])
                            .map(|text| ui.painter().layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE).size().x)
                            .fold(0.0_f32, f32::max);
                        Select::new(tr("Drive"), Bind::bound(&mut self.drive), &choices)
                            .look(gui::ui::pickers::SelectLook::Compact)
                            .list_width(widest + 56.0)
                            .show(ui);
                    }
                    if let Some(buckets) = buckets {
                        let font = crate::address::look(ui).font;
                        let widest = buckets
                            .iter()
                            .map(String::as_str)
                            .chain([self.bucket.as_str(), &tr("All buckets")])
                            .map(|text| ui.painter().layout_no_wrap(text.to_string(), font.clone(), egui::Color32::WHITE).size().x)
                            .fold(0.0_f32, f32::max);
                        // As wide as the bucket shown with its icon and arrow (the box alone measures only the text and
                        // cut "All buckets" short), up to a bound so a long bucket name leaves the path bar its room.
                        let shown = if self.bucket.is_empty() { tr("All buckets") } else { self.bucket.clone() };
                        let shown_width = ui.painter().layout_no_wrap(shown, font.clone(), egui::Color32::WHITE).size().x;
                        let (rect, _) = ui.allocate_exact_size(egui::vec2((shown_width + 60.0).min(220.0), 24.0), egui::Sense::hover());
                        Select::new(tr("Bucket"), Bind::bound(&mut self.bucket), &bucket_choices)
                            .look(gui::ui::pickers::SelectLook::Compact)
                            .list_width(widest + 56.0)
                            .show_at(ui, rect);
                    }
                    // Flat, with the path bar's light highlight under the pointer.
                    let up = crate::address::flat_icon(ui, ui.scope_id().with("up"), &IconSpec::svg(IconId::new("chevron_up")), &tr("Parent folder"));
                    if up.clicked() {
                        out.navigate = self.at.parent();
                        out.touched = true;
                    }
                    let root = crate::address::flat_icon(ui, ui.scope_id().with("home"), &IconSpec::svg(IconId::new("home")), &tr("Home or root folder"));
                    if root.clicked() {
                        out.home = true;
                        out.touched = true;
                    }
                }
            }
            let lead_end = lead.min_rect().right();
            let search_width = (row.width() * 0.3).clamp(120.0, 260.0);
            let bar = egui::Rect::from_min_max(egui::pos2(lead_end + gap, row.top()), egui::pos2(row.right() - search_width - gap, row.bottom()));
            let search_at = egui::Rect::from_min_max(egui::pos2(bar.right() + gap, row.top()), row.max);
            let address = {
                let mut bar_ui = ui.new_child(egui::UiBuilder::new().id_salt("bar").max_rect(bar).layout(egui::Layout::left_to_right(egui::Align::Center)));
                self.address(&mut bar_ui, drives, home, recent)
            };
            let place = if self.at.parent().is_none() { self.label(drives) } else { self.at.name().to_string() };
            // The path bar's fill under the field, so the box is as solid as the path bar beside it where the field's
            // own fill is lighter (Windows).
            crate::address::frame(ui, search_at);
            let mut search = TextField::search(tr("Search"), Bind::bound(&mut self.search_text))
                .submits()
                .placeholder(tr(&format!("Search {place}")));
            // A one-shot request waits for the real pass: a measuring pass (`gui::ui::runtime::measure`) is thrown away.
            let measuring = gui::ui::runtime::measure::active(ui.ctx());
            if !measuring && std::mem::take(&mut self.focus_search) {
                search = search.request_focus(gui::ui::runtime::focus::FocusRequest::Take);
            }
            let searched = search.show_at(ui, search_at);
            if searched.submitted {
                out.touched = true;
                out.search = Some(self.search_text.trim().to_string());
            } else if self.search.is_some() && self.search_text.trim().is_empty() {
                // Cleared (its clear part, or Escape): the folder again.
                out.search = Some(String::new());
            }
            let typed_search = address.submitted.then(|| self.path_text.trim().strip_prefix(SEARCH_PREFIX).map(|q| q.trim().to_string())).flatten();
            if let Some(query) = typed_search {
                // `search:words` in the path bar searches this folder, as the search box does; `search:` alone leaves it.
                out.touched = true;
                if query.is_empty() {
                    self.path_text = self.path_shown();
                }
                out.search = Some(query);
                self.focus_table = true;
            } else if address.submitted {
                match self.typed_place(home) {
                    Some(l) => out.navigate = Some(l),
                    None => self.path_text = self.path_shown(),
                }
                // Back to the list, so the arrows and Enter move through the folder typed.
                self.focus_table = true;
            }
            if address.cancelled {
                self.path_text = self.path_shown();
                // Escape gives the keyboard back to the files; a click elsewhere leaves it where the click put it (the
                // other pane's path field, the search box), which the files taking it here would steal.
                if address.escaped {
                    self.focus_table = true;
                }
            }
            if let Some(to) = address.navigate {
                out.navigate = Some(to);
            }
            out.touched |= address.touched;
            out.refresh |= address.refresh;
            out.list_folders = address.list;
            self.keys(ui, &mut out);
            let sort = Some(ColumnSort::new(column_of(self.sort), self.descending));
            let searching = self.search.is_some();
            let mut columns = vec![
                ColumnSpec::new(NAME, tr("Name"), ColumnWidth::fill(1.0)).sortable().resizable(),
                ColumnSpec::new(KIND, tr("Type"), ColumnWidth::Controls(3.0)).sortable().resizable().hideable(),
                ColumnSpec::new(SIZE, tr("Size"), ColumnWidth::Controls(3.5)).numeric().sortable().resizable().hideable(),
                ColumnSpec::new(MODIFIED, tr("Modified"), ColumnWidth::Controls(6.5)).sortable().resizable().hideable(),
                ColumnSpec::new(PERMISSIONS, tr("Permissions"), ColumnWidth::Controls(4.0)).sortable().resizable().hideable(),
                ColumnSpec::new(OWNER, tr("Owner"), ColumnWidth::Controls(5.0)).sortable().resizable().hideable(),
            ];
            if searching {
                columns.insert(1, ColumnSpec::new(FOLDER, tr("In folder"), ColumnWidth::fill(1.0)).resizable());
            }
            let (shown, at) = (&self.shown, &self.at);
            // A bucketed connection's top level lists its buckets: they show as buckets, not folders.
            let buckets_listed = self.bucketed && at.path.is_empty() && at.inner.is_none();
            let is_dir = |name: &str| shown.iter().any(|e| e.name == name && e.is_dir);
            // A row drag carries the folder and the dragged entries, for the other pane, this pane's folder rows and
            // the desktop. `..` does not drag.
            let (from, dirs) = (at.clone(), self.dirs.clone());
            let carry = move |drag: &ListDrag<String>| {
                let items: Vec<(String, bool)> = drag.keys.iter().filter(|k| *k != PARENT).map(|k| (k.clone(), dirs.contains(k))).collect();
                (!items.is_empty()).then(|| FileDrag { from: from.clone(), items })
            };
            // A folder row and `..` take files into that folder; a file row leaves them to the pane (`dnd::PaneTarget`).
            let into_row = DropKind::new::<FileDrag>(DropPlace::Onto, move |drag, place| {
                dnd::row_folder(place, at, is_dir).is_some_and(|into| dnd::rows_may_land(drag, &into))
            })
            .copy_with(CopyKeys::Platform);
            let desktop_into_row = DropKind::new::<OsFiles>(DropPlace::Onto, move |files, place| {
                dnd::row_folder(place, at, is_dir).is_some_and(|into| dnd::desktop_may_land(files, &into))
            });
            let source = keyed(shown.as_slice(), |e: &FileEntry| e.name.clone()).with_text(|e: &FileEntry| std::borrow::Cow::Borrowed(e.name.as_str()));
            // What an empty table says, in its own rows' place so nothing above it moves. While a listing runs the
            // table says nothing; "Loading…" is painted over it after the table (below), fading in.
            let empty = match &self.listing {
                Listing::Loading => String::new(),
                Listing::Failed(e) => tr(&format!("Cannot list this folder: {e}")),
                // Painted on the first row, in italics, after the table (`nothing_found`).
                Listing::Ready if self.search.is_some() => String::new(),
                Listing::Ready => tr("This folder is empty"),
            };
            let scroll_to = if measuring { None } else { self.scroll_to.take() };
            // The well colour behind the rows: white in light mode, as a text field is, instead of the window's grey.
            let mut table = Table::<String>::new(tr("Files"), columns).surface(gui::ui::style::SurfaceKind::Sunken).striped(true).sort(sort).empty(empty).selection(Bind::bound(&mut self.selection))
                .column_layout(Bind::bound(&mut self.columns))
                // Each listing is a new set of rows: the table drops its own cursor and takes the selection's, so
                // Enter right after Backspace opens the folder just left, not whatever row has its old cursor's number.
                .rows_stamp(self.generation)
                .can_drag(|name: &String| name != PARENT)
                .drag_payload(carry)
                .takes_drop(into_row)
                .takes_drop(desktop_into_row);
            if let Some(name) = scroll_to {
                table = table.reveal(name);
            }
            let response = table.show_items(ui, &source, &mut |name, icx| {
                let Some(e) = shown.iter().find(|e| &e.name == name) else { return ListRow::new(name.clone()) };
                // A find shows its own name, and the folder it is in beside it.
                let (folder, own) = if searching { e.name.rsplit_once('/').unwrap_or(("", &e.name)) } else { ("", e.name.as_str()) };
                let mut row = ListRow::new(own.to_string())
                    .icon(if buckets_listed && e.is_dir && !e.is_parent() { IconSpec::svg(IconId::new("storage_bucket")) } else { icons.of(e, at) })
                    .cells(icx.cells())
                    .striped(icx.row.striped)
                    // The other pane keeps its selection, a little fainter: the active pane is the one in full colour.
                    .muted_selection(!active)
                    .cell(FOLDER, folder.to_string())
                    .cell(KIND, if e.is_parent() { String::new() } else { tr(&e.kind_text()) })
                    .cell(SIZE, e.size.map(model::human_size).unwrap_or_else(|| if e.is_dir && !e.is_parent() { "<DIR>".into() } else { String::new() }))
                    .cell(MODIFIED, e.modified_text())
                    .cell(PERMISSIONS, e.mode_text())
                    .cell(OWNER, e.owner_text());
                if e.is_hidden() {
                    row = row.cell_muted(NAME);
                }
                row
            });
            self.loading_note(ui, response.response.rect);
            self.nothing_found(ui, response.response.rect);
            (out.open_with, out.archive) = self.context_menu(ui, &response.response, response.menu.as_ref().map(|m| m.key.as_str()));
            self.table_id = Some(response.response.id);
            self.claim_keys(ui.ctx(), response.response.id);
            if !measuring && std::mem::take(&mut self.focus_table) {
                response.response.request_focus();
            }
            if response.response.clicked() || response.response.has_focus() && !active {
                out.touched = true;
            }
            for event in response.events {
                match event {
                    CollectionEvent::Activate(_) if self.navigated_at == Some(ui.ctx().cumulative_frame_nr()) => {}
                    CollectionEvent::Activate(name) => {
                        out.touched = true;
                        if name == PARENT {
                            out.navigate = self.at.parent();
                        } else if self.entry(&name).is_some_and(|e| e.is_dir) {
                            out.navigate = Some(self.at.join(&name));
                        } else if self.open_archives && !self.at.is_archive() && crate::archive::kind_of(&name).is_some() {
                            // An archive opens as a folder; one inside another archive opens in its app instead.
                            out.navigate = Some(Location::archive_root(&self.at.join(&name)));
                        } else if self.entry(&name).is_some() && self.opened_at != Some(ui.ctx().cumulative_frame_nr()) {
                            // Once a frame: a later pass of the frame sees the same double click or Enter again, and a
                            // second open would start the app twice.
                            self.opened_at = Some(ui.ctx().cumulative_frame_nr());
                            out.open = Some(self.at.join(&name));
                        }
                    }
                    CollectionEvent::Delete(_) => {
                        out.touched = true;
                        out.delete = true;
                    }
                    // Reset Columns goes back to the columns as they first show, the extra ones hidden again.
                    CollectionEvent::Column(ColumnEvent::Reset) => self.columns = default_columns(),
                    CollectionEvent::Column(ColumnEvent::Sort { key, descending, .. }) => {
                        self.sort = sort_of(&key);
                        self.descending = descending;
                        out.sorted = true;
                    }
                    CollectionEvent::Dropped { at: place, op, payload, .. } => {
                        let is_dir = |name: &str| self.shown.iter().any(|e| e.name == name && e.is_dir);
                        if let Some(into) = dnd::row_folder(&place, &self.at, is_dir)
                            && let Some(drop) = dnd::drop_of(into, op, payload.get::<FileDrag>(), payload.get::<OsFiles>())
                        {
                            out.drops.push(drop);
                        }
                    }
                    CollectionEvent::Selection { .. }
                    | CollectionEvent::Picked { .. }
                    | CollectionEvent::LeadMoved { .. }
                    | CollectionEvent::ContextMenu(_)
                    | CollectionEvent::EmptyContextMenu { .. } => out.touched = true,
                    _ => {}
                }
            }
        });
        if out.navigate.is_some() {
            self.navigated_at = Some(ui.ctx().cumulative_frame_nr());
        }
        // After the table, which reads the rows while it reports the click.
        if out.sorted {
            model::sort(&mut self.shown, self.sort, self.descending);
        }
        if local && self.drive != drive_before {
            out.touched = true;
            out.navigate = drives.iter().find(|d| d.key() == self.drive).map(|d| d.root.clone());
        }
        if self.bucketed && self.bucket != bucket_before {
            out.touched = true;
            out.navigate = Some(Location::new(&self.at.fs, &self.bucket));
        }
        out
    }
}

/// One side of the window: its tabs, the local one first, and the one shown.
pub struct Tabs {
    pub tabs: Vec<Pane>,
    pub current: usize,
}

/// What the tab strip did this frame.
#[derive(Default)]
pub struct TabsOutput {
    /// Show this tab.
    pub select: Option<u64>,
    /// Close this tab.
    pub close: Option<u64>,
    /// Open this connection (`name:`) in a tab, or [`NEW_CONNECTION`].
    pub open: Option<String>,
    /// Any click on the strip: the side becomes the active one.
    pub touched: bool,
}

impl Tabs {
    /// A side with the local tab alone.
    pub fn new(local: Pane) -> Self {
        Self { tabs: vec![local], current: 0 }
    }

    pub fn cur(&self) -> &Pane {
        &self.tabs[self.current]
    }

    pub fn cur_mut(&mut self) -> &mut Pane {
        &mut self.tabs[self.current]
    }

    /// The tab that shows `at`'s drive: the local tab for the local disk, else the first tab of the same connection.
    pub fn tab_for(&self, at: &Location) -> Option<usize> {
        if at.outer_is_local() {
            return self.tabs.iter().position(|t| t.at.outer_is_local());
        }
        self.tabs.iter().position(|t| t.at.fs == at.fs)
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Closes the tab `id` (never the local one); the tab before it is shown if it was.
    pub fn close(&mut self, id: u64) {
        let Some(i) = self.index_of(id).filter(|&i| !self.tabs[i].at.is_local()) else { return };
        self.tabs.remove(i);
        if self.current >= i && self.current > 0 {
            self.current -= 1;
        }
    }

    /// The tab strip, with a picker after the tabs that opens a connection in a new tab.
    /// The tab strip, and the picker that opens a connection: each with its service's logo, an S3 connection's by
    /// its provider as `configs` (rclone.conf, by connection) names it.
    pub fn show_tabs(
        &self,
        ui: &mut Ui,
        id: &str,
        drives: &[Drive],
        remotes: &[Remote],
        configs: &std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    ) -> TabsOutput {
        let mut out = TabsOutput::default();
        let tabs: Vec<DocumentTab<u64>> = self
            .tabs
            .iter()
            .map(|t| {
                let tab = DocumentTab::new(t.id, t.label(drives)).tooltip(t.at.shown());
                if t.at.is_local() { tab.closable(false).movable(false) } else { tab }
            })
            .collect();
        // The picker's texts, for its width: as wide as its widest choice with an icon and the arrow.
        let mut texts = vec![tr("+ Connection"), tr("New connection…")];
        texts.extend(remotes.iter().map(|r| format!("{} ({})", r.name, r.kind)));
        let mut choices = vec![Choice::new(String::new(), tr("+ Connection"))];
        choices.extend(remotes.iter().map(|r| {
            let s3 = configs.get(&r.name).and_then(|c| c.get("provider")).and_then(serde_json::Value::as_str);
            Choice::new(format!("{}:", r.name), format!("{} ({})", r.name, r.kind)).icon(crate::connections::logo(ui.ctx(), &r.kind, s3))
        }));
        choices.push(Choice::new(NEW_CONNECTION.to_string(), tr("New connection…")));
        let mut picked = String::new();
        ui.push_id(id, |ui| {
            // The tabs start where the controls under them start, with the same 4 px above them as between the
            // path row and the files.
            egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 0, top: 4, bottom: 0 }).show(ui, |ui| {
                let shown = DocumentTabs::new(tr("Tabs"), &tabs)
                    .selected(self.cur().id)
                    .trailing(|ui| {
                        // As tall as the tabs beside it, not the shorter standard control height.
                        let font = crate::address::look(ui).font;
                        let widest = texts.iter().map(|t| ui.painter().layout_no_wrap(t.clone(), font.clone(), egui::Color32::WHITE).size().x).fold(0.0_f32, f32::max);
                        let size = egui::vec2((widest + 56.0).clamp(120.0, 240.0), ui.max_rect().height());
                        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                        Select::new(tr("Open connection"), Bind::bound(&mut picked), &choices).show_at(ui, rect);
                    })
                    .show(ui);
                for event in shown.events {
                    out.touched = true;
                    match event {
                        DocumentTabsEvent::Selected(t) | DocumentTabsEvent::Activated(t) | DocumentTabsEvent::Picked(t) => out.select = Some(t),
                        DocumentTabsEvent::CloseRequested(t) => out.close = Some(t),
                        _ => {}
                    }
                }
            });
        });
        if !picked.is_empty() {
            out.touched = true;
            out.open = Some(picked);
        }
        out
    }
}

fn column_of(by: SortBy) -> ColumnKey {
    match by {
        SortBy::Name => NAME,
        SortBy::Kind => KIND,
        SortBy::Size => SIZE,
        SortBy::Modified => MODIFIED,
        SortBy::Permissions => PERMISSIONS,
        SortBy::Owner => OWNER,
    }
}

fn sort_of(key: &ColumnKey) -> SortBy {
    match key {
        k if *k == KIND => SortBy::Kind,
        k if *k == SIZE => SortBy::Size,
        k if *k == MODIFIED => SortBy::Modified,
        k if *k == PERMISSIONS => SortBy::Permissions,
        k if *k == OWNER => SortBy::Owner,
        _ => SortBy::Name,
    }
}

/// The name of the folder directly inside `ancestor` on the way to `inner`: `b` for `/a` and `/a/b/c`. `None` when
/// `inner` does not lie inside `ancestor`.
/// Where a pane goes when the place it just entered does not list.
#[derive(Clone, Debug, PartialEq)]
pub enum Fallback {
    /// Back to this folder, the cursor on the named row.
    Back(Location, Option<String>),
    /// The tab was opened for that place: it closes.
    Close,
}

fn child_toward(ancestor: &Location, inner: &Location) -> Option<String> {
    // By the paths as shown, so a place inside an archive lies inside the archive file's folder.
    if ancestor.fs != inner.fs {
        return None;
    }
    let (a, i) = (ancestor.display(), inner.display());
    let rest = if a.ends_with('/') || a.ends_with(':') || a.ends_with('\\') { i.strip_prefix(&a)? } else { i.strip_prefix(&a)?.strip_prefix('/')? };
    rest.split('/').next().filter(|name| !name.is_empty()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a bucketed connection the path bar holds the path inside the bucket, and a path typed without a `name:`
    /// stays in the bucket shown; a full place still goes anywhere.
    #[test]
    fn a_bucketed_tab_shows_and_reads_the_path_inside_its_bucket() {
        let home = std::path::Path::new("/home/me");
        let mut p = Pane::new(1, Location::new("r2:", "site-assets/site/img"));
        assert_eq!(p.path_shown(), "/site-assets/site/img");
        p.bucketed = true;
        p.bucket = "site-assets".into();
        p.go(Location::new("r2:", "site-assets/site/img"));
        assert_eq!(p.path_text, "/site/img");
        p.go(Location::new("r2:", "site-assets"));
        assert_eq!(p.path_text, "/");
        p.path_text = "/logs/2026".into();
        assert_eq!(p.typed_place(home), Some(Location::new("r2:", "site-assets/logs/2026")));
        p.path_text = "docs".into();
        assert_eq!(p.typed_place(home), Some(Location::new("r2:", "site-assets/docs")));
        p.path_text = "/".into();
        assert_eq!(p.typed_place(home), Some(Location::new("r2:", "site-assets")));
        p.path_text = "other:x".into();
        assert_eq!(p.typed_place(home), Some(Location::new("other:", "x")));
        // All buckets: the first segment names one.
        p.bucket.clear();
        p.path_text = "/backups/2026".into();
        assert_eq!(p.typed_place(home), Some(Location::new("r2:", "backups/2026")));
    }

    /// A connection without buckets (Filen, SFTP): the path bar holds the path inside it, without `name:`, as its tab
    /// names it; a path typed without a `name:` stays on it.
    #[test]
    fn a_connection_tab_shows_and_reads_the_path_inside_it() {
        let home = std::path::Path::new("/home/me");
        let mut p = Pane::new(1, Location::new("filen:", ""));
        p.go(Location::new("filen:", ""));
        assert_eq!(p.path_text, "/");
        p.go(Location::new("filen:", "directory/blabla"));
        assert_eq!(p.path_text, "/directory/blabla");
        p.path_text = "/photos/2026".into();
        assert_eq!(p.typed_place(home), Some(Location::new("filen:", "photos/2026")));
        p.path_text = "/".into();
        assert_eq!(p.typed_place(home), Some(Location::new("filen:", "")));
        p.path_text = "sftp:etc".into();
        assert_eq!(p.typed_place(home), Some(Location::new("sftp:", "etc")));
        // The local disk keeps its full path.
        p.go(Location::local(std::path::Path::new("/home/me/docs")));
        assert_eq!(p.path_text, Location::local(std::path::Path::new("/home/me/docs")).shown());
    }

    /// A place that does not list sends the pane back where it was, on the same row; a failure where it already
    /// was (a refresh) does not.
    #[test]
    fn a_failed_place_goes_back() {
        let home = Location::local(std::path::Path::new("/home"));
        let mut p = Pane::new(1, home.clone());
        let entry = |n: &str| FileEntry { name: n.into(), is_dir: true, size: None, modified: None, ..Default::default() };
        assert_eq!(p.set_entries(Ok(vec![entry("me"), entry("you")]), false), None);
        p.highlight("you".into());
        p.go(Location::local(std::path::Path::new("/no/such/place")));
        let (fallback, e) = p.set_entries(Err("not found".into()), false).expect("falls back");
        assert_eq!((fallback.clone(), e.as_str()), (Fallback::Back(home.clone(), Some("you".into())), "not found"));
        let Fallback::Back(back, row) = fallback else { unreachable!() };
        p.return_to(back, row);
        assert_eq!(p.at, home);
        assert_eq!(p.set_entries(Ok(vec![entry("me"), entry("you")]), false), None);
        assert_eq!(p.selection.lead.as_deref(), Some("you"));
        // Listed again where it is: the failure shows in the pane.
        assert_eq!(p.set_entries(Err("gone".into()), false), None);
        assert!(matches!(p.listing, Listing::Failed(_)));
    }

    #[test]
    fn finds_the_child_on_the_way() {
        let l = |p: &str| Location::new("/", p);
        assert_eq!(child_toward(&l("a"), &l("a/b/c")).as_deref(), Some("b"));
        assert_eq!(child_toward(&l(""), &l("a/b")).as_deref(), Some("a"));
        assert_eq!(child_toward(&l("a/b"), &l("a/b")), None);
        assert_eq!(child_toward(&l("a/b"), &l("a")), None);
        assert_eq!(child_toward(&l("a"), &l("ab/c")), None, "a sibling whose name starts the same");
        assert_eq!(child_toward(&l("a"), &Location::new("gdrive:", "a/b")), None);
    }

    /// Down a few levels, back up: each folder on the way highlights the one gone into; a folder new to the way
    /// shows the cursor on `..` with nothing selected.
    #[test]
    fn remembers_the_way_back_up() {
        let dir = |names: &[&str]| -> Result<Vec<FileEntry>, String> {
            Ok(names.iter().map(|n| FileEntry { name: (*n).into(), is_dir: true, size: None, modified: None, ..Default::default() }).collect())
        };
        let mut p = Pane::new(1, Location::new("/", "a"));
        p.go(Location::new("/", "a"));
        p.set_entries(dir(&["x", "y"]), false);
        assert!(p.selection.items.is_empty() && p.selection.lead.as_deref() == Some(PARENT));
        p.go(Location::new("/", "a/y"));
        p.set_entries(dir(&["m", "n"]), false);
        assert!(p.selection.items.is_empty() && p.selection.lead.as_deref() == Some(PARENT));
        p.go(Location::new("/", "a/y/n"));
        p.set_entries(dir(&["q"]), false);
        p.go(Location::new("/", "a/y"));
        p.set_entries(dir(&["m", "n"]), false);
        assert_eq!(p.selection.items, ["n"]);
        p.go(Location::new("/", "a"));
        p.set_entries(dir(&["x", "y"]), false);
        assert_eq!(p.selection.items, ["y"]);
        // Two levels at once (the path bar, Home): the child on the way is highlighted.
        p.go(Location::new("/", "a/y/n"));
        p.set_entries(dir(&["q"]), false);
        p.go(Location::new("/", ""));
        p.set_entries(dir(&["a", "b"]), false);
        assert_eq!(p.selection.items, ["a"]);
        // A refresh keeps the selection.
        p.generation += 1;
        p.set_entries(dir(&["a", "b"]), false);
        assert_eq!(p.selection.items, ["a"]);
    }
}
