//! Cyberdog: a dual-pane file manager and transfer client for the local disk and every storage rclone reaches.
//!
//! Built on App Skeleton: the skeleton gives the window, menus, shortcuts and settings; this crate adds the
//! panes, the transfer queue and the connection editor. rclone runs as a private `rclone rcd` in the background.

// A release build on Windows is a GUI program, so starting it opens no console window; debug builds keep the console
// for the log.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod address;
mod archive;
mod cli;
mod datetime;
mod dialogs;
// The text editor keeps its whole interface; Cyberdog uses part of it.
#[allow(dead_code)]
mod editor;
mod dnd;
mod connections;
mod drives;
mod icons;
mod logos;
mod model;
mod openwith;
mod owners;
mod pane;
mod places;
mod preview;
mod i18n;
mod update;
mod prefs;
mod search;
mod secrets;
mod transfers;
mod tray;
mod worker;

use cyberdog_rclone::{Daemon, Error, Location, Provider, Rc, Remote, find_rclone, install};
use dialogs::{Action, Connect, Modal, Unlock};
use prefs::{Prefs, PrefsAction, RcloneInfo, Source};
use drives::Drive;
use gui::behavior::IconId;
use gui::ui::buttons::Arrangement;
use gui::ui::contract::{LeastWidth, Props};
use gui::ui::style::Variant;
use gui::ui::primitives::RuleKind;
use gui::ui::runtime::env::Env;
use gui::ui::style::StyleCx;
use secrets::SecretSpec;
use pane::{Pane, Tabs};
use serde::{Deserialize, Serialize};
use skeleton_ui::core::{AppPaths, Jobs, Settings};
use skeleton_ui::prelude::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use transfers::Transfer;
use worker::{Msg, Op};

static INFO: AppInfo = AppInfo {
    tagline: "Dual-pane file transfer for the local disk and cloud storage, driven by rclone",
    license: "MIT OR Apache-2.0",
    // The repository the updater reads releases from (`update::REPO`).
    homepage: "https://github.com/ChenezDigital/cyberdog",
    window_size: [1280.0, 800.0],
    // 128 px: X11 refuses a 256 px icon (over its largest request), and taskbars show no bigger one.
    icon: Some(include_bytes!("../../../assets/icon/png/cyberdog-128.png")),
    ..AppInfo::new("cyberdog", "Cyberdog", env!("CARGO_PKG_VERSION"))
};

/// Cyberdog as the toolkit's services know it.
const HOST_INFO: gui::host::AppInfo = gui::host::AppInfo { id: "cyberdog", name: "Cyberdog", version: env!("CARGO_PKG_VERSION") };

mod cmd {
    pub const CONNECT: &str = "cyberdog.connect";
    pub const CONNECTIONS: &str = "cyberdog.connections";
    pub const DELETE_REMOTE: &str = "cyberdog.delete_connection";
    pub const PASSWORD: &str = "cyberdog.password";
    pub const PREFERENCES: &str = "cyberdog.preferences";
    pub const CLOSE_TAB: &str = "cyberdog.close_tab";
    pub const COPY: &str = "cyberdog.copy";
    pub const MOVE: &str = "cyberdog.move";
    pub const RENAME: &str = "cyberdog.rename";
    pub const MKDIR: &str = "cyberdog.mkdir";
    pub const DELETE: &str = "cyberdog.delete";
    pub const REFRESH: &str = "cyberdog.refresh";
    pub const HIDDEN: &str = "cyberdog.hidden";
    pub const TRANSFERS: &str = "cyberdog.transfers";
    pub const UP: &str = "cyberdog.up";
    pub const EDIT_PATH: &str = "cyberdog.edit_path";
    pub const SEARCH: &str = "cyberdog.search";
    pub const HOME: &str = "cyberdog.home";
    pub const SWAP: &str = "cyberdog.swap";
    pub const MIRROR: &str = "cyberdog.mirror";
    pub const OTHER: &str = "cyberdog.other_pane";
    pub const STOP_ALL: &str = "cyberdog.stop_all";
    pub const CLEAR: &str = "cyberdog.clear_finished";
    pub const SELECT_ALL: &str = "cyberdog.select_all";
    pub const OPEN: &str = "cyberdog.open";
    pub const PREVIEW: &str = "cyberdog.preview";
    pub const PROPERTIES: &str = "cyberdog.properties";
    pub const FOLDER_PROPERTIES: &str = "cyberdog.folder_properties";
    pub const REVEAL: &str = "cyberdog.reveal";
    pub const REVEAL_FOLDER: &str = "cyberdog.reveal_folder";
    pub const COPY_PATH: &str = "cyberdog.copy_path";
    pub const CHECK_UPDATES: &str = "cyberdog.check_updates";
    pub const PREVIEW_PANEL: &str = "cyberdog.preview_panel";
    pub const EXTRACT_HERE: &str = "cyberdog.extract_here";
    pub const SYNC: &str = "cyberdog.sync";
    pub const NEW_FILE: &str = "cyberdog.new_file";
    pub const EXTRACT_FOLDER: &str = "cyberdog.extract_folder";
}

/// The room between the two panes, the divider in its middle: 3 px either side of a 1 px line.
const PANE_GAP: f32 = 7.0;

/// The tabs of one side as saved: the folder each shows, the local tab first, and the one shown.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct SideState {
    tabs: Vec<Location>,
    current: usize,
    /// The file table's columns as arranged; `None` for the first arrangement (the extra columns hidden).
    columns: Option<gui::ui::contract::ColumnLayout>,
}

/// What Cyberdog remembers between runs.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
struct State {
    /// The left and right sides' tabs.
    sides: Option<[SideState; 2]>,
    /// The single folder each side showed before tabs; read when `sides` is missing.
    left: Option<Location>,
    right: Option<Location>,
    active: usize,
    show_hidden: bool,
    hide_transfers: bool,
    /// The preview panel beside the transfer queue shows.
    show_preview: bool,
    /// Remotes whose passwords are kept out of rclone.conf.
    secrets: BTreeMap<String, SecretSpec>,
    /// The rclone program set in Preferences; `None` finds it.
    rclone_program: Option<PathBuf>,
    /// The rclone config file set in Preferences; `None` is `CYBERDOG_RCLONE_CONFIG`, else rclone's default.
    rclone_config_file: Option<PathBuf>,
    /// The interface language's code; `None` follows the system.
    language: Option<String>,
    /// No check for a newer release at start-up (Preferences › General › Updates).
    skip_update_check: bool,
    /// The release the user chose to skip: it is not offered again, a later one is.
    skipped_version: Option<String>,
    /// Where each connection starts, by remote name: the bucket given when it was made. Home goes there.
    connection_home: BTreeMap<String, String>,
    /// The folder each connection was last at, by remote name: opening the connection goes back there.
    connection_last: BTreeMap<String, String>,
    /// The connection Manage Connections last showed: it opens on it again.
    last_connection: Option<String>,
    /// Archives open in the system's app, not as folders (Preferences › General › Archives).
    archives_as_files: bool,
    /// The height of the transfers and preview under the panes, as dragged; `None` for the default.
    bottom_height: Option<f32>,
    /// The width of the preview beside the transfers, as dragged; `None` for the default.
    preview_width: Option<f32>,
    /// How dates and times show, as a `strftime` pattern; empty follows the system (Preferences › General).
    date_format: String,
    /// Closing the window hides it in the tray instead of quitting (Preferences › General › Window).
    close_to_tray: bool,
    /// The graphics interface the window draws with (`vulkan`, `dx12`, `metal`, `opengl`); empty picks it
    /// (Preferences › Appearance › Graphics). Read before the window opens.
    graphics: String,
    /// The places visited lately, the latest first, by connection name (`local` for this computer's disks): the
    /// address bar's recent list.
    recent: BTreeMap<String, Vec<Location>>,
}

enum Rclone {
    Starting,
    Ready(Daemon),
    Missing(String),
    /// Being downloaded or installed; the text says how far.
    Installing(String),
}

struct App {
    /// The tray icon the window closes to, while Preferences › General › Window asks for it.
    tray: Option<tray::Tray>,
    /// Quit was asked for (the File menu, Ctrl+Q, the tray's menu): closing the window quits, even with the tray on.
    quitting: bool,
    jobs: Jobs<Msg>,
    rclone: Rclone,
    remotes: Vec<Remote>,
    providers: Vec<Provider>,
    /// The left and right sides, each a set of tabs.
    panes: [Tabs; 2],
    /// The id the next tab gets.
    next_tab: u64,
    active: usize,
    state: Settings<State>,
    home: PathBuf,
    /// The local disks, read at start and on Refresh.
    drives: Vec<Drive>,
    /// The WSL distributions, listed after the drives once `wsl.exe` has named them.
    wsl: Vec<Drive>,
    /// Where a downloaded rclone goes and is looked for.
    rclone_dir: PathBuf,
    /// The install prompt was shown once this run, unasked.
    offered_install: bool,
    /// The command being run, while [`SkeletonApp::command`] runs it.
    running: Option<String>,
    /// The command that asked for rclone when it was missing: run again once rclone is installed.
    resume: Option<String>,
    /// The config file rclone reads and writes, once it said.
    rclone_config: Option<String>,
    /// The connection form open now came from Manage Connections: closing it goes back there.
    from_connections: bool,
    /// Every connection's settings in rclone.conf, for Manage Connections; read when it opens and after changes.
    configs: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    /// The appearance in use, and one Preferences asked for.
    mode: Appearance,
    mode_request: Option<Appearance>,
    /// An install, update, uninstall or restart of rclone in progress.
    task: Option<RcloneTask>,
    /// The system's file-type icons, as they load.
    icons: icons::FileIcons,
    /// For loading icon textures as they arrive.
    ctx: egui::Context,
    /// Placeholder files the icon lookups stand in for real ones.
    icon_dir: PathBuf,
    modal: Option<Modal>,
    transfers: Vec<Transfer>,
    /// Each bucketed connection's buckets, by remote name, as its top level last listed: the bucket picker's list.
    buckets: BTreeMap<String, Vec<String>>,
    next_transfer: u64,
    /// The last message for the status bar, and whether it is an error.
    message: Option<(String, bool)>,
    /// Commands given while rclone was starting (such as `--run` ones), run once it and the panes are ready.
    deferred: Vec<String>,
    /// The keyring is being read; remote panes wait for it before asking for passwords.
    keyring_loading: bool,
    /// A newer release offered, being installed or installed; `None` when there is none or it was put off.
    update: Option<Box<dialogs::UpdatePrompt>>,
    /// The update prompt was hidden while its download runs.
    update_hidden: bool,
    /// The preview panel: what it shows and what it loads.
    preview: preview::Preview,
}

/// Finds rclone (see [`find_rclone`]), else a copy downloaded earlier into `downloaded`, and starts it.
fn start_rclone(how: &StartRclone) -> Result<Daemon, String> {
    let config = how.config.clone().or_else(|| std::env::var_os("CYBERDOG_RCLONE_CONFIG").map(PathBuf::from));
    let bin = match &how.program {
        Some(p) if p.is_file() => p.clone(),
        Some(p) => return Err(format!("the rclone program set in Preferences does not exist: {}", p.display())),
        None => {
            let own = how.downloaded.join(install::exe_name());
            find_rclone().or_else(|| own.is_file().then_some(own)).ok_or_else(|| Error::NotInstalled.to_string())?
        }
    };
    Daemon::start(&bin, config.as_deref()).map_err(|e| e.to_string())
}

/// Where to start rclone from: the program and config file set in Preferences, and the download folder.
#[derive(Clone)]
struct StartRclone {
    downloaded: PathBuf,
    program: Option<PathBuf>,
    config: Option<PathBuf>,
}

/// What rclone is being taken through, which says what a failure to start it means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RcloneTask {
    Install,
    Update,
    Uninstall,
    Restart,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let paths = AppPaths::for_app(INFO.id);
        let rclone_dir = paths.data.join("rclone");
        let state = Settings::<State>::load(paths.config.join("state.toml"));
        i18n::set(ctx, HOST_INFO, state.value.language.as_deref());
        datetime::set(&state.value.date_format);
        let ctx2 = ctx.clone();
        let jobs = Jobs::with_wake(move || ctx2.request_repaint());
        let how = StartRclone {
            downloaded: rclone_dir.clone(),
            program: state.value.rclone_program.clone(),
            config: state.value.rclone_config_file.clone(),
        };
        jobs.spawn("rclone", move || Msg::Daemon(start_rclone(&how)));
        let local = Location::local(&home);
        let mut app = Self {
            tray: None,
            quitting: false,
            jobs,
            rclone: Rclone::Starting,
            remotes: Vec::new(),
            providers: Vec::new(),
            panes: [Tabs::new(Pane::new(1, local.clone())), Tabs::new(Pane::new(2, local))],
            next_tab: 3,
            active: state.value.active.min(1),
            drives: drives::local(&home),
            wsl: Vec::new(),
            home,
            rclone_dir,
            offered_install: false,
            running: None,
            resume: None,
            rclone_config: None,
            from_connections: false,
            configs: BTreeMap::new(),
            mode: Appearance::System,
            mode_request: None,
            task: None,
            icons: icons::FileIcons::new(),
            ctx: ctx.clone(),
            icon_dir: std::env::temp_dir().join("cyberdog-icons"),
            state,
            modal: None,
            transfers: Vec::new(),
            buckets: BTreeMap::new(),
            next_transfer: 1,
            message: None,
            deferred: Vec::new(),
            keyring_loading: false,
            update: None,
            update_hidden: false,
            preview: preview::Preview::default(),
        };
        update::remove_leftover();
        if !app.state.value.skip_update_check && update::startup_check_allowed() {
            app.check_updates(false);
        }
        app.list_wsl();
        app.restore_tabs();
        // The tab shown on each side lists now (a connection's once rclone is up). The others wait until they are
        // shown, so a start reaches only the connections in view.
        for id in [app.pane(0).id, app.pane(1).id] {
            app.list(id);
        }
        app.panes[app.active].cur_mut().focus();
        app.sync_tray();
        app
    }

    /// Reopens the tabs of the last run (or the one folder per side an older run saved).
    fn restore_tabs(&mut self) {
        let saved = self.state.value.sides.clone().unwrap_or_else(|| {
            let one = |l: &Option<Location>| SideState { tabs: l.iter().cloned().collect(), current: 0, columns: None };
            [one(&self.state.value.left), one(&self.state.value.right)]
        });
        for (side, saved) in saved.into_iter().enumerate() {
            let columns = saved.columns.clone().unwrap_or_else(pane::default_columns);
            self.panes[side].tabs[0].columns = columns.clone();
            let (local, connections, current) = reopened(saved, &self.home);
            if let Some(at) = local {
                self.panes[side].tabs[0].go(at);
            }
            for at in connections {
                let mut tab = self.new_tab(at);
                tab.columns = columns.clone();
                self.panes[side].tabs.push(tab);
            }
            self.panes[side].current = current;
        }
    }

    /// Asks `wsl.exe` for the WSL distributions in the background; they join the drive picker when it answers.
    fn list_wsl(&self) {
        if cfg!(windows) {
            self.jobs.spawn("wsl", || Msg::Wsl(drives::wsl()));
        }
    }

    /// Where opening the connection `fs` (`name:`) goes: the folder it was last at, else its bucket, else its top.
    fn connection_opens(&self, fs: &str) -> Location {
        connection_place(fs, &self.state.value.connection_home, Some(&self.state.value.connection_last))
    }

    /// Where Home goes on the connection `fs`: its bucket, else its top.
    fn connection_home(&self, fs: &str) -> Location {
        connection_place(fs, &self.state.value.connection_home, None)
    }

    /// Reads every connection's settings from rclone, for Manage Connections.
    fn load_configs(&self) {
        if let Some(rc) = self.rc() {
            self.jobs.spawn("configs", move || Msg::Configs(rc.config_dump().map_err(|e| e.to_string())));
        }
    }

    /// Opens Manage Connections on `selected`.
    fn open_connections(&mut self, selected: Option<String>) {
        let selected = selected.or_else(|| self.state.value.last_connection.clone());
        self.load_configs();
        self.modal = Some(Modal::Connections(Box::new(connections::Connections::new(selected))));
    }

    /// Carries out what Manage Connections asked.
    fn connections_action(&mut self, action: connections::ConnectionsAction) {
        use connections::ConnectionsAction as A;
        match action {
            A::Close => {
                self.modal = None;
                self.save_state();
            }
            A::Add => {
                self.from_connections = true;
                self.modal = Some(Modal::Connect(Box::new(Connect::new(self.remotes.iter().map(|r| r.name.clone()).collect()))));
            }
            A::Edit(name) => {
                self.from_connections = true;
                let Some(config) = self.configs.get(&name) else { return self.say("The connection's settings are still being read.", false) };
                let kind = config.get("type").and_then(|v| v.as_str()).unwrap_or_default();
                let provider = self.providers.iter().find(|p| p.name == kind);
                let save = self.state.value.secrets.get(&name).is_none_or(|s| s.keyring);
                let bucket = self.state.value.connection_home.get(&name).map(String::as_str);
                self.modal = Some(Modal::Connect(Box::new(Connect::edit(&name, config, provider, save, bucket))));
            }
            // Out of rclone.conf and the keyring, without reaching the server: works for one that cannot connect.
            A::Delete(name) => self.act(Action::DeleteRemote(name)),
            A::Open(name) => {
                self.modal = None;
                let at = self.connection_opens(&format!("{name}:"));
                self.go(self.active, at);
            }
        }
    }

    fn new_tab(&mut self, at: Location) -> Pane {
        let id = self.next_tab;
        self.next_tab += 1;
        Pane::new(id, at)
    }

    /// The tab shown on side `side`.
    fn pane(&self, side: usize) -> &Pane {
        self.panes[side].cur()
    }

    fn pane_mut(&mut self, side: usize) -> &mut Pane {
        self.panes[side].cur_mut()
    }

    /// Every tab of both sides.
    fn tabs(&self) -> impl Iterator<Item = &Pane> {
        self.panes.iter().flat_map(|s| s.tabs.iter())
    }

    fn tab_mut(&mut self, id: u64) -> Option<&mut Pane> {
        self.panes.iter_mut().flat_map(|s| s.tabs.iter_mut()).find(|t| t.id == id)
    }

    fn rc(&self) -> Option<Rc> {
        match &self.rclone {
            Rclone::Ready(d) => Some(d.rc().clone()),
            _ => None,
        }
    }

    /// Lists the folder of the tab `id`.
    fn list(&mut self, id: u64) {
        if let Some(t) = self.tab_mut(id) {
            t.listed = true;
        }
        let Some(tab) = self.tabs().find(|t| t.id == id) else { return };
        let (at, generation) = (tab.at.clone(), tab.generation);
        let rc = self.rc();
        let show_hidden = self.state.value.show_hidden;
        if !at.outer_is_local() && rc.is_none() {
            if let Rclone::Missing(e) = &self.rclone {
                let e = format!("This connection needs rclone: {e}");
                if let Some(t) = self.tab_mut(id) {
                    t.set_entries(Err(e), show_hidden);
                }
            }
            return;
        }
        if let (Some(rc), Some(name)) = (&rc, at.remote_name())
            && let Some(spec) = self.state.value.secrets.get(name)
            && !rc.has_secrets(name)
        {
            // Listed again once the keyring is read, or the passwords are typed.
            if !self.keyring_loading {
                let (name, save) = (name.to_string(), spec.keyring);
                if let Some(t) = self.tab_mut(id) {
                    t.set_entries(Err("Password needed: File › Change Password… to enter it.".into()), show_hidden);
                }
                self.ask_password(name, save);
            }
            return;
        }
        // A tab showing a search's finds runs the search again.
        if let Some((query, generation, stop)) = self.tab_mut(id).and_then(|t| t.search_again()) {
            let Some(query) = search::Query::new(&query) else { return };
            self.jobs.spawn_with("search", move |h| {
                let found = &mut |items| h.send(Msg::Found { tab: id, generation, items });
                let result = worker::search(rc.as_ref(), &at, &query, &stop, found);
                h.send(Msg::Searched { tab: id, generation, result });
            });
            return;
        }
        self.jobs.spawn("list", move || Msg::Listed { tab: id, generation, result: worker::list(rc.as_ref(), &at) });
    }

    /// The bucket picker's list for the tab shown on side `side`: the buckets of its connection when that keeps its
    /// files in buckets, `None` for any other tab. The buckets its top level listed, and those it was told of (the
    /// bucket it was made with, the one it was last in, the one shown), so a key that may not list them still offers
    /// those.
    fn bucket_list(&self, side: usize) -> Option<Vec<String>> {
        let at = &self.pane(side).at;
        let name = at.remote_name()?;
        let kind = self.remotes.iter().find(|r| r.name == name).map(|r| r.kind.as_str())?;
        if !BUCKET_KINDS.contains(&kind) {
            return None;
        }
        let first = |p: &str| p.split('/').next().unwrap_or_default().to_string();
        let state = &self.state.value;
        let mut all: std::collections::BTreeSet<String> = self.buckets.get(name).into_iter().flatten().cloned().collect();
        all.extend([state.connection_home.get(name), state.connection_last.get(name), Some(&at.path)].into_iter().flatten().map(|p| first(p)));
        all.remove("");
        Some(all.into_iter().collect())
    }

    /// Lists the tab shown on side `side` if it never was: a tab restored at start is reached when first shown.
    fn list_if_new(&mut self, side: usize) {
        if !self.pane(side).listed {
            let id = self.pane(side).id;
            self.list(id);
        }
    }

    /// Shows `to` on side `side`: in the tab of its drive or connection (the shown tab first), else in a new tab.
    fn go(&mut self, side: usize, to: Location) {
        let to = to.on_a_drive(&self.home);
        // A path through an archive file (typed in the path bar) is a place inside the archive.
        let to = match to.is_local().then(|| archive::split_local(&worker::local_path(&to))).flatten() {
            Some((file, inner)) => Location::archive_root(&Location::local(&file)).join(&inner),
            None => to,
        };
        let s = &self.panes[side];
        let same = |t: &Pane| t.at.outer_is_local() == to.outer_is_local() && (to.outer_is_local() || t.at.fs == to.fs);
        let index = if same(s.cur()) { Some(s.current) } else { s.tab_for(&to) };
        let index = match index {
            Some(i) => i,
            None => {
                let mut tab = self.new_tab(to.clone());
                tab.fallback = Some(pane::Fallback::Close);
                // A new tab takes its side's columns as they are arranged now.
                tab.columns = self.panes[side].cur().columns.clone();
                self.panes[side].tabs.push(tab);
                self.panes[side].tabs.len() - 1
            }
        };
        // A place that opens in another tab (another drive or a connection) takes the keyboard there.
        if index != self.panes[side].current {
            self.panes[side].tabs[index].focus();
        }
        self.panes[side].current = index;
        let tab = &mut self.panes[side].tabs[index];
        tab.go(to);
        let id = tab.id;
        self.list(id);
    }

    /// Lists again every tab that shows one of `changed`.
    fn refresh_where(&mut self, changed: &[Location]) {
        let ids: Vec<u64> = self.tabs().filter(|t| changed.contains(&t.at)).map(|t| t.id).collect();
        self.relist_tabs(&ids);
    }

    fn relist_tabs(&mut self, ids: &[u64]) {
        for &id in ids {
            if let Some(t) = self.tab_mut(id) {
                t.generation += 1;
            }
            self.list(id);
        }
    }

    /// Opens the password prompt for `remote`, unless another dialog is open.
    fn ask_password(&mut self, remote: String, save: bool) {
        let Some(spec) = self.state.value.secrets.get(&remote) else { return };
        if self.modal.is_none() {
            let keys = spec.keys.iter().map(|k| (k.key.clone(), k.password));
            self.modal = Some(Modal::Unlock(Box::new(Unlock::new(remote, keys, save))));
        }
    }

    /// Lists again the tabs showing `remote`.
    fn relist(&mut self, remote: &str) {
        let ids: Vec<u64> = self.tabs().filter(|t| t.at.remote_name() == Some(remote)).map(|t| t.id).collect();
        self.relist_tabs(&ids);
    }

    fn load_remotes(&self) {
        if let Some(rc) = self.rc() {
            self.jobs.spawn("remotes", move || Msg::Remotes(rc.remotes().map_err(|e| e.to_string())));
        }
    }

    /// [`say`](Self::say), and the same in a popup: for what answers something the user just did (an action refused, a
    /// file that cannot be opened, an operation that failed), which a line in the status bar is easy to miss. A
    /// dialog already open keeps its place: the message is then in the status bar only.
    fn tell(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        self.say(text.clone(), error);
        if self.modal.is_none() {
            self.modal = Some(Modal::Notice { text, error });
        }
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        if error {
            log::warn!("{text}");
        }
        self.message = Some((text, error));
    }

    /// Asks to install rclone; `why` says what needed it.
    fn offer_install(&mut self, why: impl Into<String>) {
        self.offered_install = true;
        self.modal = Some(Modal::InstallRclone { why: why.into(), winget: install::winget_available() });
    }

    fn require_rclone(&mut self) -> Option<Rc> {
        let rc = self.rc();
        if rc.is_none() {
            match &self.rclone {
                Rclone::Starting => self.say("rclone is still starting. Try again in a moment.", false),
                Rclone::Installing(_) => self.say("rclone is being installed. Try again once it is ready.", false),
                Rclone::Missing(_) => {
                    // The command carries on once rclone is installed.
                    self.resume = self.running.clone();
                    self.offer_install("This needs rclone, which is not installed.");
                }
                Rclone::Ready(_) => unreachable!(),
            }
        }
        rc
    }

    /// Installs rclone and starts it: with winget where there is one, else (or when winget fails) by downloading the
    /// release from rclone.org.
    fn install_rclone(&mut self) {
        self.rclone = Rclone::Installing("Getting rclone…".into());
        self.task = Some(RcloneTask::Install);
        let how = self.start_settings();
        let dir = how.downloaded.clone();
        self.jobs.spawn_with("install rclone", move |h| {
            let mut winget_failed = None;
            if install::winget_available() {
                h.send(Msg::Installing("Installing rclone with winget…".into()));
                match install::install_with_winget() {
                    Ok(()) if find_rclone().is_some() => return h.send(Msg::Daemon(start_rclone(&how))),
                    Ok(()) => winget_failed = Some("winget installed rclone, but it was not found".to_string()),
                    Err(e) => winget_failed = Some(e.to_string()),
                }
                log::warn!("{}; downloading from rclone.org", winget_failed.as_deref().unwrap_or(""));
            }
            let got = install::download(&dir, &mut |p| h.send(Msg::Installing(progress_text(p)))).map_err(|e| match &winget_failed {
                Some(w) => format!("{w}; download from rclone.org: {e}"),
                None => e.to_string(),
            });
            h.send(Msg::Daemon(got.and_then(|_| start_rclone(&how))));
        });
    }

    /// Copies (or moves) the active pane's picked entries into the other pane's folder.
    fn transfer(&mut self, mv: bool) {
        let (src, dst) = (self.pane(self.active), self.pane(1 - self.active));
        let picked: Vec<(Location, bool)> = src.picked().iter().map(|e| (src.at.join(&e.name), e.is_dir)).collect();
        if picked.is_empty() {
            return self.tell("Select files to copy first.", false);
        }
        if src.at == dst.at {
            return self.tell("Both panes show the same folder.", true);
        }
        let to_dir = dst.at.clone();
        self.send_to(picked, &to_dir, mv);
    }

    /// Copies (or moves) each of `items` (a path and whether it is a folder) into the folder `to_dir`, under its own
    /// name, as one transfer each.
    fn send_to(&mut self, items: Vec<(Location, bool)>, to_dir: &Location, mv: bool) {
        if items.is_empty() {
            return;
        }
        let Some(rc) = self.require_rclone() else { return };
        for (from, is_dir) in items {
            let to = to_dir.join(from.name());
            self.start_transfer(&rc, from, to, is_dir, mv);
        }
    }

    /// One transfer of `from` to `to` in the queue.
    fn start_transfer(&mut self, rc: &Rc, from: Location, to: Location, is_dir: bool, mv: bool) {
        let id = self.next_transfer;
        self.next_transfer += 1;
        self.transfers.push(Transfer::new(id, mv, from.clone(), to.clone(), is_dir));
        let rc = rc.clone();
        self.jobs.spawn_with("transfer", move |h| worker::transfer(h, rc, id, from, to, is_dir, mv));
        self.state.value.hide_transfers = false;
    }

    /// Asks for the name of a new archive in side `side`'s folder: an empty one, or (`add`) one holding the picked
    /// items. The name starts as what it holds and the format's extension `ext`, made unique in the folder.
    fn ask_archive(&mut self, side: usize, add: bool, ext: &str) {
        let pane = self.pane(side);
        let (inside, taken) = (pane.at.clone(), pane.names());
        let items: Vec<(Location, bool)> = if add { pane.picked().iter().map(|e| (inside.join(&e.name), e.is_dir)).collect() } else { Vec::new() };
        if add && items.is_empty() {
            return self.tell("Select the files to add to an archive.", false);
        }
        let stem = match items.as_slice() {
            // One file: its name without its extension; one folder: its name.
            [(one, is_dir)] if !is_dir => one.name().rsplit_once('.').map_or(one.name(), |(s, _)| s).to_string(),
            [(one, _)] => one.name().to_string(),
            [] => i18n::tr("New Archive"),
            _ => Some(inside.name()).filter(|n| !n.is_empty() && !n.contains(['/', '\\', ':'])).map_or_else(|| i18n::tr("Archive"), str::to_string),
        };
        let name = unique_name(&taken, &stem, ext);
        self.modal = Some(Modal::NewArchive { inside, name, taken, items });
    }

    /// Opens Synchronize Folders for `from` onto `to` and starts their comparison, the dry run it shows.
    fn plan_sync(&mut self, from: Location, to: Location) {
        if let Some(why) = worker::sync_refusal(&from, &to) {
            return self.tell(why, true);
        }
        let Some(rc) = self.require_rclone() else { return };
        self.modal = Some(Modal::Sync(Box::new(dialogs::SyncDialog { from: from.clone(), to: to.clone(), plan: None })));
        self.jobs.spawn("sync plan", move || Msg::SyncPlanned { result: worker::plan_sync(&rc, &from, &to), from, to });
    }

    /// Extract Here (into the archive's folder) or Extract to Folder (into a folder named after the archive beside it),
    /// for each picked archive: everything in it, as one transfer.
    fn extract(&mut self, into_folder: bool) {
        let archives: Vec<Location> =
            self.picked_items().into_iter().filter(|(at, e)| !e.is_dir && !at.is_archive() && archive::kind_of(at.name()).is_some()).map(|(at, _)| at).collect();
        if archives.is_empty() {
            return self.tell("Select an archive to extract.", false);
        }
        let Some(rc) = self.require_rclone() else { return };
        for at in archives {
            let folder = at.parent().unwrap_or_else(|| at.clone());
            let to = if into_folder { folder.join(archive::stem(at.name())) } else { folder };
            self.start_transfer(&rc, Location::archive_root(&at), to, true, false);
        }
    }

    /// Carries out files dropped on a pane: rows dragged from a pane move (copy with Ctrl, Option on macOS), files from
    /// outside the app are copied.
    fn dropped(&mut self, drop: dnd::Drop) {
        let sources = drop.sources();
        self.send_to(sources, &drop.into, !drop.copy);
    }

    /// The active pane's picked entries with their locations.
    fn picked_items(&self) -> Vec<(Location, model::FileEntry)> {
        let p = self.pane(self.active);
        p.picked().iter().map(|e| (p.at.join(&e.name), (*e).clone())).collect()
    }

    /// Open: a folder opens in the pane, files in the system's app for them.
    fn open_picked(&mut self) {
        let picked = self.picked_items();
        match picked.as_slice() {
            [] => self.tell("Select a file to open.", false),
            [(at, e)] if e.is_dir => self.go(self.active, at.clone()),
            // An archive opens as a folder (not one inside another archive: that one opens in its app).
            [(at, _)] if self.opens_archives(at) => self.go(self.active, Location::archive_root(at)),
            items => {
                for (at, e) in items.iter().cloned() {
                    if !e.is_dir {
                        self.open_file(at);
                    }
                }
            }
        }
    }

    /// Whether the file `at` opens as a folder: an archive, with the setting on, not itself inside another archive.
    fn opens_archives(&self, at: &Location) -> bool {
        !self.state.value.archives_as_files && !at.is_archive() && archive::kind_of(at.name()).is_some()
    }

    /// Opens the file `at` in the system's app for it; a remote file is copied to a local file first.
    fn open_file(&mut self, at: Location) {
        if at.is_local() {
            return self.open_path(&worker::local_path(&at));
        }
        let Some(rc) = self.copy_rc(&at) else { return };
        self.jobs.spawn("open", move || Msg::Fetched { result: worker::local_copy(rc.as_ref(), &at), with: None });
    }

    /// For a file to copy to this computer before opening it: the rclone client a file on a connection needs, `None`
    /// for one in a local archive, which needs none; the outer `None` when rclone is needed and missing. Says what
    /// it is doing.
    fn copy_rc(&mut self, at: &Location) -> Option<Option<Rc>> {
        if at.outer_is_local() {
            return Some(self.rc());
        }
        let rc = self.require_rclone()?;
        self.say(format!("Downloading “{}” to open it…", at.name()), false);
        Some(Some(rc))
    }

    /// Open With: the file `at` in the app picked, or the system's chooser; a remote file is downloaded first.
    fn open_with(&mut self, at: Location, how: pane::OpenWith) {
        if at.is_local() {
            return self.open_path_with(&worker::local_path(&at), &how);
        }
        let Some(rc) = self.copy_rc(&at) else { return };
        self.jobs.spawn("open with", move || Msg::Fetched { result: worker::local_copy(rc.as_ref(), &at), with: Some(how) });
    }

    fn open_path_with(&mut self, path: &Path, how: &pane::OpenWith) {
        let result = match how {
            pane::OpenWith::App(id) => match openwith::app(id) {
                Some(app) => openwith::launch(&app, path),
                None => Err(std::io::Error::other(crate::i18n::tr(&format!("{id} is no longer installed")))),
            },
            pane::OpenWith::Chooser => openwith::system_chooser(path),
        };
        if let Err(e) = result {
            self.say(format!("Cannot open {}: {e}", path.display()), true);
        }
    }

    fn open_path(&mut self, path: &Path) {
        if let Err(e) = prefs::open_url(&path.to_string_lossy()) {
            self.say(format!("Cannot open {}: {e}", path.display()), true);
        }
    }

    /// Preview: the picked file's text in a dialog, editable for a local text file.
    fn preview_picked(&mut self) {
        let picked = self.picked_items();
        let [(at, e)] = picked.as_slice() else { return self.tell("Select one file to preview.", false) };
        if e.is_dir {
            return self.tell("Select a file to preview.", false);
        }
        let rc = self.rc();
        if !at.outer_is_local() && rc.is_none() {
            self.require_rclone();
            return;
        }
        let at = at.clone();
        self.modal = Some(Modal::Preview(Box::new(dialogs::Preview::loading(at.clone()))));
        self.jobs.spawn("preview", move || Msg::Previewed { result: worker::read_text(rc.as_ref(), &at), at });
    }

    /// Properties of the picked entries, or of the folder the pane shows when `folder` or when nothing is picked.
    fn properties(&mut self, folder: bool) {
        let mut items = if folder { Vec::new() } else { self.picked_items() };
        if items.is_empty() {
            let at = self.pane(self.active).at.clone();
            let modified = at.is_local().then(|| std::fs::metadata(worker::local_path(&at)).and_then(|m| m.modified()).ok()).flatten();
            let name = if at.path.is_empty() { at.shown() } else { at.name().to_string() };
            items.push((at, model::FileEntry { name, is_dir: true, size: None, modified: modified.map(chrono::DateTime::<chrono::Local>::from), ..Default::default() }));
        }
        let dirs: Vec<Location> = items.iter().filter(|(_, e)| e.is_dir).map(|(l, _)| l.clone()).collect();
        let rc = self.rc();
        if !dirs.is_empty() && (rc.is_some() || dirs.iter().all(Location::outer_is_local)) {
            self.jobs.spawn("size", move || Msg::Sized { result: worker::size_of(rc.as_ref(), &dirs), at: dirs });
        }
        // The panes' icon for a single item; a folder's for several with a folder among them, else a file's.
        let icon = match items.as_slice() {
            [(at, e)] => self.icons.of(e, &at.parent().unwrap_or_else(|| at.clone())),
            _ if items.iter().any(|(_, e)| e.is_dir) => gui::ui::primitives::IconSpec::svg(IconId::new("folder")),
            _ => gui::ui::primitives::IconSpec::svg(IconId::new("file")),
        };
        self.modal = Some(Modal::Properties(Box::new(dialogs::Properties { items, folders: None, icon })));
    }

    /// Shows the picked entry (or the pane's folder) in the system's file manager.
    fn reveal(&mut self, folder: bool) {
        let p = self.pane(self.active);
        let at = match p.picked().first() {
            Some(e) if !folder => p.at.join(&e.name),
            _ => p.at.clone(),
        };
        if !at.is_local() {
            return self.tell("Only files on this computer can be shown in the file manager.", false);
        }
        let path = worker::local_path(&at);
        if let Err(e) = prefs::reveal(&path) {
            self.say(format!("Cannot open {}: {e}", path.display()), true);
        }
    }

    fn run_op(&mut self, op: Op) {
        let rc = self.rc();
        if op.touched().iter().any(|l| !l.outer_is_local()) && rc.is_none() {
            self.require_rclone();
            return;
        }
        self.jobs.spawn("op", move || Msg::Done { what: op.describe(), result: op.run(rc.as_ref()), refresh: op.touched() });
    }

    /// The tabs showing the folder `at` is in select it once their listing holds it: a folder, file or archive just
    /// made, or an item renamed.
    fn select_when_made(&mut self, at: &Location) {
        let Some(folder) = at.parent() else { return };
        for side in &mut self.panes {
            for tab in side.tabs.iter_mut().filter(|t| t.at == folder) {
                tab.select_when_listed(at.name());
            }
        }
    }

    fn act(&mut self, action: Action) {
        match &action {
            Action::Mkdir(at) | Action::NewFile(at) | Action::MakeArchive { at, .. } | Action::Rename { to: at, .. } => self.select_when_made(at),
            _ => {}
        }
        match action {
            Action::Mkdir(at) => self.run_op(Op::Mkdir(at)),
            Action::Rename { from, to, is_dir } => self.run_op(Op::Rename { from, to, is_dir }),
            Action::Delete(items) => self.run_op(Op::Delete(items)),
            Action::InstallRclone => self.install_rclone(),
            Action::Save { at, bytes } => self.run_op(Op::Save { at, bytes }),
            Action::OpenFile(at) => self.open_file(at),
            Action::PlanSync { from, to } => self.plan_sync(from, to),
            Action::NewFile(at) => {
                let rc = if at.outer_is_local() { self.rc() } else {
                    let Some(rc) = self.require_rclone() else { return };
                    Some(rc)
                };
                let folder = at.parent().unwrap_or_else(|| at.clone());
                self.jobs.spawn("new file", move || Msg::Done { what: format!("Create file “{}”", at.name()), result: worker::new_file(rc.as_ref(), &at), refresh: vec![folder] });
            }
            Action::MakeArchive { at, items } => {
                let remote = !at.outer_is_local() || items.iter().any(|(l, _)| !l.outer_is_local());
                let rc = if remote {
                    let Some(rc) = self.require_rclone() else { return };
                    Some(rc)
                } else {
                    self.rc()
                };
                let folder = at.parent().unwrap_or_else(|| at.clone());
                self.say(format!("Creating “{}”…", at.name()), false);
                self.jobs.spawn("archive", move || Msg::Done {
                    what: format!("Create archive “{}”", at.name()),
                    result: worker::make_archive(rc.as_ref(), &at, &items),
                    refresh: vec![folder],
                });
            }
            Action::Sync { from, to } => {
                let Some(rc) = self.require_rclone() else { return };
                let id = self.next_transfer;
                self.next_transfer += 1;
                let mut t = Transfer::new(id, false, from.clone(), to.clone(), true);
                t.sync = true;
                self.transfers.push(t);
                self.jobs.spawn_with("sync", move |h| worker::transfer_sync(h, rc, id, from, to));
                self.state.value.hide_transfers = false;
            }
            Action::CreateRemote { name, kind, mut parameters, mut secrets, save, two_factor, start } => {
                if let Some(rc) = self.rc() {
                    // A service that signs in through the browser: rclone opens its page; the connection is made once
                    // the sign-in is finished there.
                    let sign_in = dialogs::BROWSER_SIGN_IN.contains(&kind.as_str()) && !parameters.contains_key("token");
                    let binary = match &self.rclone {
                        Rclone::Ready(d) => Some(d.binary().to_owned()),
                        _ => None,
                    };
                    if sign_in {
                        self.say("Sign in and allow access in the browser page that opened; the connection is made then.", false);
                    }
                    self.jobs.spawn("connect", move || {
                        // Filen's rclone back end needs an API key: without one given, sign in for it, so the key goes to
                        // the keyring with the password.
                        if let Err(e) = filen_api_key(&kind, &parameters, &mut secrets, two_factor.as_deref()) {
                            return Msg::RemoteCreated { name, spec: SecretSpec::of(&secrets, save), start, result: Err(e) };
                        }
                        if sign_in && let Some(binary) = &binary {
                            match cyberdog_rclone::authorize::authorize(binary, &kind, cyberdog_rclone::authorize::SIGN_IN_TIME) {
                                Ok(token) => {
                                    parameters.insert("token".into(), serde_json::Value::String(token));
                                }
                                Err(e) => return Msg::RemoteCreated { name, spec: SecretSpec::of(&secrets, save), start, result: Err(e.to_string()) },
                            }
                        }
                        let mut spec = SecretSpec::of(&secrets, save);
                        let result = (|| {
                            rc.create_remote(&name, &kind, parameters).map_err(|e| e.to_string())?;
                            if secrets.is_empty() {
                                return Ok(None);
                            }
                            rc.set_secrets(&name, &secrets).map_err(|e| e.to_string())?;
                            Ok(save.then(|| secrets::save_all(&name, &secrets)).and_then(Result::err).map(|e| {
                                spec.keyring = false;
                                format!("Password not saved ({e}); it will be asked next time.")
                            }))
                        })();
                        Msg::RemoteCreated { name, spec, start, result }
                    });
                }
            }
            Action::UpdateRemote { name, parameters, secrets, save, start } => {
                // The bucket is Cyberdog's own setting: kept at once, whatever rclone answers about the rest.
                if let Some(start) = start {
                    if start.is_empty() {
                        self.state.value.connection_home.remove(&name);
                    } else {
                        self.state.value.connection_home.insert(name.clone(), start);
                    }
                    self.save_state();
                }
                if let Some(rc) = self.rc() {
                    let old = self.state.value.secrets.get(&name).cloned();
                    self.jobs.spawn("update", move || {
                        let mut spec = None;
                        let result = (|| {
                            if !parameters.is_empty() {
                                rc.update_remote(&name, parameters).map_err(|e| e.to_string())?;
                            }
                            if secrets.is_empty() {
                                return Ok(None);
                            }
                            // The secrets typed anew, with the stored ones that were not.
                            let all = merged_secrets(old.as_ref().and_then(|s| s.load(&name)).unwrap_or_default(), secrets);
                            rc.set_secrets(&name, &all).map_err(|e| e.to_string())?;
                            let mut s = SecretSpec::of(&all, save);
                            let warning = save.then(|| secrets::save_all(&name, &all)).and_then(Result::err).map(|e| {
                                s.keyring = false;
                                format!("Password not saved ({e}); it will be asked next time.")
                            });
                            spec = Some(s);
                            Ok(warning)
                        })();
                        Msg::RemoteUpdated { name, spec, result }
                    });
                } else if let Some(Modal::Connect(c)) = &mut self.modal {
                    // The form stays open for rclone's answer; without rclone there is none to wait for.
                    c.failed(i18n::tr("rclone is not running, so the connection cannot be saved."));
                }
            }
            Action::Unlock { remote, secrets, save } => {
                if let Some(rc) = self.rc() {
                    self.jobs.spawn("unlock", move || {
                        let result = rc.set_secrets(&remote, &secrets).map_err(|e| e.to_string()).map(|()| {
                            save.then(|| secrets::save_all(&remote, &secrets)).and_then(Result::err).map(|e| format!("Password not saved: {e}"))
                        });
                        let keyring = save && matches!(result, Ok(None));
                        Msg::Unlocked { remote, keyring, result }
                    });
                }
            }
            Action::DeleteRemote(name) => {
                if let Some(rc) = self.rc() {
                    // The connection's tabs close with it.
                    for side in &mut self.panes {
                        let ids: Vec<u64> = side.tabs.iter().filter(|t| t.at.remote_name() == Some(name.as_str())).map(|t| t.id).collect();
                        ids.into_iter().for_each(|id| side.close(id));
                    }
                    (0..2).for_each(|side| self.list_if_new(side));
                    let spec = self.state.value.secrets.remove(&name);
                    self.state.value.connection_home.remove(&name);
                    self.state.value.connection_last.remove(&name);
                    if self.state.value.last_connection.as_deref() == Some(name.as_str()) {
                        self.state.value.last_connection = None;
                    }
                    self.save_state();
                    self.jobs.spawn("disconnect", move || {
                        rc.forget_secrets(&name);
                        for k in spec.iter().flat_map(|s| &s.keys) {
                            secrets::delete(&name, &k.key);
                        }
                        Msg::RemoteChanged { what: String::new(), result: rc.delete_remote(&name).map_err(|e| e.to_string()) }
                    });
                }
            }
        }
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Daemon(Ok(d)) => {
                // Only a change asked for in Preferences is reported; starting up quietly is the usual case.
                match self.task.take() {
                    Some(RcloneTask::Uninstall) => self.say("rclone uninstalled; another copy of it is in use", false),
                    Some(_) => self.say(format!("rclone {} ready", d.version()), false),
                    None => {}
                }
                self.rclone = Rclone::Ready(d);
                self.load_remotes();
                // The connections' settings name an S3 connection's provider, whose logo the pickers show.
                self.load_configs();
                let rc = self.rc();
                // Passwords saved in the keyring go to the rclone client before any remote is listed.
                let saved: Vec<(String, SecretSpec)> = self.state.value.secrets.iter().filter(|(_, s)| s.keyring).map(|(n, s)| (n.clone(), s.clone())).collect();
                if let (Some(rc), false) = (rc.clone(), saved.is_empty()) {
                    self.keyring_loading = true;
                    self.jobs.spawn("keyring", move || {
                        for (name, spec) in saved {
                            if let Some(found) = spec.load(&name)
                                && let Err(e) = rc.set_secrets(&name, &found)
                            {
                                log::warn!("{name}: {e}");
                            }
                        }
                        Msg::SecretsLoaded
                    });
                }
                self.jobs.spawn("providers", move || Msg::Providers(rc.map(|rc| rc.providers().map_err(|e| e.to_string())).unwrap_or(Ok(Vec::new()))));
                if let Some(rc) = self.rc() {
                    self.jobs.spawn("config path", move || Msg::ConfigPath(rc.config_path().map_err(|e| e.to_string())));
                }
                // The connection tabs that asked to list do now; the others when they are shown.
                let remote: Vec<u64> = self.tabs().filter(|t| !t.at.is_local() && t.listed).map(|t| t.id).collect();
                self.relist_tabs(&remote);
                // What asked for rclone carries on (opening the New Connection dialog, say).
                if let Some(id) = self.resume.take() {
                    self.deferred.push(id);
                }
            }
            Msg::ConfigPath(Ok(path)) => self.rclone_config = Some(path),
            Msg::Configs(Ok(configs)) => self.configs = configs,
            Msg::Configs(Err(e)) => self.say(format!("Cannot read the connections' settings: {e}"), true),
            Msg::RemoteUpdated { name, spec, result } => match result {
                Ok(warning) => {
                    if let Some(spec) = spec {
                        self.state.value.secrets.insert(name.clone(), spec);
                    }
                    self.save_state();
                    self.load_remotes();
                    self.load_configs();
                    self.relist(&name);
                    self.say(format!("Connection “{name}” saved"), false);
                    if let Some(w) = warning {
                        self.say(w, true);
                    }
                    // Saved: back to the connection's details in Manage Connections.
                    if matches!(self.modal, Some(Modal::Connect(_))) {
                        self.from_connections = false;
                        self.open_connections(Some(name));
                    }
                }
                Err(e) => match &mut self.modal {
                    Some(Modal::Connect(c)) => c.failed(e),
                    _ => self.tell(e, true),
                },
            },
            Msg::Icon { key, pixels } => self.icons.arrived(&self.ctx, key, pixels),
            Msg::ConfigPath(Err(e)) => log::warn!("rclone config path: {e}"),
            Msg::Daemon(Err(e)) => {
                let task = self.task.take();
                let after_install = task == Some(RcloneTask::Install);
                if task == Some(RcloneTask::Uninstall) {
                    self.offered_install = true;
                }
                self.say(format!("rclone unavailable: {e}"), true);
                self.rclone = Rclone::Missing(e.clone());
                let remote: Vec<u64> = self.tabs().filter(|t| !t.at.is_local()).map(|t| t.id).collect();
                self.relist_tabs(&remote);
                if self.modal.is_none() && (after_install || !self.offered_install) {
                    let why = if after_install { format!("Installing rclone failed: {e}.") } else { "rclone is not installed.".to_string() };
                    self.offer_install(why);
                }
            }
            Msg::Release { result, manual } => self.release_found(result, manual),
            Msg::PreviewLoaded { target, result } => self.preview.loaded(&self.ctx, target, result),
            Msg::Fetched { result: Ok(path), with: None } => self.open_path(&path),
            Msg::Fetched { result: Ok(path), with: Some(how) } => self.open_path_with(&path, &how),
            Msg::Fetched { result: Err(e), .. } => self.tell(format!("Cannot open the file: {e}"), true),
            Msg::Previewed { at, result } => {
                if let Some(Modal::Preview(p)) = self.modal.as_mut()
                    && p.at == at
                {
                    p.loaded(result);
                }
            }
            Msg::Sized { at, result } => {
                if let Some(Modal::Properties(p)) = self.modal.as_mut()
                    && p.items.iter().filter(|(_, e)| e.is_dir).map(|(l, _)| l).eq(at.iter())
                {
                    p.folders = Some(result);
                }
            }
            Msg::UpdateProgress(text) => {
                if let Some(prompt) = self.update.as_mut() {
                    prompt.stage = dialogs::UpdateStage::Working(text);
                }
            }
            Msg::Updated(result) => {
                if let Some(prompt) = self.update.as_mut() {
                    prompt.stage = match result {
                        Ok(exe) => dialogs::UpdateStage::Installed(exe),
                        Err(e) => dialogs::UpdateStage::Failed(e),
                    };
                    self.update_hidden = false;
                }
            }
            Msg::Wsl(found) => {
                self.wsl = found;
                self.drives = drives::with_wsl(drives::local(&self.home), &self.wsl);
            }
            Msg::Installing(text) => {
                if let Rclone::Installing(t) = &mut self.rclone {
                    *t = text;
                }
            }
            Msg::Remotes(Ok(r)) => self.remotes = r,
            Msg::Remotes(Err(e)) => self.say(format!("Cannot read the rclone configuration: {e}"), true),
            Msg::Providers(Ok(p)) => self.providers = p,
            Msg::Providers(Err(e)) => self.say(format!("Cannot read the rclone services: {e}"), true),
            Msg::Listed { tab, generation, result } => {
                let show_hidden = self.state.value.show_hidden;
                let Some(t) = self.tab_mut(tab).filter(|t| t.generation == generation) else { return };
                let place = t.at.clone();
                let result = result.map_err(|e| explain_listing_error(&place, e));
                // The top level of a bucketed connection is its buckets: the bucket picker offers them. A tab that
                // first lists inside a bucket asks for them once, in the background.
                if let (Ok(entries), Some(name)) = (&result, place.remote_name())
                    && self.remotes.iter().any(|r| r.name == name && BUCKET_KINDS.contains(&r.kind.as_str()))
                {
                    if place.path.is_empty() && place.inner.is_none() {
                        self.buckets.insert(name.to_string(), bucket_names(entries));
                    } else if !self.buckets.contains_key(name)
                        && let Some(rc) = self.rc()
                    {
                        self.buckets.insert(name.to_string(), Vec::new());
                        let (remote, top) = (name.to_string(), Location::new(&place.fs, ""));
                        self.jobs.spawn("buckets", move || Msg::Buckets { remote, result: worker::list(Some(&rc), &top) });
                    }
                }
                if result.is_ok() {
                    remember_recent(&mut self.state.value.recent, &place);
                }
                if result.is_ok()
                    && let Some(name) = place.remote_name().filter(|_| place.inner.is_none())
                {
                    self.state.value.connection_last.insert(name.to_string(), place.path.clone());
                }
                let Some(t) = self.tab_mut(tab) else { return };
                let at = t.at.shown();
                let Some((fallback, e)) = t.set_entries(result, show_hidden) else { return };
                // A place that does not list is left again, with the reason, so the pane never sits empty there.
                self.tell(format!("Cannot open “{at}”: {e}"), true);
                match fallback {
                    pane::Fallback::Back(back, row) => {
                        self.tab_mut(tab).expect("the tab just listed").return_to(back, row);
                        self.list(tab);
                    }
                    pane::Fallback::Close => {
                        for side in &mut self.panes {
                            side.close(tab);
                        }
                        (0..2).for_each(|side| self.list_if_new(side));
                    }
                }
            }
            // A key that may not list its buckets leaves the picker with the buckets it was told of.
            Msg::Buckets { remote, result: Ok(entries) } => {
                self.buckets.insert(remote, bucket_names(&entries));
            }
            Msg::Buckets { remote, result: Err(e) } => log::info!("{remote}: the buckets do not list: {e}"),
            Msg::Found { tab, generation, items } => {
                let show_hidden = self.state.value.show_hidden;
                if let Some(t) = self.tab_mut(tab).filter(|t| t.generation == generation && t.searching().is_some()) {
                    t.add_finds(items, show_hidden);
                }
            }
            Msg::Searched { tab, generation, result } => {
                let show_hidden = self.state.value.show_hidden;
                let Some(t) = self.tab_mut(tab).filter(|t| t.generation == generation && t.searching().is_some()) else { return };
                let capped = result.as_ref().is_ok_and(|c| *c);
                match result {
                    Ok(_) => t.finish_search(),
                    Err(e) => {
                        t.set_entries(Err(e), show_hidden);
                    }
                }
                if capped {
                    self.say(format!("Showing the first {} items found.", search::MOST), false);
                }
            }
            Msg::Folders { tab, at, result } => {
                let show_hidden = self.state.value.show_hidden;
                let folders = result.map(|entries| {
                    let mut names: Vec<String> = entries.into_iter().filter(|e| e.is_dir && (show_hidden || !e.is_hidden())).map(|e| e.name).collect();
                    names.sort_by_key(|n| n.to_lowercase());
                    names
                });
                if let Some(t) = self.tab_mut(tab) {
                    t.address.listed(at, folders);
                }
            }
            Msg::Done { what, result, refresh } => {
                match result {
                    Ok(()) => self.say(format!("{what}: done"), false),
                    Err(e) => self.tell(format!("{what} failed: {e}"), true),
                }
                self.refresh_where(&refresh);
            }
            Msg::SecretsLoaded => {
                self.keyring_loading = false;
                let remote: Vec<u64> = self.tabs().filter(|t| !t.at.is_local() && t.listed).map(|t| t.id).collect();
                for id in remote {
                    self.list(id);
                }
            }
            Msg::RemoteCreated { name, spec, start, result } => match result {
                Ok(warning) => {
                    if let Some(start) = start {
                        self.state.value.connection_home.insert(name.clone(), start);
                        self.save_state();
                    }
                    if !spec.keys.is_empty() {
                        self.state.value.secrets.insert(name.clone(), spec);
                        self.save_state();
                    }
                    self.handle(Msg::RemoteChanged { what: name, result: Ok(()) });
                    if let Some(w) = warning {
                        self.say(w, true);
                    }
                }
                Err(e) => self.handle(Msg::RemoteChanged { what: name, result: Err(e) }),
            },
            Msg::Unlocked { remote, keyring, result } => match result {
                Ok(warning) => {
                    if let Some(spec) = self.state.value.secrets.get_mut(&remote)
                        && spec.keyring != keyring
                    {
                        spec.keyring = keyring;
                        self.save_state();
                    }
                    if let Some(w) = warning {
                        self.say(w, true);
                    }
                    self.relist(&remote);
                }
                Err(e) => self.say(format!("{remote}: {e}"), true),
            },
            Msg::RemoteChanged { what, result } => match result {
                Ok(()) => {
                    self.load_remotes();
                    self.load_configs();
                    if matches!(self.modal, Some(Modal::Connect(_))) {
                        self.modal = None;
                        self.from_connections = false;
                    }
                    if !what.is_empty() {
                        self.say(format!("Connection “{what}” created"), false);
                        self.state.value.last_connection = Some(what.clone());
                        let at = self.connection_opens(&format!("{what}:"));
                        self.go(self.active, at);
                    } else {
                        self.say("Connection deleted", false);
                    }
                }
                Err(e) => match &mut self.modal {
                    Some(Modal::Connect(c)) => c.failed(e),
                    _ => self.say(e, true),
                },
            },
            Msg::SyncPlanned { from, to, result } => {
                // Only for the dialog still asking about these folders (not one swapped or closed since).
                if let Some(Modal::Sync(d)) = self.modal.as_mut()
                    && d.from == from
                    && d.to == to
                {
                    d.plan = Some(result);
                }
            }
            Msg::Transfer { id, update } => {
                let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) else { return };
                if t.apply(update) {
                    let mut changed = vec![t.to.parent().unwrap_or_else(|| t.to.clone())];
                    if t.mv {
                        changed.push(t.from.parent().unwrap_or_else(|| t.from.clone()));
                    }
                    let summary = match &t.state {
                        transfers::State::Failed(e) => (format!("“{}” failed: {e}", t.name), true),
                        _ if t.sync => (format!("Synchronized “{}”", t.name), false),
                        _ => (format!("{} “{}”", if t.mv { "Moved" } else { "Copied" }, t.name), false),
                    };
                    let synced = t.sync.then(|| t.to.clone());
                    self.say(summary.0, summary.1);
                    self.refresh_where(&changed);
                    // A sync changes the destination folder itself and anything below it: every tab showing one of them
                    // lists again.
                    if let Some(dest) = synced {
                        let under = |at: &Location| {
                            let (a, d) = (at.display(), dest.display());
                            a == d || a.starts_with(&format!("{}/", d.trim_end_matches('/')))
                        };
                        let ids: Vec<u64> = self.tabs().filter(|tab| tab.at.fs == dest.fs && under(&tab.at)).map(|tab| tab.id).collect();
                        self.relist_tabs(&ids);
                    }
                }
            }
        }
    }

    fn stop(&mut self, id: u64) {
        let Some(t) = self.transfers.iter_mut().find(|t| t.id == id && t.active()) else { return };
        t.stopped();
        if let (Some(job), Some(rc)) = (t.job, self.rc()) {
            self.jobs.spawn("stop", move || Msg::Done { what: "Stop transfer".into(), result: rc.stop_job(job).map_err(|e| e.to_string()), refresh: Vec::new() });
        }
    }

    fn save_state(&mut self) {
        // A tab inside an archive is kept as the folder the archive is in: the next start opens that folder, not the
        // archive again.
        let kept = |at: &Location| if at.is_archive() { at.archive_file().parent().unwrap_or_else(|| at.archive_file()) } else { at.clone() };
        let side = |s: &Tabs| SideState { tabs: s.tabs.iter().map(|t| kept(&t.at)).collect(), current: s.current, columns: Some(s.cur().columns.clone()) };
        self.state.value.sides = Some([side(&self.panes[0]), side(&self.panes[1])]);
        self.state.value.left = None;
        self.state.value.right = None;
        self.state.value.active = self.active;
        if let Err(e) = self.state.save() {
            log::warn!("saving state: {e}");
        }
    }
}

impl App {
    /// What Preferences shows about rclone now.
    fn rclone_info(&self) -> RcloneInfo {
        let not_installed = cyberdog_rclone::Error::NotInstalled.to_string();
        let (version, binary, busy, error) = match &self.rclone {
            Rclone::Starting => (None, None, Some("Starting…".to_string()), None),
            Rclone::Ready(d) => (Some(d.version().to_string()), Some(d.binary().to_owned()), None, None),
            Rclone::Missing(e) => (None, None, None, Some(e.clone())),
            Rclone::Installing(step) => (None, None, Some(step.clone()), None),
        };
        RcloneInfo {
            running: version.is_some(),
            version,
            binary: binary.map(|b| {
                let source = self.source_of(&b);
                (b, source)
            }),
            config: self.rclone_config.clone(),
            connections: self.remotes.len(),
            missing: error.as_deref() == Some(not_installed.as_str()),
            error,
            busy: busy.or_else(|| self.task.is_some().then(|| "Working…".to_string())),
            winget: cfg!(windows),
        }
    }

    /// Who installed the rclone at `binary`.
    fn source_of(&self, binary: &Path) -> Source {
        if self.state.value.rclone_program.as_deref() == Some(binary) {
            Source::Other
        } else if binary.starts_with(&self.rclone_dir) {
            Source::Downloaded
        } else if install::is_winget_copy(binary) {
            Source::Winget
        } else {
            Source::Other
        }
    }

    /// The settings Preferences edits, as they are in force.
    fn settings(&self) -> prefs::Settings {
        let v = &self.state.value;
        prefs::Settings {
            show_hidden: v.show_hidden,
            appearance: self.mode,
            program: v.rclone_program.clone(),
            config: v.rclone_config_file.clone(),
            language: v.language.clone(),
            check_updates: !v.skip_update_check,
            open_archives: !v.archives_as_files,
            date_format: v.date_format.clone(),
            graphics: gui::ui::shell::app::Graphics::from_key(&v.graphics),
            close_to_tray: v.close_to_tray,
        }
    }

    /// Shows the tray icon while the setting asks for it, and removes it once it does not.
    fn sync_tray(&mut self) {
        if !self.state.value.close_to_tray {
            self.tray = None;
        } else if self.tray.is_none() {
            match INFO.icon.ok_or_else(|| "the app has no icon".to_string()).and_then(|png| tray::Tray::new(&self.ctx, png, INFO.name)) {
                Ok(tray) => self.tray = Some(tray),
                Err(e) => log::warn!("cannot show the tray icon: {e}"),
            }
        }
    }

    /// Shows the window again, from the tray.
    fn show_window(&self) {
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Answers what the tray icon asked for.
    fn tray_actions(&mut self) {
        while let Some(action) = self.tray.as_ref().and_then(tray::Tray::take) {
            match action {
                tray::TrayAction::Open => self.show_window(),
                tray::TrayAction::CheckUpdates => {
                    self.show_window();
                    self.check_updates(true);
                }
                tray::TrayAction::Quit => {
                    self.quitting = true;
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn start_settings(&self) -> StartRclone {
        StartRclone {
            downloaded: self.rclone_dir.clone(),
            program: self.state.value.rclone_program.clone(),
            config: self.state.value.rclone_config_file.clone(),
        }
    }

    /// Stops the rclone in use (if any), runs `work` in the background, then starts rclone again.
    fn rework_rclone(&mut self, task: RcloneTask, step: &str, work: impl FnOnce(&skeleton_ui::core::JobHandle<Msg>) -> Result<(), String> + Send + 'static) {
        // Dropping the daemon stops rclone, so its program can be replaced or removed.
        self.rclone = Rclone::Installing(step.to_string());
        self.rclone_config = None;
        self.task = Some(task);
        let how = self.start_settings();
        self.jobs.spawn_with("rclone task", move |h| {
            let result = work(&h).and_then(|()| start_rclone(&how));
            h.send(Msg::Daemon(result));
        });
    }

    /// Asks GitHub for the latest release in the background; `manual` reports the answer even when there is nothing new.
    fn check_updates(&mut self, manual: bool) {
        if manual {
            self.say("Checking for updates…", false);
        }
        self.jobs.spawn("update check", move || Msg::Release { result: update::latest(), manual });
    }

    fn release_found(&mut self, result: Result<update::Release, String>, manual: bool) {
        log::debug!("update check: {:?}", result.as_ref().map(|r| r.version));
        match result {
            Ok(release) if update::is_newer(release.version, update::CURRENT) => {
                // A skipped version is not offered again at start-up; asking for it is another matter.
                let skipped = self.state.value.skipped_version.as_deref() == Some(release.version.to_string().as_str());
                let busy = self.update.as_ref().is_some_and(|u| !matches!(u.stage, dialogs::UpdateStage::Offer));
                if (manual || !skipped) && !busy {
                    let exe = update::current_exe().ok();
                    let managed = exe.as_deref().and_then(update::managed_by);
                    let command = exe.as_deref().and_then(|exe| update::update_command(exe, &release));
                    self.update = Some(Box::new(dialogs::UpdatePrompt { release, stage: dialogs::UpdateStage::Offer, managed, command, copied: false }));
                }
            }
            Ok(_) if manual => self.say(format!("Cyberdog {} is the latest version.", update::CURRENT), false),
            Ok(_) => {}
            Err(e) if manual => self.tell(format!("Cannot check for updates: {e}"), true),
            Err(e) => log::info!("update check: {e}"),
        }
    }

    fn update_answer(&mut self, answer: dialogs::UpdateAnswer) {
        use dialogs::{UpdateAnswer, UpdateStage};
        let Some(prompt) = self.update.as_mut() else { return };
        match answer {
            UpdateAnswer::Install => {
                prompt.stage = UpdateStage::Working("Downloading Cyberdog…".into());
                let release = prompt.release.clone();
                self.jobs.spawn_with("update", move |h| {
                    let result = update::install(&release, &mut |p| h.send(Msg::UpdateProgress(update_progress_text(p))));
                    h.send(Msg::Updated(result));
                });
            }
            UpdateAnswer::Skip => {
                self.state.value.skipped_version = Some(prompt.release.version.to_string());
                self.save_state();
                self.update = None;
            }
            // Hidden while it downloads: the install goes on and its result brings the prompt back.
            UpdateAnswer::Later if matches!(prompt.stage, UpdateStage::Working(_)) => self.update_hidden = true,
            UpdateAnswer::Later => self.update = None,
            UpdateAnswer::Notes => {
                let page = prompt.release.page.clone();
                if let Err(e) = prefs::open_url(&page) {
                    self.tell(format!("Cannot open {page}: {e}"), true);
                }
            }
            UpdateAnswer::Restart => {
                let UpdateStage::Installed(exe) = &prompt.stage else { return };
                let exe = exe.clone();
                self.save_state();
                match update::relaunch(&exe) {
                    Ok(()) => std::process::exit(0),
                    Err(e) => self.say(format!("Cannot open {}: {e}", exe.display()), true),
                }
            }
            // The prompt copies the command itself.
            UpdateAnswer::Copy => {}
        }
    }

    /// Carries out what Preferences asked.
    fn set_show_hidden(&mut self, show: bool) {
        self.state.value.show_hidden = show;
        self.panes.iter_mut().flat_map(|s| s.tabs.iter_mut()).for_each(|p| p.refilter(show));
    }

    fn prefs_action(&mut self, action: PrefsAction) {
        match action {
            PrefsAction::Close => self.modal = None,
            PrefsAction::CheckUpdates => self.check_updates(true),
            PrefsAction::Apply(new) => {
                let old = self.settings();
                if new.show_hidden != old.show_hidden {
                    self.set_show_hidden(new.show_hidden);
                }
                if new.appearance != old.appearance {
                    self.mode_request = Some(new.appearance);
                }
                if new.language != old.language {
                    i18n::set(&self.ctx, HOST_INFO, new.language.as_deref());
                    self.state.value.language = new.language.clone();
                }
                self.state.value.skip_update_check = !new.check_updates;
                self.state.value.archives_as_files = !new.open_archives;
                if new.date_format != old.date_format {
                    datetime::set(&new.date_format);
                    self.state.value.date_format = new.date_format.clone();
                }
                self.state.value.close_to_tray = new.close_to_tray;
                self.sync_tray();
                // The window opens with it next time; Auto is saved as nothing.
                self.state.value.graphics = match new.graphics {
                    gui::ui::shell::app::Graphics::Auto => String::new(),
                    g => g.key().to_string(),
                };
                let restart = new.program != old.program || new.config != old.config;
                self.state.value.rclone_program = new.program;
                self.state.value.rclone_config_file = new.config;
                self.save_state();
                if restart {
                    self.rework_rclone(RcloneTask::Restart, "Restarting rclone…", |_| Ok(()));
                }
            }
            PrefsAction::InstallWinget => self.rework_rclone(RcloneTask::Install, "Installing rclone with winget…", |_| {
                install::install_with_winget().map_err(|e| e.to_string())
            }),
            PrefsAction::Download => {
                let dir = self.rclone_dir.clone();
                self.rework_rclone(RcloneTask::Install, "Getting rclone…", move |h| {
                    install::download(&dir, &mut |p| h.send(Msg::Installing(progress_text(p)))).map(|_| ()).map_err(|e| e.to_string())
                });
            }
            PrefsAction::Update => match self.rclone_info().binary.map(|(_, s)| s) {
                Some(Source::Winget) => self.rework_rclone(RcloneTask::Update, "Updating rclone with winget…", |_| {
                    install::upgrade_with_winget().map_err(|e| e.to_string())
                }),
                Some(Source::Downloaded) => {
                    let dir = self.rclone_dir.clone();
                    self.rework_rclone(RcloneTask::Update, "Updating rclone…", move |h| {
                        install::download(&dir, &mut |p| h.send(Msg::Installing(progress_text(p)))).map(|_| ()).map_err(|e| e.to_string())
                    });
                }
                _ => self.say("Update this rclone where it was installed.", false),
            },
            PrefsAction::Uninstall => match self.rclone_info().binary {
                Some((_, Source::Winget)) => self.rework_rclone(RcloneTask::Uninstall, "Uninstalling rclone with winget…", |_| {
                    install::uninstall_with_winget().map_err(|e| e.to_string())
                }),
                Some((path, Source::Downloaded)) => self.rework_rclone(RcloneTask::Uninstall, "Uninstalling rclone…", move |_| {
                    std::fs::remove_file(&path).map_err(|e| format!("cannot remove {}: {e}", path.display()))
                }),
                _ => self.say("Remove this rclone where it was installed.", false),
            },
            PrefsAction::Start => self.rework_rclone(RcloneTask::Restart, "Starting rclone…", |_| Ok(())),
            PrefsAction::Reveal(p) => {
                if let Err(e) = prefs::reveal(&p) {
                    self.say(format!("Cannot open {}: {e}", p.display()), true);
                }
            }
        }
    }
}

/// A connection's secrets after an edit: the `typed` ones, and the `stored` ones not typed again.
fn merged_secrets(stored: Vec<cyberdog_rclone::Secret>, typed: Vec<cyberdog_rclone::Secret>) -> Vec<cyberdog_rclone::Secret> {
    let mut all: Vec<_> = stored.into_iter().filter(|s| !typed.iter().any(|t| t.key == s.key)).collect();
    all.extend(typed);
    all
}

/// The folder to show on the connection `fs` (`name:`): the one in `last` for it when given, else its start in
/// `home` (a bucket), else its top.
/// The rclone services whose top level is buckets (or containers): their tabs pick a bucket as a local tab picks a
/// drive.
const BUCKET_KINDS: [&str; 7] = ["s3", "b2", "google cloud storage", "azureblob", "swift", "oracleobjectstorage", "qingstor"];

/// The most places the address bar's recent list keeps for one connection (or for the local disks).
const RECENT_MOST: usize = 15;

/// The key a place's recent list is kept under: its connection's name, `local` for this computer's disks.
fn recent_key(at: &Location) -> String {
    at.remote_name().map_or_else(|| "local".to_string(), str::to_string)
}

/// Puts `at` first in its connection's recent list, once, keeping the newest [`RECENT_MOST`].
fn remember_recent(recent: &mut BTreeMap<String, Vec<Location>>, at: &Location) {
    // Folders only: a place inside an archive is the archive file's.
    if at.is_archive() {
        return;
    }
    let list = recent.entry(recent_key(at)).or_default();
    list.retain(|l| l != at);
    list.insert(0, at.clone());
    list.truncate(RECENT_MOST);
}

/// The buckets among a bucketed connection's top-level entries.
fn bucket_names(entries: &[model::FileEntry]) -> Vec<String> {
    entries.iter().filter(|e| e.is_dir && e.name != model::PARENT).map(|e| e.name.clone()).collect()
}

fn connection_place(fs: &str, home: &BTreeMap<String, String>, last: Option<&BTreeMap<String, String>>) -> Location {
    let name = fs.strip_suffix(':').unwrap_or(fs);
    let path = last.and_then(|l| l.get(name)).or_else(|| home.get(name)).cloned().unwrap_or_default();
    Location::new(fs, path)
}

/// A listing's error, with what to do when it is a connection's bucket list that the key may not read (an S3 or B2
/// key limited to some buckets, as Cloudflare R2's often are): type a bucket into the path bar.
fn explain_listing_error(at: &Location, error: String) -> String {
    let e = error.to_ascii_lowercase();
    let bucket_list = e.contains("listbuckets") || e.contains("list_buckets");
    let refused = ["accessdenied", "access denied", "403", "unauthorized", "not allowed"].iter().any(|w| e.contains(w));
    match at.remote_name() {
        Some(name) if at.path.is_empty() && at.inner.is_none() && bucket_list && refused => {
            // One line, as the status bar shows one: what to do, not rclone's request trace (that goes to the log).
            log::warn!("{name}: listing the buckets was refused: {error}");
            i18n::tr("this key may not list its buckets. Type a bucket's name into the path bar, such as “/my-bucket”; the connection then opens there.")
        }
        _ => error,
    }
}

/// For a new Filen connection with no API key among its `secrets`: signs in to Filen with its email and password (and
/// `two_factor`) and adds the key Filen answers with. Any other connection, or one with a key, is left as it is.
fn filen_api_key(kind: &str, parameters: &serde_json::Map<String, serde_json::Value>, secrets: &mut Vec<cyberdog_rclone::Secret>, two_factor: Option<&str>) -> Result<(), String> {
    if kind != "filen" || secrets.iter().any(|s| s.key == "api_key") {
        return Ok(());
    }
    let email = parameters.get("email").and_then(|v| v.as_str()).unwrap_or_default();
    let password = secrets.iter().find(|s| s.key == "password").map(|s| s.value.as_str()).unwrap_or_default();
    if email.is_empty() || password.is_empty() {
        return Err(i18n::tr("Enter the Filen account's email and password."));
    }
    let key = cyberdog_rclone::filen::api_key(email, password, two_factor).map_err(|e| e.to_string())?;
    secrets.push(cyberdog_rclone::Secret { key: "api_key".into(), value: key, password: true });
    Ok(())
}

/// One side's saved tabs as they reopen: the local tab's place (the first tab, when it is a folder here or in an archive
/// here; a folder saved as `/` moves to the home drive on Windows, where `/` names no drive), the connection tabs in
/// order with one per connection, and the tab to show, kept within the tabs there will be.
fn reopened(saved: SideState, home: &Path) -> (Option<Location>, Vec<Location>, usize) {
    let mut local = None;
    let mut connections: Vec<Location> = Vec::new();
    for (i, at) in saved.tabs.into_iter().enumerate() {
        if i == 0 && at.outer_is_local() {
            local = Some(at.on_a_drive(home));
        } else if !at.outer_is_local() && !connections.iter().any(|c| c.fs == at.fs) {
            connections.push(at);
        }
    }
    let current = saved.current.min(connections.len());
    (local, connections, current)
}

/// A location as a user writes it: a local path on disk, else `remote:path`.
fn path_text(at: &Location) -> String {
    at.shown()
}

/// The update prompt's text for a step of the download.
fn update_progress_text(p: update::Progress) -> String {
    match p {
        update::Progress::Downloading { done, total: Some(total) } => {
            format!("Downloading Cyberdog: {} of {}", model::human_size(done), model::human_size(total))
        }
        update::Progress::Downloading { done, total: None } => format!("Downloading Cyberdog: {}", model::human_size(done)),
        update::Progress::Verifying => "Checking the download…".into(),
    }
}

/// The status bar's text for a step of the rclone download.
fn progress_text(p: install::Progress) -> String {
    match p {
        install::Progress::Checking => "Finding the current rclone release…".into(),
        install::Progress::Downloading { done, total: Some(total) } => {
            format!("Downloading rclone: {} of {}", model::human_size(done), model::human_size(total))
        }
        install::Progress::Downloading { done, total: None } => format!("Downloading rclone: {}", model::human_size(done)),
        install::Progress::Verifying => "Checking the rclone download…".into(),
    }
}

/// `stem` and `ext` as a name not in `taken`: as it is, else with ` (2)`, ` (3)`… before the extension.
fn unique_name(taken: &[String], stem: &str, ext: &str) -> String {
    let mut name = format!("{stem}{ext}");
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("{stem} ({n}){ext}");
        n += 1;
    }
    name
}

/// egui's own look (light or dark) set to the theme's, judged by the brightness of its window surface: the plain egui
/// parts (the text editor, its menus, the panels' highlights) then match the toolkit's.
fn follow_theme(ui: &Ui) {
    let fill = StyleCx::of_env(ui.ctx(), &Env::of(ui)).surface(gui::ui::style::SurfaceKind::Background).fill;
    let light = 0.299 * f32::from(fill.r()) + 0.587 * f32::from(fill.g()) + 0.114 * f32::from(fill.b());
    let dark = light < 128.0;
    if ui.ctx().global_style().visuals.dark_mode != dark {
        ui.ctx().set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });
    }
}

/// A dragged edge between two areas, `rect` its grip: the resize cursor over it, a line while it is hovered or
/// dragged, and how far it moved this frame (across for a `vertical` edge, down otherwise) and whether the drag ended.
fn splitter(ui: &mut Ui, id: &str, rect: egui::Rect, vertical: bool) -> (f32, bool) {
    // The body is laid out in measuring passes before the real one. The grip takes part in the real pass only: a
    // measuring pass would apply the drag again and register the grip a second time at the place the first moved it
    // to, which egui reports as a second use of its id.
    if gui::ui::runtime::measure::active(ui.ctx()) {
        return (0.0, false);
    }
    let r = ui.interact(rect, egui::Id::unique(id), egui::Sense::drag());
    let active = r.hovered() || r.dragged();
    if active {
        ui.ctx().set_cursor_icon(if vertical { egui::CursorIcon::ResizeColumn } else { egui::CursorIcon::ResizeRow });
        let stroke = egui::Stroke::new(2.0, ui.visuals().selection.stroke.color);
        if vertical {
            ui.painter().vline(rect.center().x, rect.y_range(), stroke);
        } else {
            ui.painter().hline(rect.x_range(), rect.center().y, stroke);
        }
    }
    let delta = r.drag_delta();
    (if vertical { delta.x } else { delta.y }, r.drag_stopped())
}

impl App {
    /// The two sides and, below them, the transfer queue.
    fn panes_and_queue(&mut self, ui: &mut Ui) {
        let show_queue = !self.state.value.hide_transfers;
        let show_preview = self.state.value.show_preview;
        let full = ui.available_size();
        let queue_h = match (show_queue, self.transfers.is_empty()) {
            (false, _) => 0.0,
            (true, true) => 64.0,
            (true, false) => (full.y * 0.28).clamp(120.0, 260.0),
        };
        // The preview needs room for a picture as well as its lines.
        let queue_h = if show_preview { queue_h.max((full.y * 0.32).clamp(200.0, 340.0)) } else { queue_h };
        // A height dragged by hand wins, kept within what leaves the panes usable.
        let queue_h = match self.state.value.bottom_height {
            Some(h) if queue_h > 0.0 => h.clamp(64.0, (full.y - 160.0).max(64.0)),
            _ => queue_h,
        };
        let mut outs = [pane::PaneOutput::default(), pane::PaneOutput::default()];
        let mut tab_outs = [pane::TabsOutput::default(), pane::TabsOutput::default()];
        let mut drops = Vec::new();
        let open_archives = !self.state.value.archives_as_files;
        let buckets = [self.bucket_list(0), self.bucket_list(1)];
        let recent = [0, 1].map(|i| self.state.value.recent.get(&recent_key(&self.pane(i).at)).cloned().unwrap_or_default());
        let (remotes, drives, home, active, icons) = (&self.remotes, &self.drives, &self.home, self.active, &mut self.icons);
        let configs = &self.configs;
        let panes_bottom = ui.allocate_ui(egui::vec2(full.x, full.y - queue_h), |ui| {
            let mut divider = None;
            // The gap between the panes: the divider in its middle with the same room on either side of it.
            let spacing = ui.spacing().item_spacing.x;
            ui.spacing_mut().item_spacing.x = PANE_GAP;
            ui.columns(2, |cols| {
                for (i, (col, side)) in cols.iter_mut().zip(self.panes.iter_mut()).enumerate() {
                    col.spacing_mut().item_spacing.x = spacing;
                    let name = if i == 0 { "left" } else { "right" };
                    // Files dropped anywhere over the side that a folder row does not take go into the folder it
                    // shows. Registered before the tabs and the table, so a folder row, registered after, wins.
                    if !gui::ui::runtime::measure::active(col.ctx()) {
                        use gui::ui::runtime::drag::{DropZone, OsFiles, zone_target};
                        let target = dnd::PaneTarget { folder: &side.cur().at, rect: col.max_rect() };
                        let zone = DropZone::new(col.layer_id(), target.rect);
                        drops.extend(zone_target::<dnd::FileDrag, _>(col, egui::Id::unique(("cyberdog.pane_drop", i)), zone, &target));
                        drops.extend(zone_target::<OsFiles, _>(col, egui::Id::unique(("cyberdog.pane_os_drop", i)), zone, &target));
                    }
                    // A row's highlight and the table's edges stay inside the side's own column.
                    let clip = col.clip_rect().intersect(col.max_rect());
                    col.set_clip_rect(clip);
                    tab_outs[i] = side.show_tabs(col, name, drives, remotes, configs);
                    side.cur_mut().open_archives = open_archives;
                    outs[i] = side.cur_mut().show(col, name, i == active, drives, buckets[i].as_deref(), home, icons, &recent[i]);
                }
                divider = Some((cols[0].max_rect().right() + cols[1].max_rect().left()) / 2.0);
            });
            // A divider between the panes, through the gap egui leaves between the columns, in the same look as the
            // toolkit's bar edges.
            if let Some(x) = divider {
                let rect = ui.min_rect();
                let env = Env::of(ui);
                let look = StyleCx::of_env(ui.ctx(), &env).rule(RuleKind::Divider);
                let stroke = egui::Stroke::new(look.width.points(ui.ctx().pixels_per_point()), look.color);
                ui.painter().vline(x, rect.y_range(), stroke);
            }
        })
        .response
        .rect
        .bottom();
        // File-type icons first seen this frame load in the background, one job for the lot.
        let wanted = self.icons.take_wanted();
        if !wanted.is_empty() {
            let dir = self.icon_dir.clone();
            self.jobs.spawn_with("icons", move |h| {
                for key in wanted {
                    let pixels = icons::look_up(&key, &dir);
                    h.send(Msg::Icon { key, pixels });
                }
            });
        }
        for (i, tabs) in tab_outs.into_iter().enumerate() {
            if tabs.touched {
                self.active = i;
            }
            if let Some(index) = tabs.select.and_then(|id| self.panes[i].index_of(id)) {
                self.panes[i].current = index;
                self.panes[i].cur_mut().focus();
                self.list_if_new(i);
            }
            if let Some(id) = tabs.close {
                self.panes[i].close(id);
                self.list_if_new(i);
            }
            match tabs.open.as_deref() {
                Some(pane::NEW_CONNECTION) => self.command(cmd::CONNECT, ui.ctx()),
                Some(fs) if self.require_rclone().is_some() => {
                    let at = self.connection_opens(fs);
                    self.go(i, at);
                }
                Some(_) | None => {}
            }
        }
        for (i, out) in outs.into_iter().enumerate() {
            if out.touched {
                self.active = i;
            }
            if let Some(side) = out.switch {
                let to = if side == pane::Side::Left { 0 } else { 1 };
                self.active = to;
                let pane = self.pane_mut(to);
                pane.focus();
                pane.select_first_if_none();
            }
            if let Some(to) = out.navigate {
                self.go(i, to);
            }
            if out.home {
                let at = &self.pane(i).at;
                let to = if at.is_local() { Location::local(&self.home) } else { self.connection_home(&at.fs) };
                self.go(i, to);
            }
            if out.refresh {
                let id = self.pane(i).id;
                self.relist_tabs(&[id]);
            }
            if let Some(query) = out.search {
                let id = self.pane(i).id;
                if !query.is_empty() {
                    self.pane_mut(i).start_search(query);
                    self.list(id);
                } else if self.pane(i).searching().is_some() {
                    self.pane_mut(i).end_search();
                    self.relist_tabs(&[id]);
                }
            }
            let tab = self.pane(i).id;
            for at in out.list_folders {
                let rc = self.rc();
                self.jobs.spawn("folders", move || Msg::Folders { tab, result: worker::list(rc.as_ref(), &at), at });
            }
            if out.delete {
                self.command(cmd::DELETE, ui.ctx());
            }
            if let Some(file) = out.open {
                self.open_file(file);
            }
            if let Some((file, how)) = out.open_with {
                self.open_with(file, how);
            }
            if let Some((add, ext)) = out.archive {
                self.ask_archive(i, add, ext);
            }
            drops.extend(out.drops);
        }
        for drop in drops {
            self.dropped(drop);
        }
        if show_preview {
            // The file under the active pane's cursor; loads start only once it rests (`preview::Preview::follow`).
            let pane = self.pane(self.active);
            let (at, entry) = (pane.at.clone(), pane.cursor_entry().cloned());
            if let Some(target) = self.preview.follow(ui.ctx(), &at, entry.as_ref()) {
                let rc = self.rc();
                self.jobs.spawn("preview", move || Msg::PreviewLoaded { result: preview::load_any(rc.as_ref(), &target), target });
            }
        }
        // The queue and the preview share the bottom: the preview a column at the end edge, the queue the rest.
        let bottom = ui.available_rect_before_wrap();
        // The edge between the panes and the bottom drags to share the height.
        if show_queue || show_preview {
            let y = (panes_bottom + bottom.min.y) / 2.0;
            let edge = egui::Rect::from_x_y_ranges(bottom.x_range(), y - 4.0..=y + 4.0);
            let (moved, done) = splitter(ui, "cyberdog.split_bottom", edge, false);
            if moved != 0.0 {
                self.state.value.bottom_height = Some((queue_h - moved).clamp(64.0, (full.y - 160.0).max(64.0)));
            }
            if done {
                self.save_state();
            }
        }
        let preview_w = if show_queue {
            let fit = |w: f32| w.clamp(200.0, (bottom.width() - 240.0).max(200.0));
            let w = fit(self.state.value.preview_width.unwrap_or((bottom.width() * 0.3).clamp(260.0, 440.0)));
            if show_preview {
                // The edge between the transfers and the preview drags to share the width.
                let x = bottom.max.x - w - 3.0;
                let edge = egui::Rect::from_x_y_ranges(x - 4.0..=x + 4.0, bottom.y_range());
                let (moved, done) = splitter(ui, "cyberdog.split_preview", edge, true);
                if moved != 0.0 {
                    self.state.value.preview_width = Some(fit(w - moved));
                }
                if done {
                    self.save_state();
                }
            }
            w
        } else {
            bottom.width()
        };
        if show_preview {
            // The panes' icon of what the preview shows: the entry under the cursor, else the pane's folder.
            let pane = self.pane(self.active);
            let (at, entry) = (pane.at.clone(), pane.cursor_entry().cloned());
            let icon = match &entry {
                Some(e) => self.icons.of(e, &at),
                None => self.icons.of(&model::FileEntry { name: at.name().to_string(), is_dir: true, size: None, modified: None, ..Default::default() }, &at),
            };
            let rect = egui::Rect::from_min_max(egui::pos2(bottom.max.x - preview_w, bottom.min.y), bottom.max);
            ui.scope_builder(egui::UiBuilder::new().id_salt("preview").max_rect(rect), |ui| self.preview.show(ui, &icon));
        }
        if show_queue {
            let rect = if show_preview { egui::Rect::from_min_max(bottom.min, egui::pos2(bottom.max.x - preview_w - 6.0, bottom.max.y)) } else { bottom };
            let q = ui.scope_builder(egui::UiBuilder::new().id_salt("transfers").max_rect(rect), |ui| transfers::show(ui, &self.transfers)).inner;
            for id in q.stop {
                self.stop(id);
            }
            if q.clear {
                self.transfers.retain(Transfer::active);
            }
            if let Some(id) = q.remove {
                self.transfers.retain(|t| t.id != id || t.active());
            }
            if let Some(t) = q.open.and_then(|id| self.transfers.iter().find(|t| t.id == id)) {
                let to = t.to.clone();
                self.open_file(to);
            }
            if let Some(t) = q.show.and_then(|id| self.transfers.iter().find(|t| t.id == id)) {
                // A local copy shows in the system's file manager; one on a connection in the active pane.
                let (to, folder) = (t.to.clone(), t.to.parent().unwrap_or_else(|| t.to.clone()));
                if to.is_local() && t.state == transfers::State::Done {
                    let path = worker::local_path(&to);
                    if let Err(e) = prefs::reveal(&path) {
                        self.say(format!("Cannot open {}: {e}", path.display()), true);
                    }
                } else {
                    self.go(self.active, folder);
                }
            }
        }
    }
}

impl SkeletonApp for App {
    fn info(&self) -> &AppInfo {
        &INFO
    }

    fn menus(&self) -> Vec<&'static str> {
        vec!["File", "Edit", "View", "Go", "Transfer", "Help"]
    }

    fn commands(&self) -> Vec<CommandSpec> {
        use cmd::*;
        vec![
            CommandSpec::new(CONNECT, "New Connection…").menu(&["File"]).shortcut("Cmd+K"),
            CommandSpec::new(CONNECTIONS, "Manage Connections…").menu(&["File"]),
            CommandSpec::new(PASSWORD, "Change Password…").menu(&["File"]),
            CommandSpec::new(DELETE_REMOTE, "Delete Connection…").menu(&["File"]),
            CommandSpec::new(CLOSE_TAB, "Close Tab").menu(&["File"]).shortcut("Cmd+W").separated(),
            // In the files' right-click menu, not the menu bar: they act on the file or folder clicked.
            CommandSpec::new(OPEN, "Open"),
            CommandSpec::new(PREVIEW, "Preview").shortcut("F3"),
            CommandSpec::new(REVEAL, "Show in File Manager"),
            CommandSpec::new(REVEAL_FOLDER, "Open Folder in File Manager"),
            CommandSpec::new(COPY_PATH, "Copy Path"),
            CommandSpec::new(PROPERTIES, "Properties…").shortcut("Alt+Enter"),
            CommandSpec::new(FOLDER_PROPERTIES, "Folder Properties…"),
            CommandSpec::new(EXTRACT_HERE, "Extract Here"),
            CommandSpec::new(EXTRACT_FOLDER, "Extract to Folder"),
            CommandSpec::new(COPY, "Copy to Other Pane").menu(&["Edit"]).shortcut("F6"),
            CommandSpec::new(MOVE, "Move to Other Pane").menu(&["Edit"]).shortcut("Shift+F6"),
            CommandSpec::new(RENAME, "Rename…").menu(&["Edit"]).shortcut("F2").separated(),
            CommandSpec::new(MKDIR, "New Folder…").menu(&["Edit"]).shortcut("F7"),
            CommandSpec::new(NEW_FILE, "New File…").menu(&["Edit"]).shortcut("Shift+F4"),
            CommandSpec::new(DELETE, "Delete…").menu(&["Edit"]).shortcut("F8"),
            CommandSpec::new(SELECT_ALL, "Select All").menu(&["Edit"]).shortcut("Cmd+A").separated(),
            CommandSpec::new(SEARCH, "Search").menu(&["Edit"]).shortcut("Cmd+F"),
            CommandSpec::new(PREFERENCES, "Preferences…").menu(&["Edit"]).shortcut("Cmd+,").separated(),
            // F5 refreshes, as in file managers and browsers; Ctrl+R too (`body`).
            CommandSpec::new(REFRESH, "Refresh").menu(&["View"]).shortcut("F5"),
            CommandSpec::new(HIDDEN, "Show Hidden Files").menu(&["View"]).shortcut("Cmd+Shift+H"),
            CommandSpec::new(TRANSFERS, "Show Transfers").menu(&["View"]).shortcut("Cmd+T"),
            CommandSpec::new(PREVIEW_PANEL, "Show Preview").menu(&["View"]).shortcut("Cmd+Shift+P"),
            CommandSpec::new(UP, "Parent Folder").menu(&["Go"]).shortcut("Alt+Up"),
            CommandSpec::new(EDIT_PATH, "Edit Path").menu(&["Go"]).shortcut("Cmd+L"),
            CommandSpec::new(HOME, "Home Folder").menu(&["Go"]).shortcut("Alt+Home"),
            CommandSpec::new(OTHER, "Switch Pane").menu(&["Go"]).shortcut("Cmd+Shift+Tab").separated(),
            CommandSpec::new(SWAP, "Swap Panes").menu(&["Go"]).shortcut("Cmd+U"),
            CommandSpec::new(MIRROR, "Same Folder in Other Pane").menu(&["Go"]).shortcut("Cmd+="),
            CommandSpec::new(SYNC, "Synchronize Folders…").menu(&["Transfer"]),
            CommandSpec::new(STOP_ALL, "Stop All Transfers").menu(&["Transfer"]).separated(),
            CommandSpec::new(CLEAR, "Clear Finished").menu(&["Transfer"]),
            CommandSpec::new(CHECK_UPDATES, "Check for Updates…").menu(&["Help"]),
        ]
    }

    fn command(&mut self, id: &str, ctx: &egui::Context) {
        // Quit closes the window for good, also with the tray on: the close that follows is not hidden.
        if id == ids::QUIT {
            self.quitting = true;
            return;
        }
        if matches!(self.rclone, Rclone::Starting) {
            self.deferred.push(id.to_string());
            self.say("Waiting for rclone to start…", false);
            return;
        }
        let a = self.active;
        // A command that asks for rclone while it is missing runs again once rclone is installed.
        self.running = Some(id.to_string());
        match id {
            cmd::CONNECT => {
                if self.require_rclone().is_some() {
                    self.from_connections = false;
                    self.modal = Some(Modal::Connect(Box::new(Connect::new(self.remotes.iter().map(|r| r.name.clone()).collect()))));
                }
            }
            cmd::PREFERENCES => {
                self.modal = Some(Modal::Preferences(Box::new(Prefs::new(prefs::Category::General, self.settings()))));
            }
            cmd::CLOSE_TAB => {
                let id = self.pane(a).id;
                self.panes[a].close(id);
                self.list_if_new(a);
            }
            cmd::PASSWORD => match self.pane(a).at.remote_name().map(str::to_string) {
                Some(name) if self.state.value.secrets.contains_key(&name) => {
                    let save = self.state.value.secrets[&name].keyring;
                    self.ask_password(name, save);
                }
                Some(name) => self.say(format!("“{name}” keeps its password in the rclone configuration."), false),
                None => self.tell("Open a connection in the active pane first.", false),
            },
            cmd::DELETE_REMOTE => match self.pane(a).at.remote_name() {
                Some(name) => self.modal = Some(Modal::DeleteRemote { name: name.to_string() }),
                // A connection that cannot be opened is deleted from the list, without reaching its server.
                None => self.open_connections(None),
            },
            cmd::CONNECTIONS => {
                if self.require_rclone().is_some() {
                    // On the connection shown last, else the one in the active pane.
                    let current = self.state.value.last_connection.clone().or_else(|| self.pane(a).at.remote_name().map(str::to_string));
                    self.open_connections(current);
                }
            }
            cmd::COPY => self.transfer(false),
            cmd::MOVE => self.transfer(true),
            cmd::RENAME => {
                let picked: Vec<model::FileEntry> = self.pane(a).picked().into_iter().cloned().collect();
                if let [e] = picked.as_slice() {
                    let at = self.pane(a).at.clone();
                    let (taken, icon) = (self.pane(a).names(), self.icons.of(e, &at));
                    let kind = i18n::tr(&e.kind_text());
                    let about = e.size.filter(|_| !e.is_dir).map_or(kind.clone(), |s| format!("{kind} · {}", model::human_size(s)));
                    self.modal = Some(Modal::Rename { from: at.join(&e.name), is_dir: e.is_dir, name: at.join(&e.name).name().to_string(), taken, icon, about });
                } else {
                    self.tell("Select one item to rename.", false);
                }
            }
            cmd::MKDIR | cmd::NEW_FILE => {
                // A name to start from, made unique in the folder: typing replaces it, as it is selected.
                let file = id == cmd::NEW_FILE;
                let taken = self.pane(a).names();
                let name = if file { unique_name(&taken, &i18n::tr("New File"), ".txt") } else { unique_name(&taken, &i18n::tr("New Folder"), "") };
                self.modal = Some(Modal::NewFolder { inside: self.pane(a).at.clone(), name, taken, file });
            }
            cmd::DELETE => {
                let p = self.pane(a);
                let picked: Vec<model::FileEntry> = p.picked().into_iter().cloned().collect();
                let at = p.at.clone();
                let items: Vec<(Location, bool)> = picked.iter().map(|e| (at.join(&e.name), e.is_dir)).collect();
                // The card the dialog shows: one item as Rename shows it; several by their count, their kinds and size.
                let (icon, title, about) = match picked.as_slice() {
                    [] => return,
                    [e] => {
                        let kind = i18n::tr(&e.kind_text());
                        let about = e.size.filter(|_| !e.is_dir).map_or(kind.clone(), |s| format!("{kind} · {}", model::human_size(s)));
                        (self.icons.of(e, &at), e.name.clone(), about)
                    }
                    many => {
                        let folders = many.iter().filter(|e| e.is_dir).count() as u64;
                        let files = many.len() as u64 - folders;
                        let bytes: u64 = many.iter().filter_map(|e| e.size).sum();
                        let mut parts = Vec::new();
                        if files > 0 {
                            parts.push(i18n::tr(&i18n::count(files, "{n} file", "{n} files")));
                        }
                        if folders > 0 {
                            parts.push(i18n::tr(&i18n::count(folders, "{n} folder", "{n} folders")));
                        }
                        if bytes > 0 {
                            parts.push(model::human_size(bytes));
                        }
                        // The panes' icon of one of them: a folder's when there is one among them.
                        let shown = many.iter().find(|e| e.is_dir).unwrap_or(&many[0]);
                        let title = i18n::tr(&i18n::count(many.len() as u64, "{n} item", "{n} items"));
                        (self.icons.of(shown, &at), title, parts.join(" · "))
                    }
                };
                self.modal = Some(Modal::Delete { items, icon, title, about });
            }
            cmd::REFRESH => {
                self.load_remotes();
                // The WSL entries stay until `wsl.exe` names them again.
                self.drives = drives::with_wsl(drives::local(&self.home), &self.wsl);
                self.list_wsl();
                let shown = [self.pane(0).id, self.pane(1).id];
                self.relist_tabs(&shown);
            }
            cmd::HIDDEN => self.set_show_hidden(!self.state.value.show_hidden),
            cmd::TRANSFERS => self.state.value.hide_transfers = !self.state.value.hide_transfers,
            cmd::EDIT_PATH => self.pane_mut(a).address.edit(),
            cmd::SEARCH => self.pane_mut(a).focus_search(),
            cmd::UP => {
                if let Some(up) = self.pane(a).at.parent() {
                    self.go(a, up);
                }
            }
            cmd::HOME => {
                let at = &self.pane(a).at;
                let to = if at.is_local() { Location::local(&self.home) } else { self.connection_home(&at.fs) };
                self.go(a, to);
            }
            cmd::OTHER => self.active = 1 - a,
            cmd::SWAP => self.panes.swap(0, 1),
            cmd::MIRROR => self.go(1 - a, self.pane(a).at.clone()),
            cmd::STOP_ALL => {
                let ids: Vec<u64> = self.transfers.iter().filter(|t| t.active()).map(|t| t.id).collect();
                ids.into_iter().for_each(|id| self.stop(id));
            }
            cmd::CLEAR => self.transfers.retain(Transfer::active),
            cmd::SELECT_ALL => self.pane_mut(a).select_all(),
            cmd::OPEN => self.open_picked(),
            cmd::CHECK_UPDATES => self.check_updates(true),
            cmd::SYNC => {
                // The active pane's folder onto the other pane's.
                let (from, to) = (self.pane(self.active).at.clone(), self.pane(1 - self.active).at.clone());
                self.plan_sync(from, to);
            }
            cmd::EXTRACT_HERE => self.extract(false),
            cmd::EXTRACT_FOLDER => self.extract(true),
            cmd::PREVIEW_PANEL => {
                self.state.value.show_preview = !self.state.value.show_preview;
                self.save_state();
            }
            cmd::PREVIEW => self.preview_picked(),
            cmd::PROPERTIES => self.properties(false),
            cmd::FOLDER_PROPERTIES => self.properties(true),
            cmd::REVEAL => self.reveal(false),
            cmd::REVEAL_FOLDER => self.reveal(true),
            cmd::COPY_PATH => {
                let p = self.pane(a);
                let picked: Vec<String> = p.picked().iter().map(|e| path_text(&p.at.join(&e.name))).collect();
                let text = if picked.is_empty() { path_text(&p.at) } else { picked.join("\n") };
                ctx.copy_text(text);
                self.say("Path copied", false);
            }
            _ => {}
        }
        self.running = None;
    }

    fn update(&mut self, ctx: &egui::Context) {
        dnd::hand_out(ctx);
        self.tray_actions();
        for msg in self.jobs.drain() {
            self.handle(msg);
        }
        let ready = !matches!(self.rclone, Rclone::Starting) && (0..2).all(|i| self.pane(i).listing != pane::Listing::Loading);
        if ready && !self.deferred.is_empty() {
            for id in std::mem::take(&mut self.deferred) {
                self.command(&id, ctx);
            }
        }
    }

    fn has_toolbar(&self) -> bool {
        true
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        Bar::new("Toolbar", BarKind::Tool).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                // Icons from the toolkit's bundled set (Lucide by default), over the label, each in a colour of its own
                // that reads on light and dark bars.
                let buttons = [
                    (cmd::CONNECTIONS, "globe", "Connections", (66, 150, 230)),
                    (cmd::REFRESH, "refresh", "Refresh", (60, 170, 110)),
                    (cmd::COPY, "copy", "Copy", (70, 140, 220)),
                    (cmd::MOVE, "swap_horizontal", "Move", (150, 110, 220)),
                    (cmd::RENAME, "pencil", "Rename", (220, 150, 50)),
                    (cmd::MKDIR, "new_folder", "New Folder", (232, 176, 58)),
                    (cmd::DELETE, "trash", "Delete", (225, 85, 85)),
                ];
                for (id, icon, label, (r, g, b)) in buttons {
                    <Button as Props>::command(Button::new(i18n::tr(label)), CommandRef::new(id))
                        .icon(gui::ui::primitives::IconSpec::svg(IconId::new(icon)).data_color(icons::tint(r, g, b)))
                        .arrangement(Arrangement::Stacked)
                        .variant(Variant::GHOST)
                        .least_width(LeastWidth::DialogButton)
                        .show(ui);
                }
            });
        });
    }

    fn body(&mut self, ui: &mut Ui) {
        follow_theme(ui);
        // Ctrl+R refreshes as well as F5 (a command has one shortcut), while no dialog is open.
        if self.modal.is_none() && ui.input_mut(|i| i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::R))) {
            self.command(cmd::REFRESH, &ui.ctx().clone());
        }
        // Room between the panes and the window's left, right and bottom edges (the bottom one shows with the status bar hidden).
        egui::Frame::NONE.inner_margin(egui::Margin { left: 4, right: 4, top: 0, bottom: 4 }).show(ui, |ui| self.panes_and_queue(ui));
    }

    fn status(&mut self, ui: &mut Ui) {
        use gui::theme::variant::Tone;
        Row::new().show(ui, |ui, _| {
            Text::new(i18n::tr(&self.pane(self.active).summary())).show(ui);
            if let Some((text, error)) = &self.message {
                // Kept in English and shown in the language of the moment, so a switch of language reaches it.
                let mut t = Text::new(format!("|  {}", i18n::tr(text)));
                if *error {
                    t = t.tone(Tone::Bad);
                }
                t.show(ui);
            }
        });
    }

    fn overlays(&mut self, ui: &mut Ui) {
        // The update prompt waits for any other dialog to close.
        if self.modal.is_none()
            && !self.update_hidden
            && let Some(prompt) = self.update.as_mut()
            && let Some(answer) = prompt.show(ui)
        {
            self.update_answer(answer);
        }
        if matches!(self.modal, Some(Modal::Connections(_))) {
            let specs = self.state.value.secrets.clone();
            let info = connections::ConnectionsInfo {
                remotes: &self.remotes,
                configs: &self.configs,
                specs: &specs,
                providers: &self.providers,
                rclone: self.rc().is_some(),
            };
            let Some(Modal::Connections(c)) = &mut self.modal else { return };
            let action = ui.push_id(("cyberdog.modal", "connections"), |ui| c.show(ui, &info)).inner;
            if let Some(shown) = c.selected().filter(|s| self.state.value.last_connection.as_deref() != Some(*s)) {
                self.state.value.last_connection = Some(shown.to_string());
            }
            if let Some(action) = action {
                self.connections_action(action);
            }
            return;
        }
        if matches!(self.modal, Some(Modal::Preferences(_))) {
            let info = self.rclone_info();
            let Some(Modal::Preferences(p)) = &mut self.modal else { return };
            for action in ui.push_id(("cyberdog.modal", "preferences"), |ui| p.show(ui, &info)).inner {
                self.prefs_action(action);
            }
            return;
        }
        let Some(modal) = self.modal.as_mut() else { return };
        // Each kind of dialog in its own id scope (see `Modal::kind`).
        let (providers, icons) = (&self.providers, &mut self.icons);
        let Some(result) = ui.push_id(("cyberdog.modal", modal.kind()), |ui| dialogs::show(ui, modal, providers, icons)).inner else { return };
        match result {
            // A new or edited connection keeps its dialog open until rclone accepts it, to show what was wrong; an
            // edited one then goes back to Manage Connections.
            Some(a @ (Action::CreateRemote { .. } | Action::UpdateRemote { .. } | Action::OpenFile(_) | Action::PlanSync { .. } | Action::Save { .. })) => self.act(a),
            Some(a) => {
                self.modal = None;
                self.act(a);
            }
            None => {
                // Declining the install drops the command that asked for it.
                if matches!(self.modal, Some(Modal::InstallRclone { .. })) {
                    self.resume = None;
                }
                // A connection form from Manage Connections goes back there: to the connection it edited.
                let back = match &self.modal {
                    Some(Modal::Connect(c)) if self.from_connections => Some(c.editing().map(str::to_string)),
                    _ => None,
                };
                self.modal = None;
                if let Some(name) = back {
                    self.from_connections = false;
                    self.open_connections(name);
                }
            }
        }
    }

    fn checked(&self, id: &str) -> Option<bool> {
        let v = &self.state.value;
        match id {
            cmd::HIDDEN => Some(v.show_hidden),
            cmd::TRANSFERS => Some(!v.hide_transfers),
            cmd::PREVIEW_PANEL => Some(v.show_preview),
            _ => None,
        }
    }

    fn appearance_in_menu(&self) -> bool {
        false
    }

    fn appearance(&mut self, current: Appearance) -> Option<Appearance> {
        self.mode = current;
        self.mode_request.take()
    }

    fn close(&mut self) -> bool {
        self.save_state();
        // With the tray on, closing the window hides it; Quit (and the tray's Quit) closes it.
        if self.tray.is_some() && !std::mem::take(&mut self.quitting) {
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            return false;
        }
        // rclone takes a second or two to quit: it is stopped once the window is gone ([`main`]), not while it shows.
        if let Rclone::Ready(daemon) = std::mem::replace(&mut self.rclone, Rclone::Starting) {
            *STOP_AFTER_CLOSE.lock().unwrap_or_else(|e| e.into_inner()) = Some(daemon);
        }
        true
    }
}

/// The rclone daemon, handed over by [`App::close`] so it stops after the window has closed; dropping it asks rclone
/// to quit and waits for it.
static STOP_AFTER_CLOSE: std::sync::Mutex<Option<Daemon>> = std::sync::Mutex::new(None);

fn main() {
    // Read by the updater, which runs a downloaded copy with it before putting that copy in place.
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", update::version_line());
        return;
    }
    // A command (`cyberdog ls …`) runs without a window.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| cli::is_command(a)) {
        std::process::exit(cli::run(&args));
    }
    skeleton_ui::core::logging::init(env!("CARGO_PKG_NAME"));
    let args = LaunchArgs::from_env();
    // The graphics interface is chosen as the window opens, so the saved choice is read before it does.
    let saved = Settings::<State>::load(AppPaths::for_app(INFO.id).config.join("state.toml"));
    let graphics = gui::ui::shell::app::Graphics::from_key(&saved.value.graphics);
    let result = skeleton_ui::run_with(&INFO, args, graphics, App::new);
    // The window is gone: what is left to stop and remove happens out of sight. rclone quits, and the copies the
    // preview kept of files on connections and in archives go, at the same time.
    let daemon = STOP_AFTER_CLOSE.lock().unwrap_or_else(|e| e.into_inner()).take();
    let stopping = std::thread::spawn(move || drop(daemon));
    preview::copies::clean_up();
    let _ = stopping.join();
    if let Err(e) = result {
        eprintln!("cyberdog: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn side(tabs: &[Location], current: usize) -> SideState {
        SideState { tabs: tabs.to_vec(), current, columns: None }
    }

    /// The local tab opens where it was saved; a folder saved as `/` opens on the home drive on Windows.
    #[test]
    fn the_local_tab_reopens_on_a_drive() {
        let home = Path::new(if cfg!(windows) { r"C:\Users\me" } else { "/home/me" });
        let (local, connections, current) = reopened(side(&[Location::new("/", "")], 0), home);
        let expected = if cfg!(windows) { Location::new(r"C:\", "") } else { Location::new("/", "") };
        assert_eq!(local, Some(expected));
        assert!(connections.is_empty());
        assert_eq!(current, 0);
        let docs = Location::local(&home.join("docs"));
        assert_eq!(reopened(side(std::slice::from_ref(&docs), 0), home).0, Some(docs));
    }

    /// Connection tabs reopen in order, one per connection; the shown tab stays within the tabs there are.
    #[test]
    fn connection_tabs_reopen_once_each() {
        let home = Path::new("/home/me");
        let tabs = [
            Location::local(home),
            Location::new("gdrive:", "a"),
            Location::new("s3:", "bucket"),
            Location::new("gdrive:", "b"),
            Location::local(&home.join("x")),
        ];
        let (local, connections, current) = reopened(side(&tabs, 9), home);
        assert!(local.is_some());
        assert_eq!(connections, vec![Location::new("gdrive:", "a"), Location::new("s3:", "bucket")]);
        assert_eq!(current, 2, "capped at the last of the three tabs");
        assert_eq!(reopened(side(&[], 1), home), (None, Vec::new(), 0));
    }

    /// After an edit a connection has the secrets typed anew and the stored ones that were not.
    #[test]
    fn edited_secrets_merge() {
        let s = |k: &str, v: &str| cyberdog_rclone::Secret { key: k.into(), value: v.into(), password: true };
        let all = merged_secrets(vec![s("pass", "old"), s("key", "k1")], vec![s("pass", "new")]);
        let pairs: Vec<_> = all.iter().map(|x| (x.key.as_str(), x.value.as_str())).collect();
        assert_eq!(pairs, vec![("key", "k1"), ("pass", "new")]);
        assert_eq!(merged_secrets(Vec::new(), vec![s("pass", "p")]).len(), 1, "nothing stored: the typed ones");
    }

    /// Opening a connection goes to where it was last, else its bucket, else its top; Home goes to the bucket.
    #[test]
    fn connections_open_where_they_were() {
        let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<BTreeMap<_, _>>();
        let home = map(&[("cloudflare", "2soul")]);
        let last = map(&[("cloudflare", "2soul/site/img"), ("gdrive", "docs")]);
        assert_eq!(connection_place("cloudflare:", &home, Some(&last)), Location::new("cloudflare:", "2soul/site/img"));
        assert_eq!(connection_place("cloudflare:", &home, None), Location::new("cloudflare:", "2soul"), "Home: the bucket");
        assert_eq!(connection_place("cloudflare:", &home, Some(&BTreeMap::new())), Location::new("cloudflare:", "2soul"));
        assert_eq!(connection_place("gdrive:", &home, None), Location::new("gdrive:", ""), "no bucket: the top");
        assert_eq!(connection_place("gdrive:", &home, Some(&last)), Location::new("gdrive:", "docs"));
    }

    /// A refused bucket list says what to do; other errors stay as they are.
    #[test]
    fn a_refused_bucket_list_is_explained() {
        let r2 = "error in ListJSON: operation error S3: ListBuckets, https response error StatusCode: 403, RequestID: , HostID: , api error AccessDenied: Access Denied";
        let at = Location::new("cloudflare:", "");
        let told = explain_listing_error(&at, r2.to_string());
        assert!(told.contains("/my-bucket") && !told.contains('\n') && !told.contains("ListJSON"), "one line, the way out, no trace: {told}");
        let in_bucket = Location::new("cloudflare:", "2soul");
        assert_eq!(explain_listing_error(&in_bucket, r2.to_string()), r2, "only the bucket list is about buckets");
        assert_eq!(explain_listing_error(&at, "directory not found".to_string()), "directory not found");
        assert_eq!(explain_listing_error(&Location::new("/", ""), r2.to_string()), r2, "not a connection");
    }

    /// Only a Filen connection without an API key signs in; one without its email or password is refused first.
    #[test]
    fn filen_signs_in_only_when_it_needs_a_key() {
        let secret = |k: &str, v: &str| cyberdog_rclone::Secret { key: k.into(), value: v.into(), password: true };
        let mut params = serde_json::Map::new();
        params.insert("host".into(), serde_json::Value::String("example.org".into()));
        let mut sftp = vec![secret("pass", "x")];
        assert!(filen_api_key("sftp", &params, &mut sftp, None).is_ok());
        assert_eq!(sftp.len(), 1, "other back ends are left alone");
        let mut with_key = vec![secret("password", "pw"), secret("api_key", "given")];
        assert!(filen_api_key("filen", &serde_json::Map::new(), &mut with_key, None).is_ok());
        assert_eq!(with_key.len(), 2, "a key given under Advanced is used as it is");
        let mut no_email = vec![secret("password", "pw")];
        assert!(filen_api_key("filen", &serde_json::Map::new(), &mut no_email, None).is_err());
        assert_eq!(no_email.len(), 1);
    }

    /// What `path_text` writes: Windows paths with backslashes, connections as `remote:path`.
    #[test]
    fn path_text_as_the_user_writes_it() {
        assert_eq!(path_text(&Location::new("gdrive:", "a/b")), "gdrive:a/b");
        if cfg!(windows) {
            assert_eq!(path_text(&Location::local(Path::new(r"\\wsl.localhost\Ubuntu\home\me"))), r"\\wsl.localhost\Ubuntu\home\me");
            assert_eq!(path_text(&Location::local(Path::new(r"D:\Games"))), r"D:\Games");
        }
    }
}
