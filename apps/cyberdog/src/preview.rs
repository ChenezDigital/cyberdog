//! The preview panel beside the transfer queue: the file under the active pane's cursor, for now an image with a few
//! facts about it.
//!
//! Loading never keeps up with the cursor on purpose. A file is loaded only once the cursor has rested on it for
//! [`SETTLE`], so holding Down runs through a folder without starting a load per row; one load runs at a time, and a
//! result for a file the cursor has left is dropped, the next load starting from wherever the cursor is then. A load
//! refuses files over [`MAX_FILE`] and images over [`MAX_SIDE`] a side or [`MAX_ALLOC`] decoded, and hands the UI copies
//! at most [`SHOWN`] a side: one full decode and one picture exist at a time, however fast the cursor moves.
//!
//! A file on a connection or in an archive is copied here to load it, and the copy is kept ([`copies`]): seen again,
//! it loads at once from the disk, with no rest first and no placeholder while it decodes.

use crate::i18n::tr;
use crate::model::human_size;
use chrono::{DateTime, Local};
use cyberdog_rclone::Location;
use gui::ui::display::{Elide, Shade};
use skeleton_ui::prelude::*;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long the cursor rests on a file before it loads.
const SETTLE: Duration = Duration::from_millis(120);
/// How long a file with a kept copy shows nothing, rather than the loading placeholder, while it decodes: it is
/// usually there before then, so the panel goes straight from the last picture to this one.
const QUIET: Duration = Duration::from_millis(400);
/// The largest file the preview reads.
const MAX_FILE: u64 = 256 * 1024 * 1024;
/// The largest width or height the preview decodes.
const MAX_SIDE: u32 = 16_384;
/// The most memory one decode may take.
const MAX_ALLOC: u64 = 768 * 1024 * 1024;
/// The largest side of the picture the panel keeps: a larger one is shrunk to it and drawn at its true size anyway,
/// so its zoom stays right (only finer detail goes). 8192 is a texture side every GPU the toolkit runs on takes.
const SHOWN: u32 = 8192;
/// The largest side an SVG is drawn at: sharp up to [`ZOOM_MAX`] on a high-DPI screen for a small drawing.
const SVG_SHOWN: u32 = 4096;
/// The smallest copy of a picture kept: copies halve from the full one down to this side, so the panel draws the one
/// nearest the size it shows (the GPU makes no smaller copies of its own, and a large picture drawn much smaller
/// than itself shimmers).
const LEVEL_MIN: u32 = 1024;
/// The zoom slider's range, in percent of the image's real size: 100 % is one image pixel to one screen pixel. The
/// low end is the zoom that fits the picture in its box, when that is under 100 %, and never under `ZOOM_FLOOR`.
const ZOOM_FLOOR: f64 = 1.0;
const ZOOM_MAX: f64 = 800.0;
/// The side of a square of the checkerboard drawn under a picture, so its transparent parts show.
const CHECKER: f32 = 8.0;

/// The largest file on a connection the preview downloads: it has to come over the network first.
pub const REMOTE_MAX: u64 = 20 * 1024 * 1024;

/// The file a preview is for: its path and what the listing says of it, so a file changed in place loads again.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// The file on disk; for a file on a connection, the downloaded copy's path is chosen when it loads.
    pub path: PathBuf,
    /// The file on a connection, downloaded to a temporary file to load.
    pub remote: Option<Location>,
    pub size: Option<u64>,
    pub modified: Option<DateTime<Local>>,
}

/// What an image is: the details the panel lists, and what the cache keeps of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    /// The image's own width and height.
    pub width: u32,
    pub height: u32,
    pub format: String,
    /// The colour channels (`RGBA`) and the bits per channel; `None` for a vector image.
    pub color: Option<(&'static str, u16)>,
}

/// A decoded image, as copies from the largest (at most [`SHOWN`] a side) down, each half the one before, and what
/// it was.
pub struct Loaded {
    pub pictures: Vec<egui::ColorImage>,
    pub info: Info,
}

/// The details of images loaded before, by the file's signature, so a file seen again lists them at once while its
/// picture loads. The background load writes it (and drops an entry whose file no longer loads); the panel only reads
/// it, and never waits for it.
///
/// An entry is a few dozen bytes, so it holds [`cache::MOST`] files (well under 100 KB) and, when full, drops the
/// [`cache::DROP`] used longest ago in one go: one sort per that many new files, not one eviction per file. Pictures
/// are not kept: at up to [`SHOWN`] a side they are megabytes each, and decoding a shrunk copy is quick.
mod cache {
    use super::{Info, Target};
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};

    pub const MOST: usize = 512;
    pub const DROP: usize = 128;

    struct Entry {
        info: Info,
        /// When it was last read or written, by a counter.
        used: u64,
    }

    #[derive(Default)]
    struct Cache {
        entries: HashMap<String, Entry>,
        clock: u64,
    }

    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

    /// The file's signature: where it is, its size and its time, so a file changed in place is a new key.
    pub fn key(t: &Target) -> String {
        let at = t.remote.as_ref().map_or_else(|| t.path.display().to_string(), |l| l.display());
        let size = t.size.map_or_else(|| "-".to_string(), |s| s.to_string());
        let time = t.modified.map_or_else(|| "-".to_string(), |m| m.timestamp_millis().to_string());
        format!("{at}\u{0}{size}\u{0}{time}")
    }

    /// The cached details of `t`; `None` when there are none, or when a load is writing the cache right now.
    pub fn get(t: &Target) -> Option<Info> {
        let mut c = CACHE.try_lock().ok()?;
        c.clock += 1;
        let now = c.clock;
        let entry = c.entries.get_mut(&key(t))?;
        entry.used = now;
        Some(entry.info.clone())
    }

    /// Keeps the fresh details of `t`, in place of any before; makes room first when full.
    pub fn put(t: &Target, info: Info) {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        c.clock += 1;
        let used = c.clock;
        if c.entries.len() >= MOST && !c.entries.contains_key(&key(t)) {
            let mut by_age: Vec<(u64, String)> = c.entries.iter().map(|(k, e)| (e.used, k.clone())).collect();
            by_age.sort_unstable();
            for (_, k) in by_age.into_iter().take(DROP) {
                c.entries.remove(&k);
            }
        }
        c.entries.insert(key(t), Entry { info, used });
    }

    /// Drops what is kept of `t`: it no longer loads.
    pub fn forget(t: &Target) {
        CACHE.lock().unwrap_or_else(|e| e.into_inner()).entries.remove(&key(t));
    }

    #[cfg(test)]
    pub fn len() -> usize {
        CACHE.lock().unwrap_or_else(|e| e.into_inner()).entries.len()
    }
}

/// The copies of previewed files from connections and archives, kept in a temporary folder of this run so a file
/// seen again loads without downloading or extracting it again. They are keyed by the file's signature
/// ([`cache::key`]), so a file changed since is fetched anew; the ones used longest ago go once they pass [`copies::MOST`]
/// bytes, and the folder goes when the app closes ([`copies::clean_up`]).
pub mod copies {
    use super::Target;
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{LazyLock, Mutex};

    /// The most the kept copies take on the disk.
    pub const MOST: u64 = 512 * 1024 * 1024;
    /// A folder of the previews' left from a run that ended without cleaning up, once it is this old.
    const STALE: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

    struct Copy {
        path: PathBuf,
        bytes: u64,
        used: u64,
    }

    #[derive(Default)]
    struct Copies {
        by_key: HashMap<String, Copy>,
        bytes: u64,
        clock: u64,
        next: u64,
    }

    static COPIES: LazyLock<Mutex<Copies>> = LazyLock::new(Default::default);

    fn lock() -> std::sync::MutexGuard<'static, Copies> {
        COPIES.lock().unwrap_or_else(|e| e.into_inner())
    }

    const PREFIX: &str = "cyberdog-preview-";

    /// This run's folder of copies.
    pub fn dir() -> PathBuf {
        std::env::temp_dir().join(format!("{PREFIX}{}", std::process::id()))
    }

    /// The kept copy of `t`, when there is one still on the disk; marks it used.
    pub fn get(t: &Target) -> Option<PathBuf> {
        let mut c = lock();
        c.clock += 1;
        let now = c.clock;
        let key = super::cache::key(t);
        let copy = c.by_key.get_mut(&key)?;
        if !copy.path.is_file() {
            let bytes = copy.bytes;
            c.by_key.remove(&key);
            c.bytes -= bytes;
            return None;
        }
        copy.used = now;
        Some(copy.path.clone())
    }

    /// Whether `t` has a kept copy, without marking it used. For the UI: never waits, so `false` while a load is
    /// keeping a copy right now.
    pub fn has(t: &Target) -> bool {
        let Ok(c) = COPIES.try_lock() else { return false };
        c.by_key.get(&super::cache::key(t)).is_some_and(|c| c.path.is_file())
    }

    /// Keeps the fetched file `from` as the copy of `t`: moved into the folder (copied when it is on another disk) and
    /// its old place removed. Returns where it is now; `from` itself when it cannot be kept.
    pub fn put(t: &Target, from: &Path) -> PathBuf {
        let bytes = std::fs::metadata(from).map(|m| m.len()).unwrap_or(0);
        if bytes > MOST || std::fs::create_dir_all(dir()).is_err() {
            return from.to_path_buf();
        }
        let next = {
            let mut c = lock();
            c.next += 1;
            c.next
        };
        // Moved without holding the lock, which the UI asks about every frame.
        let ext = from.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let path = dir().join(format!("{next}{ext}"));
        let moved = std::fs::rename(from, &path).is_ok()
            || (std::fs::copy(from, &path).is_ok() && {
                let _ = std::fs::remove_file(from);
                true
            });
        if !moved {
            return from.to_path_buf();
        }
        let mut c = lock();
        c.clock += 1;
        let used = c.clock;
        if let Some(old) = c.by_key.insert(super::cache::key(t), Copy { path: path.clone(), bytes, used }) {
            c.bytes -= old.bytes;
            let _ = std::fs::remove_file(&old.path);
        }
        c.bytes += bytes;
        // Over the limit: the ones used longest ago go, never the one just kept.
        if c.bytes > MOST {
            let mut by_age: Vec<(u64, String)> = c.by_key.iter().map(|(k, e)| (e.used, k.clone())).collect();
            by_age.sort_unstable();
            for (_, k) in by_age {
                if c.bytes <= MOST {
                    break;
                }
                if c.by_key[&k].used == used {
                    continue;
                }
                if let Some(gone) = c.by_key.remove(&k) {
                    c.bytes -= gone.bytes;
                    let _ = std::fs::remove_file(&gone.path);
                }
            }
        }
        path
    }

    /// Drops the copy of `t`: it did not load.
    pub fn forget(t: &Target) {
        let mut c = lock();
        if let Some(gone) = c.by_key.remove(&super::cache::key(t)) {
            c.bytes -= gone.bytes;
            let _ = std::fs::remove_file(&gone.path);
        }
    }

    /// Removes this run's folder of copies, and the folders of runs that ended without removing theirs a day ago or
    /// more. For when the app closes.
    pub fn clean_up() {
        let mut c = lock();
        c.by_key.clear();
        c.bytes = 0;
        let _ = std::fs::remove_dir_all(dir());
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else { return };
        // The name first: the temp folder holds thousands of entries, and only a few are ours.
        for e in entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(PREFIX)) {
            let Ok(meta) = e.metadata() else { continue };
            let old = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age >= STALE);
            if old && meta.is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }

    #[cfg(test)]
    pub fn bytes() -> u64 {
        lock().bytes
    }
}

/// What the panel shows for the file under the cursor.
enum Shown {
    /// No picture: a folder, a file of a kind the preview does not draw, or nothing under the cursor (the pane's folder).
    Nothing,
    /// A file the preview does not load, and why: too large to download, or of unknown size.
    Skipped(String),
    /// Waiting for the cursor to rest, or loading; with the details the cache had of the file.
    Loading(Option<Info>),
    /// The picture's copies, largest first (see [`Loaded`]).
    Image { textures: Vec<egui::TextureHandle>, info: Info },
    Failed(String),
}

pub struct Preview {
    /// What the cursor is on, and since when.
    want: Option<Target>,
    since: Instant,
    /// Whether the file the cursor is on has a kept copy ([`copies`]): it loads without resting first, and shows no
    /// placeholder for [`QUIET`].
    kept: bool,
    /// The load running, if any.
    loading: Option<Target>,
    /// The folder whose facts show while nothing is under the cursor.
    folder: Option<Location>,
    shown: Shown,
    /// What is under the cursor, or the folder the pane shows when nothing is.
    facts: Facts,
    /// The picture's zoom in percent of its real size; `None` fits it in its box (never past 100 %), as each new
    /// picture starts.
    zoom: Option<f64>,
    /// Which part of a zoomed picture shows, as a fraction of the room it overflows its box by on each axis: where
    /// the pointer last rested over the box, so moving it over the picture looks around without a click.
    pan: egui::Vec2,
}

/// The basic facts the panel shows of anything: a file, a folder, or the folder the pane shows.
#[derive(Clone, Debug, Default, PartialEq)]
struct Facts {
    name: String,
    /// The type, as the panes' Type column has it (`Folder`, `PNG`, `File`).
    kind: String,
    size: Option<u64>,
    modified: Option<DateTime<Local>>,
}

impl Facts {
    fn of(e: &crate::model::FileEntry) -> Self {
        Facts { name: e.name.clone(), kind: e.kind_text(), size: e.size, modified: e.modified }
    }

    /// The folder the pane shows: its name, or the drive or connection at its root.
    fn folder(at: &Location) -> Self {
        let name = if at.path.is_empty() { at.shown() } else { at.name().to_string() };
        let modified = at
            .is_local()
            .then(|| std::fs::metadata(crate::worker::local_path(at)).and_then(|m| m.modified()).ok())
            .flatten()
            .map(DateTime::<Local>::from);
        Facts { name, kind: "Folder".into(), size: None, modified }
    }
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            want: None,
            since: Instant::now(),
            kept: false,
            loading: None,
            folder: None,
            shown: Shown::Nothing,
            facts: Facts::default(),
            zoom: None,
            pan: egui::vec2(0.5, 0.5),
        }
    }
}

/// The extensions of the images the preview decodes.
fn is_image(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "svgz")
}

/// Whether two states are the same with no picture to keep: a change between them shows.
fn same_kind(a: &Shown, b: &Shown) -> bool {
    match (a, b) {
        (Shown::Nothing, Shown::Nothing) | (Shown::Loading(_), Shown::Loading(_)) => true,
        (Shown::Skipped(x), Shown::Skipped(y)) | (Shown::Failed(x), Shown::Failed(y)) => x == y,
        _ => false,
    }
}

impl Preview {
    /// Follows the cursor: `entry` is what it is on in the folder `at`, `None` for nothing or `..`. Returns a file to
    /// start loading, when the cursor has rested on one and no load runs; asks for a frame when the rest ends later.
    pub fn follow(&mut self, ctx: &egui::Context, at: &Location, entry: Option<&crate::model::FileEntry>) -> Option<Target> {
        let Some(e) = entry else {
            // Nothing under the cursor: the folder the pane shows. Read from the disk only when it changes.
            if self.want.is_some() || !matches!(self.shown, Shown::Nothing) || self.facts.name.is_empty() || self.folder.as_ref() != Some(at) {
                self.folder = Some(at.clone());
                self.set(None, Shown::Nothing, Facts::folder(at));
            }
            return None;
        };
        self.folder = None;
        if e.is_dir || !is_image(&e.name) {
            self.set(None, Shown::Nothing, Facts::of(e));
            return None;
        }
        // A file on a connection or in an archive is copied here to show it; one that comes over the network (on a
        // connection, or in an archive on one) only when its size is known and small enough.
        let copied = !at.is_local();
        if !at.outer_is_local() {
            match e.size {
                None => {
                    let why = "The server does not report this file's size, so it is not downloaded for a preview.";
                    self.set(None, Shown::Skipped(why.into()), Facts::of(e));
                    return None;
                }
                Some(size) if size > REMOTE_MAX => {
                    self.set(None, Shown::Skipped(format!("Files on a connection are previewed up to {}.", human_size(REMOTE_MAX))), Facts::of(e));
                    return None;
                }
                Some(_) => {}
            }
        }
        let path = if copied { PathBuf::new() } else { crate::worker::local_path(&at.join(&e.name)) };
        let target = Target { path, remote: copied.then(|| at.join(&e.name)), size: e.size, modified: e.modified };
        if self.want.as_ref() != Some(&target) {
            self.kept = target.remote.is_some() && copies::has(&target);
            self.want = Some(target.clone());
            self.since = Instant::now();
            self.shown = Shown::Loading(cache::get(&target));
            self.facts = Facts::of(e);
        }
        if !matches!(self.shown, Shown::Loading(_)) || self.loading.is_some() {
            return None;
        }
        // A kept copy loads at once: nothing goes over the network, and the panel shows nothing meanwhile.
        let rested = self.since.elapsed();
        if !self.kept && rested < SETTLE {
            ctx.request_repaint_after(SETTLE - rested);
            return None;
        }
        if e.size.is_some_and(|s| s > MAX_FILE) {
            self.shown = Shown::Failed(format!("This file is larger than {}.", human_size(MAX_FILE)));
            return None;
        }
        self.loading = Some(target.clone());
        Some(target)
    }

    /// Shows `facts` with `shown`, dropping the picture of a file left.
    fn set(&mut self, want: Option<Target>, shown: Shown, facts: Facts) {
        if self.facts != facts || !same_kind(&self.shown, &shown) {
            self.shown = shown;
            self.facts = facts;
        }
        self.want = want;
    }

    /// A load ended. A result for a file the cursor has left is dropped.
    pub fn loaded(&mut self, ctx: &egui::Context, target: Target, result: Result<Loaded, String>) {
        if self.loading.as_ref() == Some(&target) {
            self.loading = None;
        }
        if self.want.as_ref() != Some(&target) {
            // The cursor moved on: the next frame starts the load of where it is now.
            ctx.request_repaint();
            return;
        }
        self.shown = match result {
            Ok(l) => {
                // The old texture goes with the old `Shown`.
                // Smooth when drawn smaller; enlarged, each pixel a sharp square, as an image viewer shows them.
                let options = egui::TextureOptions { magnification: egui::TextureFilter::Nearest, ..egui::TextureOptions::LINEAR };
                let textures = l.pictures.into_iter().enumerate().map(|(i, p)| ctx.load_texture(format!("cyberdog.preview.{i}"), p, options)).collect();
                self.zoom = None;
                self.pan = egui::vec2(0.5, 0.5);
                Shown::Image { textures, info: l.info }
            }
            Err(e) => Shown::Failed(e),
        };
    }

    /// The panel: a title bar, then the picture of an image, else the icon of what is under the cursor (`icon`, the
    /// panes' own), over its name and a few lines about it; a note says why a file shows no picture when it has one.
    pub fn show(&mut self, ui: &mut Ui, icon: &gui::ui::primitives::IconSpec<'_>) {
        Bar::new(tr("Preview"), BarKind::Tool).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Text::new(tr("Preview")).role(gui::theme::TypeRole::BodyStrong).show(ui);
            });
        });
        Stack::new().pad(gui::ui::contract::Pad::Control).fill().surface(gui::ui::style::SurfaceKind::Sunken).show(ui, |ui, _| {
            // The picture (or the icon) in a column at the end edge, the facts beside it: a wide, low panel shows
            // both without shrinking the picture under lines of text.
            let full = ui.available_rect_before_wrap();
            let gap = 12.0;
            let pic_w = (full.width() * 0.5).min(full.height().max(64.0)).clamp(0.0, full.width());
            let pic_rect = egui::Rect::from_min_max(egui::pos2(full.max.x - pic_w, full.min.y), full.max);
            let text_rect = egui::Rect::from_min_max(full.min, egui::pos2((pic_rect.min.x - gap).max(full.min.x), full.max.y));
            let centred = egui::UiBuilder::new().id_salt("picture").max_rect(pic_rect).layout(egui::Layout::top_down(egui::Align::Center));
            let texture = match &self.shown {
                Shown::Image { textures, info } => Some((textures.clone(), egui::vec2(info.width as f32, info.height as f32))),
                _ => None,
            };
            if let Some((textures, real)) = texture {
                self.picture(ui, pic_rect, &textures, real);
            }
            ui.scope_builder(centred, |ui| match &self.shown {
                Shown::Image { .. } => {}
                // Where the picture comes: a pulsing square, so nothing moves when it is there.
                Shown::Loading(_) => {
                    let side = pic_rect.width().min(pic_rect.height());
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
                    // A kept copy is usually decoded before it would show; a frame comes when it would.
                    let quiet = QUIET.saturating_sub(self.since.elapsed());
                    if self.kept && !quiet.is_zero() {
                        ui.ctx().request_repaint_after(quiet);
                    } else {
                        ui.painter().rect_filled(rect, 6.0, placeholder_colour(ui));
                    }
                }
                _ => {
                    // The panes' icon of the file or folder, large.
                    gui::ui::display::Picture::painter("", gui::ui::list::ThumbAspect::SQUARE, move |pcx, rect| pcx.with_draw(|draw| draw.icon(rect, icon)))
                        .extent(gui::ui::display::PictureSize::Thumb(gui::ui::list::ThumbSize::Large))
                        .show(ui);
                }
            });
            ui.scope_builder(egui::UiBuilder::new().id_salt("facts").max_rect(text_rect), |ui| self.facts_column(ui));
            ui.allocate_rect(full, egui::Sense::hover());
        });
    }

    /// The picture in a box of its own in `area`, centred, on a checkerboard that shows its edges and its transparent
    /// parts; under it the zoom slider and a button that switches between fitting the box and the real size. `real` is
    /// the image's own size in pixels (the texture may be smaller): at 100 % each of them is one pixel of the screen.
    /// Zoomed past the box, the picture follows the pointer over the box: its left edge shows the picture's left edge,
    /// its right edge the right one.
    fn picture(&mut self, ui: &mut Ui, area: egui::Rect, textures: &[egui::TextureHandle], real: egui::Vec2) {
        if textures.is_empty() {
            return;
        }
        let controls_h = 28.0;
        let frame = egui::Rect::from_min_max(area.min, egui::pos2(area.max.x, (area.max.y - controls_h - 6.0).max(area.min.y)));
        // The real size in points: a screen pixel is 1 / pixels-per-point of a point.
        let own = real / ui.ctx().pixels_per_point();
        if frame.width() < 8.0 || frame.height() < 8.0 || own.x <= 0.0 || own.y <= 0.0 {
            return;
        }
        let visuals = ui.visuals().clone();
        let corner = 4.0;
        // A shade a little darker than the panel: the box stands apart without framing the picture in black.
        let env = gui::ui::runtime::env::Env::of(ui);
        let panel = gui::ui::style::StyleCx::of_env(ui.ctx(), &env).surface(gui::ui::style::SurfaceKind::Sunken).fill;
        let box_fill = panel.lerp_to_gamma(egui::Color32::BLACK, if visuals.dark_mode { 0.22 } else { 0.07 });
        ui.painter().rect_filled(frame, corner, box_fill);
        // Fitting shrinks a picture larger than the box into it; a smaller one stays at its real size (100 %).
        let inner = frame.shrink(1.0);
        let fit = (f64::from((inner.width() / own.x).min(inner.height() / own.y)) * 100.0).clamp(ZOOM_FLOOR, 100.0);
        let zoom = self.zoom.unwrap_or(fit).clamp(fit, ZOOM_MAX);
        let size = own * (zoom / 100.0) as f32;
        let overflow = (size - inner.size()).max(egui::Vec2::ZERO);
        if overflow != egui::Vec2::ZERO
            && let Some(at) = ui.input(|i| i.pointer.hover_pos()).filter(|p| inner.contains(*p))
        {
            let along = (at - inner.min) / inner.size();
            self.pan = egui::vec2(along.x.clamp(0.0, 1.0), along.y.clamp(0.0, 1.0));
        }
        let axis = |min: f32, centre: f32, over: f32, len: f32, pan: f32| if over > 0.0 { min - over * pan } else { centre - len / 2.0 };
        let shown = egui::Rect::from_min_size(
            egui::pos2(
                axis(inner.min.x, inner.center().x, overflow.x, size.x, self.pan.x),
                axis(inner.min.y, inner.center().y, overflow.y, size.y, self.pan.y),
            ),
            size,
        );
        let painter = ui.painter_at(inner);
        checkerboard(&painter, shown.intersect(inner), visuals.dark_mode);
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        // The smallest copy at least as wide as the picture shows on the screen; the largest when it is drawn larger.
        let on_screen = size.x * ui.ctx().pixels_per_point();
        let texture = textures.iter().rev().find(|t| t.size()[0] as f32 >= on_screen).unwrap_or(&textures[0]);
        painter.image(texture.id(), shown, uv, egui::Color32::WHITE);
        ui.painter().rect_stroke(frame, corner, visuals.widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        // The zoom, under the box.
        let controls = egui::Rect::from_min_max(egui::pos2(area.min.x, frame.max.y + 6.0), area.max);
        // The zoom at the end edge, as a small button that switches between fitting the box and the real size (100 %);
        // the slider takes the room left. Both
        // are placed on the row's centre line, the button as wide as its widest text so it never changes size.
        use gui::ui::contract::Props as _;
        let env = gui::ui::runtime::env::Env::of(ui);
        let style = gui::ui::style::StyleCx::of_env(ui.ctx(), &env);
        let metrics = style.control_of(gui::theme::ControlSize::Sm);
        let button_h = metrics.height;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let widest = ui.painter().layout_no_wrap(format!("{ZOOM_MAX:.0} %"), font, egui::Color32::WHITE).size().x;
        // The button's own padding at each end, and its round ends (half its height each), so its text is never cut.
        let button_w = (widest + 2.0 * metrics.pad_x + button_h).ceil();
        let mid = controls.center().y;
        let button = egui::Rect::from_min_max(egui::pos2(controls.max.x - button_w, mid - button_h / 2.0), egui::pos2(controls.max.x, mid + button_h / 2.0));
        let track = egui::Rect::from_min_max(egui::pos2(controls.min.x, mid - button_h / 2.0), egui::pos2((button.min.x - 8.0).max(controls.min.x), mid + button_h / 2.0));
        let percent = format!("{zoom:.0} %");
        // Fitted, or already at 100 % (a picture smaller than the box): the button goes to the real size; else to fit.
        let to_real = self.zoom.is_none() && fit < 100.0;
        let tip = if to_real { tr("Actual size (100 %)") } else { tr("Fit in the box") };
        let toggle = Button::new(percent.clone()).size(gui::theme::ControlSize::Sm).tooltip(tip).show_at(ui, button);
        if toggle.clicked() {
            self.zoom = to_real.then_some(100.0);
            self.pan = egui::vec2(0.5, 0.5);
        }
        // Exponential: each stretch of the track multiplies the zoom by the same amount, so 100–200 % gets as much
        // room as 400–800 %. It starts at the fitting zoom, so the slider's left end is always the whole picture.
        let mut slid = zoom;
        gui::ui::value_drag::Slider::new(Bind::bound(&mut slid), fit..=ZOOM_MAX)
            .scale(gui::ui::value_drag::SliderScale::Log)
            .value_text(percent)
            .label(tr("Zoom"))
            .show_at(ui, track);
        if slid != zoom {
            // Dragged back to the left end: fitting again, so it keeps fitting as the box is resized.
            self.zoom = (slid > fit).then_some(slid);
        }
    }

    /// The facts beside the picture: the name over label–value rows (type, an image's dimensions and colour, size,
    /// time), then how the preview went. An image's rows are there from the start, held by bars while loading, so
    /// nothing moves when its details come.
    fn facts_column(&self, ui: &mut Ui) {
        let f = &self.facts;
        if !f.name.is_empty() {
            Text::new(f.name.clone()).role(gui::theme::TypeRole::BodyStrong).elide(Elide::Middle).show(ui);
            ui.add_space(4.0);
        }
        let image = match &self.shown {
            Shown::Image { info, .. } | Shown::Loading(Some(info)) => Some(Some(info)),
            Shown::Loading(None) => Some(None),
            _ if is_image(&f.name) => Some(None),
            _ => None,
        };
        let waiting = matches!(self.shown, Shown::Loading(None));
        // Each row: its label, its value (`None` while it loads) and whether it keeps to one line. The rows an image's
        // load fills in keep to one line, so their coming moves nothing below them.
        let mut rows: Vec<(&str, Option<String>, bool)> = vec![("Type", Some(tr(&f.kind)), false)];
        if let Some(info) = image {
            let dims = info.map(|i| format!("{} × {}", i.width, i.height));
            let colour = info.map(|i| match i.color {
                Some((channels, bits)) => format!("{}, {}", tr(channels), tr(&format!("{bits}-bit"))),
                None => tr("Vector image"),
            });
            rows.push(("Dimensions", dims.or_else(|| (!waiting).then(|| "—".into())), true));
            rows.push(("Colors", colour.or_else(|| (!waiting).then(|| "—".into())), true));
        }
        if let Some(size) = f.size {
            rows.push(("Size", Some(crate::model::size_and_bytes(size)), false));
        }
        if let Some(t) = f.modified {
            rows.push(("Modified", Some(crate::datetime::short(&t)), false));
        }
        // Labels and values in two aligned columns; a long value wraps under itself.
        let font = egui::TextStyle::Body.resolve(ui.style());
        let label_w = rows.iter().map(|(l, _, _)| ui.fonts_mut(|f| f.layout_no_wrap(tr(l), font.clone(), egui::Color32::WHITE).size().x)).fold(0.0, f32::max);
        let value_w = (ui.available_width() - label_w - 10.0).max(40.0);
        egui::Grid::new("cyberdog.preview.facts").num_columns(2).spacing([10.0, 3.0]).show(ui, |ui| {
            for (label, value, one_line) in rows {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    ui.set_min_width(label_w);
                    Text::new(tr(label)).shade(Shade::Muted).show(ui);
                });
                ui.vertical(|ui| {
                    ui.set_max_width(value_w);
                    match value {
                        Some(v) if one_line => {
                            Text::new(v).elide(Elide::End).show(ui);
                        }
                        Some(v) => {
                            Text::new(v).show(ui);
                        }
                        None => placeholder_line(ui, 110.0_f32.min(value_w)),
                    }
                });
                ui.end_row();
            }
        });
        match &self.shown {
            Shown::Skipped(why) => {
                ui.add_space(4.0);
                Text::new(tr(why)).shade(Shade::Muted).show(ui);
            }
            Shown::Failed(e) => {
                ui.add_space(4.0);
                Text::new(tr(&format!("Cannot preview this file: {e}"))).tone(gui::theme::variant::Tone::Bad).show(ui);
            }
            _ => {}
        }
    }
}

/// The colour of a placeholder: the text colour, faint, pulsing slowly. Asks for frames while it shows.
/// A checkerboard over `rect`, its squares fixed to the screen so it stays put as a zoomed picture moves over it.
fn checkerboard(painter: &egui::Painter, rect: egui::Rect, dark: bool) {
    if !rect.is_positive() {
        return;
    }
    let (a, b) = if dark { (egui::Color32::from_gray(58), egui::Color32::from_gray(78)) } else { (egui::Color32::from_gray(204), egui::Color32::WHITE) };
    painter.rect_filled(rect, 0.0, a);
    let first = |v: f32| (v / CHECKER).floor() as i64;
    for row in first(rect.min.y)..=first(rect.max.y) {
        for col in first(rect.min.x)..=first(rect.max.x) {
            if (row + col).rem_euclid(2) == 1 {
                let cell = egui::Rect::from_min_size(egui::pos2(col as f32 * CHECKER, row as f32 * CHECKER), egui::Vec2::splat(CHECKER));
                painter.rect_filled(cell.intersect(rect), 0.0, b);
            }
        }
    }
}

pub(crate) fn placeholder_colour(ui: &Ui) -> egui::Color32 {
    let t = ui.ctx().input(|i| i.time);
    ui.ctx().request_repaint();
    let pulse = 0.5 + 0.5 * (t * 2.5).sin() as f32;
    ui.visuals().text_color().gamma_multiply(0.08 + 0.07 * pulse)
}

/// A bar `width` wide where a line of text will come, as tall as a line.
pub(crate) fn placeholder_line(ui: &mut Ui, width: f32) {
    let line = ui.text_style_height(&egui::TextStyle::Body);
    let width = width.min(ui.available_width());
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, line), egui::Sense::hover());
    let bar = egui::Rect::from_center_size(rect.center(), egui::vec2(width, line * 0.7));
    ui.painter().rect_filled(bar, line * 0.35, placeholder_colour(ui));
}

/// Loads `target` for the panel: a file on a connection is downloaded to a temporary file through `rc` first (at most
/// [`REMOTE_MAX`]), decoded, and the copy deleted. Runs off the UI thread.
pub fn load_any(rc: Option<&cyberdog_rclone::Rc>, target: &Target) -> Result<Loaded, String> {
    // The fresh result replaces what the cache had, here in the background.
    let result = load_fresh(rc, target);
    match &result {
        Ok(l) => cache::put(target, l.info.clone()),
        Err(_) => {
            cache::forget(target);
            copies::forget(target);
        }
    }
    result
}

fn load_fresh(rc: Option<&cyberdog_rclone::Rc>, target: &Target) -> Result<Loaded, String> {
    let Some(at) = &target.remote else { return load(target) };
    // Fetched before: the kept copy.
    if let Some(kept) = copies::get(target) {
        return load(&Target { path: kept, remote: None, ..target.clone() });
    }
    let fetched = if at.is_archive() {
        crate::worker::extract_file(rc, at)?
    } else {
        let rc = rc.ok_or("rclone is not running")?;
        crate::worker::fetch_into(rc, at, &copies::dir().join("incoming"))?
    };
    let size = std::fs::metadata(&fetched).map(|m| m.len()).unwrap_or(0);
    if size > REMOTE_MAX && !at.outer_is_local() {
        let _ = std::fs::remove_file(&fetched);
        return Err(format!("Files on a connection are previewed up to {}.", human_size(REMOTE_MAX)));
    }
    let copy = copies::put(target, &fetched);
    let result = load(&Target { path: copy.clone(), remote: None, ..target.clone() });
    if copy == fetched {
        // Not kept (too large, or the folder could not take it): gone as before.
        let _ = std::fs::remove_file(&copy);
    }
    if at.is_archive() {
        // The extracted copy's own folder, now empty.
        if let Some(dir) = fetched.parent() {
            let _ = std::fs::remove_dir(dir);
        }
    }
    result
}

/// Decodes the image at `target` within the limits, and shrinks it for the panel. Runs off the UI thread.
pub fn load(target: &Target) -> Result<Loaded, String> {
    use image::ImageDecoder as _;
    let size = std::fs::metadata(&target.path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE {
        return Err(format!("This file is larger than {}.", human_size(MAX_FILE)));
    }
    let svg = target.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz"));
    if svg {
        return load_svg(target);
    }
    let reader = image::ImageReader::open(&target.path).map_err(|e| e.to_string())?.with_guessed_format().map_err(|e| e.to_string())?;
    let format = reader.format().map(|f| format!("{f:?}").to_uppercase()).ok_or("Unknown image format")?;
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!("The image is {width} × {height}; the preview shows images up to {MAX_SIDE} × {MAX_SIDE}."));
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    decoder.set_limits(limits).map_err(|e| e.to_string())?;
    let color = color_text(decoder.original_color_type());
    let image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    // Full size, up to the largest the panel keeps: `thumbnail` keeps the aspect and is fast.
    let image = if width > SHOWN || height > SHOWN { image.thumbnail(SHOWN, SHOWN) } else { image };
    let pictures = levels(image.to_rgba8(), egui::ColorImage::from_rgba_unmultiplied);
    Ok(Loaded { pictures, info: Info { width, height, format, color: Some(color) } })
}

/// `top` and copies of it, each half the one before, while the last is larger than [`LEVEL_MIN`] a side; `make` turns
/// each into a picture from its size and its RGBA bytes.
fn levels(top: image::RgbaImage, make: impl Fn([usize; 2], &[u8]) -> egui::ColorImage) -> Vec<egui::ColorImage> {
    let picture = |i: &image::RgbaImage| make([i.width() as usize, i.height() as usize], i.as_raw());
    let mut pictures = vec![picture(&top)];
    let mut last = top;
    while last.width().max(last.height()) > LEVEL_MIN {
        let (w, h) = ((last.width() / 2).max(1), (last.height() / 2).max(1));
        // Halving with a triangle filter averages each 2 × 2 block, as a mipmap does.
        last = image::imageops::resize(&last, w, h, image::imageops::FilterType::Triangle);
        pictures.push(picture(&last));
    }
    pictures
}

/// Parses and draws the SVG at `target` through the toolkit's bounded SVG reader: large enough to stay sharp at the
/// highest zoom, but at most [`SVG_SHOWN`] a side.
fn load_svg(target: &Target) -> Result<Loaded, String> {
    use gui_svg::tree::draw::{render, tiny_skia::Transform};
    let bytes = std::fs::read(&target.path).map_err(|e| e.to_string())?;
    let tree = gui_svg::tree::parse(&bytes, &gui_svg::tree::Limits::default(), &gui_svg::tree::usvg::Options::default()).map_err(|e| e.to_string())?;
    let size = tree.size();
    let (w, h) = (f64::from(size.width()), f64::from(size.height()));
    if !(w > 0.0 && h > 0.0) {
        return Err("The image has no size.".into());
    }
    // A vector image draws sharp at any size: at the highest zoom on a screen of two pixels a point, keeping its
    // aspect, within the largest side kept.
    let scale = (ZOOM_MAX / 100.0 * 2.0).min(f64::from(SVG_SHOWN) / w).min(f64::from(SVG_SHOWN) / h);
    let (pw, ph) = (((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1));
    let pixmap = render(&tree, Transform::from_scale(scale as f32, scale as f32), pw, ph, 0, MAX_ALLOC).map_err(|e| e.message)?;
    // Premultiplied, which is what halving it wants too: transparent edges do not darken.
    let top = image::RgbaImage::from_raw(pw, ph, pixmap.data().to_vec()).ok_or("The drawn image has the wrong size.")?;
    let pictures = levels(top, egui::ColorImage::from_rgba_premultiplied);
    Ok(Loaded { pictures, info: Info { width: w.round() as u32, height: h.round() as u32, format: "SVG".into(), color: None } })
}

/// The colour channels (`RGBA`) and the bits per channel of `color`.
fn color_text(color: image::ExtendedColorType) -> (&'static str, u16) {
    use image::ExtendedColorType as C;
    let channels = match color.channel_count() {
        1 => "Grayscale",
        2 => "Grayscale with alpha",
        3 => "RGB",
        _ => "RGBA",
    };
    let channels = if matches!(color, C::Unknown(_)) { "Indexed" } else { channels };
    let bits = color.bits_per_pixel() / u16::from(color.channel_count().max(1));
    (channels, bits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cache keeps a file's details by its signature, forgets a changed file, and makes room in one batch.
    #[test]
    fn caches_details_by_signature() {
        let t = |name: &str, size: u64| Target { path: PathBuf::from(format!("/cache-test/{name}")), remote: None, size: Some(size), modified: None };
        let info = |w: u32| Info { width: w, height: 1, format: "PNG".into(), color: None };
        cache::put(&t("a.png", 10), info(7));
        assert_eq!(cache::get(&t("a.png", 10)), Some(info(7)));
        // Changed in place (another size): another signature, nothing known yet.
        assert_eq!(cache::get(&t("a.png", 11)), None);
        cache::put(&t("a.png", 10), info(8));
        assert_eq!(cache::get(&t("a.png", 10)), Some(info(8)), "a fresh result replaces the old");
        cache::forget(&t("a.png", 10));
        assert_eq!(cache::get(&t("a.png", 10)), None);
        // Past the limit, the batch used longest ago goes at once; the newest stays.
        for i in 0..=cache::MOST {
            cache::put(&t(&format!("{i}.png"), 1), info(i as u32));
        }
        assert!(cache::len() <= cache::MOST);
        assert!(cache::len() <= cache::MOST - cache::DROP + 2);
        assert_eq!(cache::get(&t("0.png", 1)), None);
        assert_eq!(cache::get(&t(&format!("{}.png", cache::MOST), 1)), Some(info(cache::MOST as u32)));
    }

    fn target_of(path: PathBuf) -> Target {
        Target { path, remote: None, size: None, modified: None }
    }

    #[test]
    fn decodes_a_large_image_at_full_size_with_halved_copies() {
        let dir = std::env::temp_dir().join(format!("cyberdog-preview-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.png");
        image::RgbaImage::from_pixel(3000, 1500, image::Rgba([10, 200, 250, 255])).save(&path).unwrap();
        let l = load(&target_of(path.clone())).unwrap();
        assert_eq!((l.info.width, l.info.height), (3000, 1500));
        let sizes: Vec<_> = l.pictures.iter().map(|p| p.size).collect();
        assert_eq!(sizes, [[3000, 1500], [1500, 750], [750, 375]]);
        assert_eq!(l.info.format, "PNG");
        assert_eq!(l.info.color, Some(("RGBA", 8)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_what_is_not_an_image() {
        let dir = std::env::temp_dir().join(format!("cyberdog-preview-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("fake.png");
        std::fs::write(&path, b"not an image").unwrap();
        assert!(load(&target_of(path)).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn refuses_an_image_too_wide_before_decoding_it() {
        let dir = std::env::temp_dir().join(format!("cyberdog-preview-wide-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wide.png");
        image::GrayImage::new(MAX_SIDE + 1, 1).save(&path).unwrap();
        let e = load(&target_of(path)).err().unwrap();
        assert!(e.contains("16385 × 1"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn draws_an_svg_sharp_for_the_highest_zoom() {
        let dir = std::env::temp_dir().join(format!("cyberdog-preview-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("logo.svg");
        std::fs::write(&path, r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><rect width="200" height="100" fill="#0df8f7"/></svg>"##).unwrap();
        let l = load(&target_of(path)).unwrap();
        assert_eq!((l.info.width, l.info.height, l.info.format.as_str(), l.info.color), (200, 100, "SVG", None));
        // 800 % on a screen of two pixels a point: 16 times its size.
        assert_eq!(l.pictures[0].size, [3200, 1600]);
        assert_eq!(l.pictures.last().unwrap().size, [800, 400]);
        let px = l.pictures[0].pixels[1600 * 3200 / 2 + 10];
        assert_eq!((px.r(), px.g(), px.b()), (0x0d, 0xf8, 0xf7));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downloads_only_small_files_of_known_size_from_a_connection() {
        let ctx = egui::Context::default();
        let at = Location::new("server:", "photos");
        let entry = |size| crate::model::FileEntry { name: "a.jpg".into(), is_dir: false, size, modified: None, ..Default::default() };
        let mut p = Preview::default();
        assert!(p.follow(&ctx, &at, Some(&entry(Some(REMOTE_MAX + 1)))).is_none());
        assert!(matches!(&p.shown, Shown::Skipped(why) if why.contains("up to")));
        assert!(p.follow(&ctx, &at, Some(&entry(None))).is_none());
        assert!(matches!(&p.shown, Shown::Skipped(why) if why.contains("size")));
        // A small one loads once the cursor has rested on it, from the connection.
        assert!(p.follow(&ctx, &at, Some(&entry(Some(1000)))).is_none());
        std::thread::sleep(SETTLE);
        let target = p.follow(&ctx, &at, Some(&entry(Some(1000)))).unwrap();
        assert_eq!(target.remote, Some(at.join("a.jpg")));
        // One load at a time: no second one while it runs.
        assert!(p.follow(&ctx, &at, Some(&entry(Some(1000)))).is_none());
    }

    /// A fetched file is kept under its signature, found again, replaced by a newer fetch, and dropped when the kept
    /// ones pass the limit or it fails to load.
    #[test]
    fn keeps_fetched_copies() {
        let src = std::env::temp_dir().join(format!("cyberdog-preview-copies-test-{}", std::process::id()));
        std::fs::create_dir_all(&src).unwrap();
        let t = |name: &str| Target {
            path: PathBuf::new(),
            remote: Some(Location::new("copies-test:", name)),
            size: Some(5),
            modified: None,
        };
        let fetched = |name: &str| {
            let p = src.join(name);
            std::fs::write(&p, b"bytes").unwrap();
            p
        };
        let before = copies::bytes();
        let a = t("a.png");
        assert!(copies::get(&a).is_none() && !copies::has(&a));
        let kept = copies::put(&a, &fetched("a.png"));
        assert!(kept.starts_with(copies::dir()) && kept.extension().is_some_and(|e| e == "png"));
        assert!(!src.join("a.png").exists(), "moved, not copied");
        assert!(copies::has(&a));
        assert_eq!(copies::get(&a), Some(kept.clone()));
        // Fetched again: the newer copy replaces the old, which leaves the disk.
        let again = copies::put(&a, &fetched("a.png"));
        assert!(again != kept && !kept.exists() && again.exists());
        assert_eq!(copies::bytes(), before + 5);
        // Gone from the disk behind its back: not found, and no longer counted.
        std::fs::remove_file(&again).unwrap();
        assert!(copies::get(&a).is_none());
        assert_eq!(copies::bytes(), before);
        // Forgotten: removed from the disk too.
        let b = t("b.png");
        let kept = copies::put(&b, &fetched("b.png"));
        copies::forget(&b);
        assert!(!kept.exists() && copies::get(&b).is_none());
        std::fs::remove_dir_all(&src).unwrap();
    }

    #[test]
    fn knows_image_names() {
        assert!(is_image("a.PNG") && is_image("b.jpeg") && is_image("c.webp"));
        assert!(is_image("x.svg") && is_image("y.SVGZ"));
        assert!(!is_image("a.txt") && !is_image("png") && !is_image("z.tiff"));
    }
}
