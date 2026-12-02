//! The address bar above a pane's files, in the way of Windows Explorer's:
//!
//! - the place as crumbs, root first (the drive, `/`, or the connection's name); a click on one goes there;
//! - an arrow after each crumb lists the folders in it, to go to one (the next crumb's siblings);
//! - a click on the folder icon or on the empty room after the crumbs turns the bar into a text field holding the
//!   whole path, selected, the caret at its end; Enter goes there, Escape or a click elsewhere gives the crumbs back;
//! - the arrow beside the icon offers the common places (Home, Desktop, Documents, …) and the drives;
//! - at the end, an arrow offers the places recently visited on this connection (or on the local disks), kept between
//!   runs, and a button refreshes the folder.
//!
//! Crumbs that do not fit stand behind a `«` at the start that lists them.

use crate::i18n::tr;
use cyberdog_rclone::Location;
use gui::behavior::IconId;
use gui::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _, Trigger};
use gui::ui::menu::MenuItem;
use gui::ui::primitives::IconSpec;
use gui::ui::text::TextField;
use std::collections::HashMap;

/// The bar's height.
const HEIGHT: f32 = 28.0;
/// The room a chevron button takes beside a crumb.
const CHEVRON: f32 = 20.0;
/// The room the icon and the places arrow take at the start, and the recent arrow and refresh at the end.
const START: f32 = 26.0 + CHEVRON;
const END: f32 = CHEVRON + 26.0 + 6.0;

/// The folders listed in a place, for its arrow's menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Children {
    Loading,
    Ready(Vec<String>),
    Failed(String),
}

/// The bar's own state.
#[derive(Default)]
pub struct AddressBar {
    /// The text field shows in place of the crumbs.
    editing: bool,
    /// The field has asked for the focus since it opened (once, in its first pass).
    focused: bool,
    /// The frame in which the bar first saw it was asked to edit: the field opens in a later frame. A click that
    /// opened it is still in the input of that frame's other passes, and the field under the pointer would take it
    /// and put the caret there, losing the selection.
    asked_in: Option<u64>,
    /// Each place's folders, listed for its arrow's menu while this place is shown.
    children: HashMap<Location, Children>,
}

/// What the bar is shown with.
pub struct AddressIn<'a> {
    pub at: &'a Location,
    /// The root crumb's name: the drive (`C:`), `/`, a share, or the connection.
    pub root: String,
    /// The icon of the place: a folder, a connection's cloud, a bucket.
    pub icon: IconSpec<'static>,
    /// The places the first arrow offers, with their names, in order.
    pub places: Vec<(String, Location)>,
    /// The places visited recently on this connection or on the local disks, the latest first.
    pub recent: &'a [Location],
    /// The search shown in place of the folder's items, as `search:words`: it follows the crumbs.
    pub search: Option<&'a str>,
    /// The text the field edits.
    pub text: &'a mut String,
    /// How a place reads in the recent list.
    pub label: &'a dyn Fn(&Location) -> String,
}

/// What the bar asks for.
#[derive(Default)]
pub struct AddressOut {
    pub navigate: Option<Location>,
    /// Enter in the field: go to the typed place.
    pub submitted: bool,
    /// The field was left without going anywhere: show the place again.
    pub cancelled: bool,
    /// It was left with Escape, not by a click or Tab elsewhere: the keyboard goes back to the files.
    pub escaped: bool,
    pub refresh: bool,
    /// Places whose folders an arrow's menu needs listed.
    pub list: Vec<Location>,
    /// The bar was used: its pane becomes the active one.
    pub touched: bool,
}

impl AddressBar {
    /// The place changed: the folders listed for the old one go.
    pub fn moved(&mut self) {
        self.children.clear();
        self.editing = false;
    }

    /// Opens the text field over the crumbs, its text selected.
    pub fn edit(&mut self) {
        self.editing = true;
        self.focused = false;
        self.asked_in = None;
    }

    /// A listing asked for an arrow's menu came back.
    pub fn listed(&mut self, at: Location, result: Result<Vec<String>, String>) {
        if self.children.contains_key(&at) {
            self.children.insert(at, result.map_or_else(Children::Failed, Children::Ready));
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui, input: AddressIn<'_>) -> AddressOut {
        let mut out = AddressOut::default();
        let width = ui.available_width();
        // The toolkit lays the body out in measuring passes before the real one, at other widths: the bar only takes
        // its room there, registering nothing. Its parts would register their ids a second time at other places
        // (which egui reports as a second use), and the field would spend its one focus request in a pass that is
        // thrown away.
        if gui::ui::runtime::measure::active(ui.ctx()) {
            ui.allocate_space(egui::vec2(width, HEIGHT));
            return out;
        }
        let (rect, room) = ui.allocate_exact_size(egui::vec2(width, HEIGHT), egui::Sense::click());
        let frame_nr = ui.ctx().cumulative_frame_nr();
        let asked_in = *self.asked_in.get_or_insert(frame_nr);
        if self.editing && asked_in < frame_nr {
            self.field(ui, rect, input.text, &input.icon, &mut out);
            return out;
        }
        if self.editing {
            ui.ctx().request_repaint();
        }
        frame(ui, rect);
        let crumbs = crumbs(input.at, &input.root);
        let mut inner = ui.new_child(egui::UiBuilder::new().id_salt("crumbs").max_rect(rect.shrink2(egui::vec2(3.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
        inner.set_clip_rect(rect.intersect(ui.clip_rect()));
        inner.spacing_mut().item_spacing.x = 0.0;
        let id = ui.scope_id().with("address");
        // The place's icon edits the path; beside it, joined to it, the arrow of the common places (on this computer).
        let (icon, places) = if input.places.is_empty() {
            (flat_icon(&mut inner, id.with("icon"), &input.icon, &tr("Edit the path")), None)
        } else {
            let (icon, arrow) = pair(&mut inner, id.with("icon"), Part::Icon(&input.icon), &tr("Edit the path"), &tr("Common places"), Chevron::Down);
            (icon, Some(arrow))
        };
        if icon.clicked() {
            self.edit();
            out.touched = true;
        }
        if let Some(places) = places {
            gui::ui::menu::Menu::new(tr("Common places")).id_salt("places").opened_by(&places, Trigger::Press).show(&mut inner, |ui, _| {
                for (name, at) in &input.places {
                    if MenuItem::new(name.clone()).show(ui).ran {
                        out.navigate = Some(at.clone());
                    }
                }
            });
        }
        // The crumbs that fit, the leading ones that do not behind `«`.
        let font = look(&inner).font;
        let widths: Vec<f32> =
            crumbs.iter().map(|(name, _)| inner.painter().layout_no_wrap(name.clone(), font.clone(), egui::Color32::WHITE).size().x + PAD * 2.0 + ARROW).collect();
        let search_width = input.search.map_or(0.0, |s| inner.painter().layout_no_wrap(s.to_string(), font.clone(), egui::Color32::WHITE).size().x + PAD * 2.0);
        let room_for = (rect.width() - START - END - CHEVRON - search_width).max(0.0);
        let mut first = 0;
        while first + 1 < crumbs.len() && widths[first..].iter().sum::<f32>() > room_for {
            first += 1;
        }
        if first > 0 {
            let more = flat_chevron(&mut inner, id.with("more"), Chevron::DoubleLeft, &tr("Folders above"));
            gui::ui::menu::Menu::new(tr("Folders above")).id_salt("above").opened_by(&more, Trigger::Press).show(&mut inner, |ui, _| {
                for (name, at) in crumbs[..first].iter().rev() {
                    if MenuItem::new(name.clone()).show(ui).ran {
                        out.navigate = Some(at.clone());
                    }
                }
            });
        }
        for (n, (name, at)) in crumbs[first..].iter().enumerate() {
            // The crumb and its arrow, one piece: the arrow lists the folders in the crumb's folder.
            let (crumb, arrow) = pair(&mut inner, id.with(("crumb", n)), Part::Text(name), name, &tr("Folders in it"), Chevron::Right);
            if crumb.clicked() {
                out.navigate = Some(at.clone());
                out.touched = true;
            }
            let children = &mut self.children;
            gui::ui::menu::Menu::new(tr("Folders")).id_salt(("folders", n)).opened_by(&arrow, Trigger::Press).show(&mut inner, |ui, _| {
                match children.get(at) {
                    None => {
                        children.insert(at.clone(), Children::Loading);
                        out.list.push(at.clone());
                        MenuItem::new(tr("Loading…")).enabled(false).show(ui);
                    }
                    Some(Children::Loading) => {
                        MenuItem::new(tr("Loading…")).enabled(false).show(ui);
                    }
                    Some(Children::Failed(e)) => {
                        MenuItem::new(e.clone()).enabled(false).show(ui);
                    }
                    Some(Children::Ready(names)) if names.is_empty() => {
                        MenuItem::new(tr("No folders")).enabled(false).show(ui);
                    }
                    Some(Children::Ready(names)) => {
                        for name in names {
                            if MenuItem::new(name.clone()).show(ui).ran {
                                out.navigate = Some(at.join(name));
                            }
                        }
                    }
                }
            });
        }
        // A search after the folder searched: clicking it edits it, as the path does.
        if let Some(search) = input.search {
            let r = flat_text(&mut inner, id.with("search"), search, &tr("Edit the search"));
            if r.clicked() {
                self.edit();
                out.touched = true;
            }
        }
        // The end of the bar: the recent places and refresh, at its far edge.
        let end = egui::Rect::from_min_max(egui::pos2(rect.right() - END, rect.top() + 3.0), egui::pos2(rect.right() - 3.0, rect.bottom() - 3.0));
        let mut tail = ui.new_child(egui::UiBuilder::new().id_salt("tail").max_rect(end).layout(egui::Layout::right_to_left(egui::Align::Center)));
        tail.spacing_mut().item_spacing.x = 0.0;
        let refresh = flat_icon(&mut tail, id.with("refresh"), &IconSpec::svg(IconId::new("refresh")), &tr("Refresh"));
        if refresh.clicked() {
            out.refresh = true;
            out.touched = true;
        }
        let recent = flat_chevron(&mut tail, id.with("recent"), Chevron::Down, &tr("Recent places"));
        gui::ui::menu::Menu::new(tr("Recent places")).id_salt("recent").opened_by(&recent, Trigger::Press).show(&mut tail, |ui, _| {
            // Folders only: a place inside an archive is the archive file's, not a folder to go back to.
            let others: Vec<&Location> = input.recent.iter().filter(|l| *l != input.at && !l.is_archive()).collect();
            if others.is_empty() {
                MenuItem::new(tr("No recent places")).enabled(false).show(ui);
            }
            for at in others {
                if MenuItem::new((input.label)(at)).show(ui).ran {
                    out.navigate = Some(at.clone());
                }
            }
        });
        // The empty room after the crumbs edits the path, as a click on the icon does.
        if room.clicked() {
            self.edit();
            out.touched = true;
        }
        if out.navigate.is_some() {
            out.touched = true;
        }
        out
    }

    /// The text field in the bar's place, its text selected when it opens, the caret at its end. A press anywhere
    /// else gives the crumbs back, as Escape does: the field does not always hear that it lost the focus (the first
    /// time it opens), so the press is watched here too. The place's icon stays before the text.
    fn field(&mut self, ui: &mut egui::Ui, rect: egui::Rect, text: &mut String, icon: &IconSpec<'static>, out: &mut AddressOut) {
        let mut field = TextField::new(tr("Path"), Bind::bound(text)).leading(icon.clone()).keeps_on_escape().mono().submits().select_on_focus();
        let opening = !std::mem::replace(&mut self.focused, true);
        if opening {
            // The field opens with the focus, through the toolkit so its text part takes it, and its whole text
            // selected. `select_on_focus` alone keeps the caret where a press put it when focus comes with a mouse
            // button event over the field (a click from another field), so the selection is asked for outright.
            field = field.request_focus(gui::ui::runtime::focus::FocusRequest::Take).select_all(true);
        }
        let edit = field.show_at(ui, rect);
        let pressed_elsewhere = !opening && ui.input(|i| i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|at| !rect.contains(at)));
        if edit.submitted {
            self.editing = false;
            out.submitted = true;
            out.touched = true;
        } else if edit.escaped || edit.text_lost_focus || pressed_elsewhere {
            self.editing = false;
            out.cancelled = true;
            out.escaped = edit.escaped;
        }
    }
}

/// The frame of a text field in the file list's well colour, so the bar reads as the place to type a path; the search
/// box beside it has the same.
pub fn frame(ui: &egui::Ui, rect: egui::Rect) {
    let look = look(ui);
    ui.painter().rect(rect, 4.0, look.fill, egui::Stroke::new(1.0, look.edge), egui::StrokeKind::Inside);
}

/// The theme's colours and body font as its text fields have them, for what the bar paints itself: egui's own visuals
/// and text styles are not the theme's on every system (on Windows they read faint beside the toolkit's fields).
pub struct Look {
    /// Text and icons.
    pub ink: egui::Color32,
    /// Quiet text: a placeholder, a note.
    pub faint: egui::Color32,
    /// A field's edge at rest.
    pub edge: egui::Color32,
    /// A field's fill.
    pub fill: egui::Color32,
    /// The body text's face and size.
    pub font: egui::FontId,
}

pub fn look(ui: &egui::Ui) -> Look {
    use gui::ui::style::{Ink, StyleCx, SurfaceKind};
    let env = gui::ui::runtime::env::Env::of(ui);
    let scx = StyleCx::of_env(ui.ctx(), &env);
    let tokens = scx.tokens;
    Look {
        ink: scx.ink(Ink::OnPanel).egui(),
        faint: scx.color(tokens.color.text.faint).egui(),
        edge: scx.color(tokens.color.line.control_edge).egui(),
        fill: scx.surface(SurfaceKind::Well).fill,
        font: egui::FontId::proportional(tokens.typography.body.size),
    }
}

/// The room around a crumb's name, and an arrow's width.
const PAD: f32 = 6.0;
const ARROW: f32 = 14.0;
/// The corners of a button's highlight: just rounded.
const RADIUS: u8 = 3;

/// What the first part of a [`pair`] shows.
enum Part<'a> {
    Text(&'a str),
    Icon(&'a IconSpec<'static>),
}

/// The highlight of a part under the pointer, or held down.
fn highlight(ui: &egui::Ui, r: &egui::Response) -> Option<egui::Color32> {
    let ink = look(ui).ink;
    if r.is_pointer_button_down_on() {
        Some(ink.gamma_multiply(0.16))
    } else if r.hovered() {
        Some(ink.gamma_multiply(0.09))
    } else {
        None
    }
}

/// `spec` drawn in `rect`, at the toolkit's icon size, centred.
fn icon_in(ui: &mut egui::Ui, id: egui::Id, rect: egui::Rect, spec: &IconSpec<'static>) {
    let spec = spec.clone();
    // A child that takes no room in `ui`: its row's place was taken already, and a scope here would move it back. Named
    // by its button: unnamed children of one ui share an id, and so would the icons in them.
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id.with("icon")).max_rect(rect).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)));
    gui::ui::display::Picture::painter("", gui::ui::list::ThumbAspect::SQUARE, move |pcx, r| pcx.with_draw(|draw| draw.icon(r, &spec))).show(&mut child);
}

/// Which way a drawn chevron points.
#[derive(Clone, Copy)]
enum Chevron {
    Right,
    Down,
    DoubleLeft,
}

/// A chevron drawn with two strokes, centred in `rect`.
fn chevron_in(ui: &egui::Ui, rect: egui::Rect, way: Chevron) {
    let c = rect.center();
    let stroke = egui::Stroke::new(1.3, look(ui).ink.gamma_multiply(0.75));
    let s = 3.0;
    let line = |points: [egui::Pos2; 3]| {
        ui.painter().line(points.to_vec(), stroke);
    };
    match way {
        Chevron::Right => line([c + egui::vec2(-s * 0.6, -s), c + egui::vec2(s * 0.6, 0.0), c + egui::vec2(-s * 0.6, s)]),
        Chevron::Down => line([c + egui::vec2(-s, -s * 0.6), c + egui::vec2(0.0, s * 0.6), c + egui::vec2(s, -s * 0.6)]),
        Chevron::DoubleLeft => {
            for dx in [-2.0, 2.5] {
                line([c + egui::vec2(dx + s * 0.6, -s), c + egui::vec2(dx - s * 0.6, 0.0), c + egui::vec2(dx + s * 0.6, s)]);
            }
        }
    }
}

fn pointing_hand(ui: &egui::Ui, r: &egui::Response) {
    if r.hovered() {
        gui::ui::runtime::cursor::request(ui.ctx(), gui::behavior::CursorIcon::PointingHand.into(), gui::behavior::CursorPriority::Part);
    }
}

/// A part and its arrow drawn as one piece: no gap between them, a light highlight over both while the pointer is on
/// either, a stronger one on the part it is on. Returns the part's response and the arrow's (which opens a menu).
fn pair(ui: &mut egui::Ui, id: egui::Id, first: Part<'_>, label: &str, arrow_label: &str, way: Chevron) -> (egui::Response, egui::Response) {
    let h = HEIGHT - 6.0;
    let font = look(ui).font;
    let first_w = match &first {
        Part::Text(name) => ui.painter().layout_no_wrap((*name).to_string(), font.clone(), egui::Color32::WHITE).size().x + PAD * 2.0,
        Part::Icon(_) => h,
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(first_w + ARROW, h), egui::Sense::hover());
    let first_rect = egui::Rect::from_min_size(rect.min, egui::vec2(first_w, h));
    let arrow_rect = egui::Rect::from_min_max(egui::pos2(first_rect.right(), rect.top()), rect.max);
    let a = ui.interact(first_rect, id.with("part"), egui::Sense::click()).on_hover_text(label);
    let b = ui.interact(arrow_rect, id.with("arrow"), egui::Sense::click()).on_hover_text(arrow_label);
    if a.hovered() || b.hovered() {
        ui.painter().rect_filled(rect, RADIUS, look(ui).ink.gamma_multiply(0.05));
    }
    if let Some(fill) = highlight(ui, &a) {
        ui.painter().rect_filled(first_rect, egui::CornerRadius { nw: RADIUS, sw: RADIUS, ne: 0, se: 0 }, fill);
    }
    if let Some(fill) = highlight(ui, &b) {
        ui.painter().rect_filled(arrow_rect, egui::CornerRadius { nw: 0, sw: 0, ne: RADIUS, se: RADIUS }, fill);
    }
    match first {
        Part::Text(name) => {
            let ink = look(ui).ink;
            let galley = ui.painter().layout_no_wrap(name.to_string(), font, ink);
            let at = egui::pos2(first_rect.left() + PAD, first_rect.center().y - galley.size().y / 2.0);
            ui.painter().galley(at, galley, ink);
        }
        Part::Icon(spec) => icon_in(ui, id, first_rect, spec),
    }
    chevron_in(ui, arrow_rect, way);
    pointing_hand(ui, &a);
    pointing_hand(ui, &b);
    (a, b)
}

/// A square button with an icon and the bar's light highlight.
pub fn flat_icon(ui: &mut egui::Ui, id: egui::Id, spec: &IconSpec<'static>, label: &str) -> egui::Response {
    let h = HEIGHT - 6.0;
    // A measuring pass only takes the room (see `AddressBar::show`).
    if gui::ui::runtime::measure::active(ui.ctx()) {
        // No widget of its own: the enclosing ui's response, which no click reaches here.
        ui.allocate_space(egui::vec2(h, h));
        return ui.response();
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(h, h), egui::Sense::hover());
    let r = ui.interact(rect, id, egui::Sense::click()).on_hover_text(label);
    if let Some(fill) = highlight(ui, &r) {
        ui.painter().rect_filled(rect, RADIUS, fill);
    }
    icon_in(ui, id, rect, spec);
    pointing_hand(ui, &r);
    r
}

/// A text button with the bar's light highlight, in italics: what the bar shows that is not a folder.
fn flat_text(ui: &mut egui::Ui, id: egui::Id, text: &str, label: &str) -> egui::Response {
    let font = look(ui).font;
    let color = look(ui).ink;
    let format = egui::TextFormat { font_id: font, color, italics: true, ..Default::default() };
    let galley = ui.painter().layout_job(egui::text::LayoutJob::single_section(text.to_string(), format));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(galley.size().x + PAD * 2.0, HEIGHT - 6.0), egui::Sense::hover());
    let r = ui.interact(rect, id, egui::Sense::click()).on_hover_text(label);
    if let Some(fill) = highlight(ui, &r) {
        ui.painter().rect_filled(rect, RADIUS, fill);
    }
    ui.painter().galley(egui::pos2(rect.left() + PAD, rect.center().y - galley.size().y / 2.0), galley, color);
    pointing_hand(ui, &r);
    r
}

/// A narrow button with a drawn chevron and the bar's light highlight.
fn flat_chevron(ui: &mut egui::Ui, id: egui::Id, way: Chevron, label: &str) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ARROW + 4.0, HEIGHT - 6.0), egui::Sense::hover());
    let r = ui.interact(rect, id, egui::Sense::click()).on_hover_text(label);
    if let Some(fill) = highlight(ui, &r) {
        ui.painter().rect_filled(rect, RADIUS, fill);
    }
    chevron_in(ui, rect, way);
    pointing_hand(ui, &r);
    r
}

/// The crumbs of `at`, root first: each one's name and place. The root is named `root`; inside an archive, the
/// archive is a crumb and the folders in it follow.
pub fn crumbs(at: &Location, root: &str) -> Vec<(String, Location)> {
    let mut out = Vec::new();
    let mut here = Some(at.clone());
    while let Some(l) = here {
        let parent = l.parent();
        let name = if parent.is_none() { root.to_string() } else { l.name().to_string() };
        out.push((name, l));
        here = parent;
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crumbs_run_from_the_root() {
        let names = |at: &Location, root: &str| crumbs(at, root).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(names(&Location::new("filen:", "directory/blabla"), "filen"), ["filen", "directory", "blabla"]);
        assert_eq!(names(&Location::new("filen:", ""), "filen"), ["filen"]);
        let c = crumbs(&Location::new("r2:", "site/img"), "r2");
        assert_eq!(c[1].1, Location::new("r2:", "site"));
        // Inside an archive: the archive, then the folders in it.
        let zip = Location::archive_root(&Location::new("/", "home/me/a.zip")).join("docs");
        assert_eq!(names(&zip, "/"), ["/", "home", "me", "a.zip", "docs"]);
    }
}
