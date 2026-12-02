//! The transfer queue: one row per copy or move rclone runs, with its progress.

use crate::i18n::tr;
use crate::model::human_size;
use crate::worker::TransferUpdate;
use gui::theme::variant::Tone;
use chrono::{DateTime, Local};
use gui::behavior::IconId;
use gui::theme::TypeRole;
use gui::ui::display::{Divider, Elide, Icon, Progress, Shade};
use gui::ui::contract::Props as _;
use gui::ui::primitives::IconSpec;
use cyberdog_rclone::Location;
use skeleton_ui::prelude::*;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Queued,
    Running,
    Done,
    Failed(String),
    Stopped,
}

pub struct Transfer {
    pub id: u64,
    pub name: String,
    pub mv: bool,
    /// A sync of the folder `from` onto the folder `to`.
    pub sync: bool,
    /// A folder and everything in it.
    pub is_dir: bool,
    pub from: Location,
    pub to: Location,
    pub job: Option<i64>,
    pub state: State,
    pub bytes: i64,
    pub total: i64,
    pub speed: f64,
    pub eta: Option<f64>,
    pub current: String,
    pub started: DateTime<Local>,
    pub ended: Option<DateTime<Local>>,
}

impl Transfer {
    pub fn new(id: u64, mv: bool, from: Location, to: Location, is_dir: bool) -> Self {
        let name = from.name().to_string();
        Self {
            id,
            name,
            mv,
            sync: false,
            is_dir,
            from,
            to,
            job: None,
            state: State::Queued,
            bytes: 0,
            total: 0,
            speed: 0.0,
            eta: None,
            current: String::new(),
            started: Local::now(),
            ended: None,
        }
    }

    pub fn active(&self) -> bool {
        matches!(self.state, State::Queued | State::Running)
    }

    /// Applies a worker update; returns whether the transfer just ended.
    pub fn apply(&mut self, u: TransferUpdate) -> bool {
        match u {
            TransferUpdate::Started(job) => {
                self.job = Some(job);
                self.state = State::Running;
            }
            TransferUpdate::Progress(s) => {
                // The counts only grow: the reading taken as a job ends can come back empty (rclone has let go of
                // its stats), which would leave a small file's row at "0 B".
                self.bytes = self.bytes.max(s.bytes);
                self.total = self.total.max(s.total_bytes).max(self.bytes);
                self.speed = s.speed;
                self.eta = s.eta;
                self.current = s.transferring.first().map(|t| t.name.clone()).unwrap_or_default();
            }
            TransferUpdate::Finished(st) => {
                if self.state != State::Stopped {
                    self.state = if st.success { State::Done } else { State::Failed(st.error) };
                }
                if self.state == State::Done {
                    self.bytes = self.total;
                }
                self.ended = Some(Local::now());
                return true;
            }
            TransferUpdate::Failed(e) => {
                self.state = State::Failed(e);
                self.ended = Some(Local::now());
                return true;
            }
        }
        false
    }

    /// Marks the transfer stopped by the user.
    pub fn stopped(&mut self) {
        self.state = State::Stopped;
        self.ended = Some(Local::now());
    }

    fn fraction(&self) -> f32 {
        match self.state {
            State::Done => 1.0,
            _ if self.total > 0 => (self.bytes as f64 / self.total as f64) as f32,
            _ => 0.0,
        }
    }

    /// `Copy · /home/me → gdrive:backup`.
    fn route(&self) -> String {
        if self.sync {
            return tr(&format!("Sync · {} → {}", self.from.shown(), self.to.shown()));
        }
        let from = self.from.parent().map(|l| l.shown()).unwrap_or_else(|| self.from.shown());
        let to = self.to.parent().map(|l| l.shown()).unwrap_or_else(|| self.to.shown());
        tr(&format!("{} · {from} → {to}", if self.mv { "Move" } else { "Copy" }))
    }

    /// How far it is or how it ended.
    fn status(&self) -> String {
        let amount = |b: i64| human_size(b.max(0) as u64);
        match &self.state {
            State::Queued => tr("Waiting"),
            State::Running => {
                let mut s = tr(&format!("{} of {}", amount(self.bytes), amount(self.total)));
                if self.speed > 0.0 {
                    s += &format!(" · {}/s", human_size(self.speed as u64));
                }
                if let Some(eta) = self.eta.filter(|e| *e > 0.0) {
                    s += &format!(" · {}", tr(&format!("{} left", duration(eta))));
                }
                s
            }
            // A size nothing reported (a folder whose size could not be read) is left out, not shown as 0 B.
            State::Done if self.total == 0 && self.is_dir => tr("Done"),
            State::Done => tr(&format!("Done · {}", amount(self.total))),
            State::Failed(e) => tr(&format!("Failed: {e}")),
            State::Stopped => tr("Stopped"),
        }
    }

    /// `Started 14:02` while it runs, `14:02 · took 1m 05s` once it ended.
    fn times(&self) -> String {
        let at = |t: &DateTime<Local>| {
            if t.date_naive() == Local::now().date_naive() { crate::datetime::time(t) } else { crate::datetime::short(t) }
        };
        match self.ended {
            Some(end) => {
                let took = (end - self.started).num_milliseconds().max(0) as f64 / 1000.0;
                tr(&format!("{} · took {}", at(&self.started), duration(took)))
            }
            None => tr(&format!("Started {}", at(&self.started))),
        }
    }
}

fn duration(secs: f64) -> String {
    let s = secs.round() as u64;
    if s >= 3600 { format!("{}h {:02}m", s / 3600, (s % 3600) / 60) } else if s >= 60 { format!("{}m {:02}s", s / 60, s % 60) } else { format!("{s}s") }
}

/// What the user asked of the queue this frame.
#[derive(Default)]
pub struct QueueOutput {
    pub stop: Vec<u64>,
    pub clear: bool,
    /// Open the transfer's copy in its app.
    pub open: Option<u64>,
    /// Show the folder the transfer went into.
    pub show: Option<u64>,
    /// Take the ended transfer off the list.
    pub remove: Option<u64>,
}

/// The queue panel: a header with Clear Finished, then one record per transfer, newest first: the item's icon, its
/// name and route, its progress or how it ended, when it ran, and buttons to open it, show its folder, and stop it or
/// take it off the list.
pub fn show(ui: &mut Ui, list: &[Transfer]) -> QueueOutput {
    let mut out = QueueOutput::default();
    let running = list.iter().filter(|t| t.active()).count();
    let title = tr(&if running > 0 { format!("Transfers · {running} running") } else { "Transfers".to_string() });
    Bar::new(tr("Transfers"), BarKind::Tool).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            Text::new(title.clone()).role(TypeRole::BodyStrong).show(ui);
        });
        // The bar's end edge (its clip: the bar is measured in a very wide pass), on the title's line.
        let bar = egui::Rect::from_x_y_ranges(ui.min_rect().left()..=ui.clip_rect().right(), ui.min_rect().y_range());
        // At the end edge of the bar, centred on its height.
        if list.iter().any(|t| !t.active()) && small_icon_button(ui, bar, "trash", "Clear Finished") {
            out.clear = true;
        }
    });
    // The toolkit's own scrolling body, not a bare egui::ScrollArea: the shell lays the body out in several measuring
    // sweeps a frame, and a bare scroll area registers its id on each, which egui's debug build flags as an ID clash.
    Stack::new().pad(gui::ui::contract::Pad::Control).fill().surface(gui::ui::style::SurfaceKind::Sunken).scroll(gui::ui::contract::Scroll::vertical()).show(ui, |ui, _| {
        if list.is_empty() {
            Text::new(tr("No transfers. Drag files to the other pane, or select them and press F6 to copy.")).shade(Shade::Muted).show(ui);
        }
        for (n, t) in list.iter().rev().enumerate() {
            if n > 0 {
                Divider::horizontal().show(ui);
            }
            // A light highlight behind the record under the pointer: its slot is taken before the record is drawn,
            // so the record lies over it, and filled once the record's size is known.
            let slot = ui.painter().add(egui::Shape::Noop);
            let drawn = ui.push_id(t.id, |ui| record(ui, t, &mut out)).response.rect;
            let area = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), drawn.y_range()).expand2(egui::vec2(2.0, 3.0));
            if ui.rect_contains_pointer(area) {
                let fill = crate::address::look(ui).ink.gamma_multiply(0.08);
                ui.painter().set(slot, egui::epaint::RectShape::filled(area, 4.0, fill));
            }
        }
    });
    out
}

/// A button no taller than a line of text at the end of `bar`, so the bar keeps its height: the icon `icon`, a soft
/// highlight and the pointing hand under the pointer, and `label` as its tooltip and accessible name. Returns whether
/// it was clicked.
fn small_icon_button(ui: &mut Ui, bar: egui::Rect, icon: &'static str, label: &str) -> bool {
    // The body is laid out in measuring passes before the real one. The button sits at the bar's end, outside the
    // layout, so it takes part in the real pass only: in a measuring pass it would register its id a second time,
    // which egui reports as a second use of it.
    if gui::ui::runtime::measure::active(ui.ctx()) {
        return false;
    }
    let label = tr(label);
    // A square as tall as a line of text at the end of `bar`, the highlight filling it and the icon centred in it:
    // the same margin on every side.
    let side = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
    let square = egui::Rect::from_center_size(egui::pos2(bar.right() - side / 2.0, bar.center().y), egui::vec2(side, side));
    let r = ui.interact(square, ui.scope_id().with(("small_icon_button", icon)), egui::Sense::click()).on_hover_text(label.clone());
    if r.hovered() {
        ui.painter().rect_filled(square, 4.0, crate::address::look(ui).ink.gamma_multiply(0.10));
        gui::ui::runtime::cursor::request(ui.ctx(), gui::behavior::CursorIcon::PointingHand.into(), gui::behavior::CursorPriority::Part);
    }
    let spec = IconSpec::svg(IconId::new(icon));
    let inner = egui::Rect::from_center_size(square.center(), egui::vec2(side - 6.0, side - 6.0));
    ui.scope_builder(egui::UiBuilder::new().id_salt(("small_icon", icon)).max_rect(inner).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)), |ui| {
        gui::ui::display::Picture::painter(label, gui::ui::list::ThumbAspect::SQUARE, move |pcx, rect| pcx.with_draw(|draw| draw.icon(rect, &spec))).show(ui);
    });
    r.clicked()
}

/// One of a record's buttons: the icon `icon` named `label`, with the pointing hand and its name as a tooltip while
/// the pointer is on it. Returns whether it was clicked.
fn action(ui: &mut Ui, icon: &'static str, label: &str) -> bool {
    let label = tr(label);
    let shown = IconButton::new(IconSpec::svg(IconId::new(icon))).label(label.clone()).tooltip(label).show(ui);
    if shown.response.hovered() {
        gui::ui::runtime::cursor::request(ui.ctx(), gui::behavior::CursorIcon::PointingHand.into(), gui::behavior::CursorPriority::Part);
    }
    shown.clicked()
}

/// One transfer's record.
fn record(ui: &mut Ui, t: &Transfer, out: &mut QueueOutput) {
    let icon = |name: &'static str| IconSpec::svg(IconId::new(name));
    // The item at the start edge, its times and buttons at the end edge.
    Row::new().fill_width().align(gui::ui::layout::RowAlign::SpaceBetween).show(ui, |ui, _| {
        Row::new().show(ui, |ui, _| {
            let (kind, tint) = match &t.state {
                State::Done => (if t.is_dir { "folder" } else { "file" }, Some(Tone::Good)),
                State::Failed(_) => ("close", Some(Tone::Bad)),
                _ => (if t.is_dir { "folder" } else { "file" }, None),
            };
            let mut mark = Icon::new(icon(kind));
            if let Some(tone) = tint {
                mark = mark.tone(tone);
            }
            mark.show(ui);
            Stack::new().gap(gui::ui::contract::Gap::None).show(ui, |ui, _| {
                Text::new(t.name.clone()).role(TypeRole::BodyStrong).elide(Elide::Middle).show(ui);
                Text::new(t.route()).role(TypeRole::Caption).shade(Shade::Muted).elide(Elide::Start).show(ui);
                if t.active() {
                    Progress::new(t.fraction()).show(ui);
                }
                let mut status = Text::new(t.status()).role(TypeRole::Caption).elide(Elide::End);
                match t.state {
                    State::Failed(_) => status = status.tone(Tone::Bad),
                    State::Done => status = status.tone(Tone::Good),
                    _ => status = status.shade(Shade::Muted),
                }
                status.show(ui);
            });
        });
        Row::new().show(ui, |ui, _| {
            Text::new(t.times()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
            if t.state == State::Done && !t.is_dir && action(ui, "float", "Open") {
                out.open = Some(t.id);
            }
            if action(ui, "folder_open", "Show in Folder") {
                out.show = Some(t.id);
            }
            if t.active() {
                if action(ui, "square", "Stop") {
                    out.stop.push(t.id);
                }
            } else if action(ui, "close", "Remove from List") {
                out.remove = Some(t.id);
            }
        });
    });
}
