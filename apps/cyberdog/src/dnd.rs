//! Dragging files: rows dragged within a pane or to the other one, and files dropped on a pane from the desktop or a
//! file manager.
//!
//! A pane takes a drop in two ways. A folder row (and `..`) takes it into that folder: the table's `Onto` drop kinds.
//! Everywhere else over the pane (a file row, the empty space below the rows, the scroll bar, the path bar, the tab
//! strip) the pane's own target takes it into the folder the pane shows: [`PaneTarget`], registered before the table so
//! a folder row, registered after it, wins where both lie.

use crate::model::PARENT;
use cyberdog_rclone::Location;
use gui::behavior::{CopyKeys, DropOperation};
use gui::egui::{Pos2, Rect};
use gui::ui::contract::DropAt;
use gui::ui::runtime::drag::{DropMark, DropTarget, OsFiles};
use std::path::PathBuf;

/// What a drag of a pane's rows carries: the folder they are in, and each one's name and whether it is a folder.
#[derive(Clone, Debug, PartialEq)]
pub struct FileDrag {
    pub from: Location,
    pub items: Vec<(String, bool)>,
}

/// A drop a pane took: what to put where.
#[derive(Clone, Debug, PartialEq)]
pub struct Drop {
    /// The folder the files go into.
    pub into: Location,
    /// Copy instead of move: Ctrl (Option on macOS) was held, and always for files from outside the app.
    pub copy: bool,
    pub what: Dropped,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Dropped {
    /// Rows of a pane.
    Rows(FileDrag),
    /// Files from the desktop or a file manager, by their local paths.
    Desktop(Vec<PathBuf>),
}

impl Drop {
    /// What the drop moves or copies: each source and whether it is a folder.
    pub fn sources(&self) -> Vec<(Location, bool)> {
        match &self.what {
            Dropped::Rows(drag) => drag.items.iter().map(|(name, is_dir)| (drag.from.join(name), *is_dir)).collect(),
            Dropped::Desktop(paths) => paths.iter().map(|p| (Location::local(p), p.is_dir())).collect(),
        }
    }
}

/// Whether `a` is `b` or lies inside it, by the paths as shown, so places inside archives count too.
fn within(a: &Location, b: &Location) -> bool {
    let (a, b) = (a.display(), b.display());
    a == b || ((b.ends_with('/') || b.ends_with(':')) && a.starts_with(&b)) || a.starts_with(&format!("{b}/"))
}

/// Whether the dragged rows may go into `into`: not back into the folder they are in, and no folder into itself or a
/// folder inside it.
pub fn rows_may_land(drag: &FileDrag, into: &Location) -> bool {
    !drag.items.is_empty() && *into != drag.from && !drag.items.iter().any(|(name, is_dir)| *is_dir && within(into, &drag.from.join(name)))
}

/// The local paths of files from outside the app. While files only hover, some platforms tell their types alone.
fn desktop_paths(files: &OsFiles) -> Vec<PathBuf> {
    files.files.iter().filter_map(|f| f.path.clone()).collect()
}

/// Whether files from outside the app may go into `into`: not into the folder they are in, and no folder into itself
/// or a folder inside it. Files whose paths are not known yet (still hovering) are let through.
pub fn desktop_may_land(files: &OsFiles, into: &Location) -> bool {
    desktop_paths(files).iter().all(|p| {
        let at = Location::local(p);
        at.parent().as_ref() != Some(into) && !within(into, &at)
    })
}

/// The folder a drop on the row `at` of a pane showing `folder` goes into: the row's folder, or the parent for `..`.
/// `None` for a file row, which leaves the drop to the pane.
pub fn row_folder(at: &DropAt<String>, folder: &Location, is_dir: impl Fn(&str) -> bool) -> Option<Location> {
    let DropAt::Onto(name) = at else { return None };
    if name == PARENT {
        folder.parent()
    } else if is_dir(name) {
        Some(folder.join(name))
    } else {
        None
    }
}

/// Builds the drop a table row or the pane took, from the drag's payload.
pub fn drop_of(into: Location, op: DropOperation, rows: Option<&FileDrag>, desktop: Option<&OsFiles>) -> Option<Drop> {
    if let Some(drag) = rows {
        return rows_may_land(drag, &into).then(|| Drop { into, copy: op != DropOperation::Move, what: Dropped::Rows(drag.clone()) });
    }
    let paths = desktop_paths(desktop?);
    (!paths.is_empty()).then_some(Drop { into, copy: true, what: Dropped::Desktop(paths) })
}

/// Hands a drag of local files that left the window to the system, so another application (a file manager, the
/// desktop) can take them: the system drag follows the still-held button and the in-app drag ends. Runs each frame.
/// Only X11 (and XWayland) windows can start one; elsewhere a drag stays inside the app.
pub fn hand_out(ctx: &gui::egui::Context) {
    if !cfg!(all(unix, not(target_os = "macos"), not(target_os = "android"))) {
        return;
    }
    let Some(drag) = gui::ui::runtime::drag::active::<FileDrag>(ctx) else { return };
    if !drag.from.is_local() {
        return;
    }
    let (pos, window) = ctx.input(|i| (i.pointer.latest_pos(), i.viewport_rect()));
    // The held button keeps the pointer grabbed by the window, so it reports positions past its edges.
    if pos.is_some_and(|p| window.contains(p)) {
        return;
    }
    let paths: Vec<PathBuf> = drag.items.iter().map(|(name, _)| crate::worker::local_path(&drag.from.join(name))).collect();
    ctx.send_viewport_cmd(gui::egui::ViewportCommand::StartFileDrag(paths));
    gui::ui::runtime::drag::cancel(ctx, gui::behavior::CancelReason::Dismissed);
}

/// The target over a whole pane: a drop anywhere a folder row does not take it lands in the folder the pane shows.
pub struct PaneTarget<'a> {
    pub folder: &'a Location,
    /// The pane's rect, which the drop mark outlines.
    pub rect: Rect,
}

impl DropTarget<FileDrag> for PaneTarget<'_> {
    type Drop = Drop;

    fn accept(&self, drag: &FileDrag, _: Pos2, op: DropOperation) -> Option<Drop> {
        drop_of(self.folder.clone(), op, Some(drag), None)
    }

    fn mark(&self, _: &Drop) -> DropMark {
        DropMark::Into(self.rect)
    }

    fn copy_keys(&self) -> CopyKeys {
        CopyKeys::Platform
    }
}

impl DropTarget<OsFiles> for PaneTarget<'_> {
    type Drop = Drop;

    fn accept(&self, files: &OsFiles, _: Pos2, _: DropOperation) -> Option<Drop> {
        if !desktop_may_land(files, self.folder) {
            return None;
        }
        // While the files hover their paths may not be known: the drop is built from the dropped files.
        Some(drop_of(self.folder.clone(), DropOperation::Copy, None, Some(files)).unwrap_or(Drop {
            into: self.folder.clone(),
            copy: true,
            what: Dropped::Desktop(Vec::new()),
        }))
    }

    fn mark(&self, _: &Drop) -> DropMark {
        DropMark::Into(self.rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drag(from: &str, items: &[(&str, bool)]) -> FileDrag {
        FileDrag { from: Location::new("/", from), items: items.iter().map(|(n, d)| (n.to_string(), *d)).collect() }
    }

    #[test]
    fn rows_land_elsewhere_only() {
        let d = drag("home/me", &[("docs", true), ("a.txt", false)]);
        assert!(rows_may_land(&d, &Location::new("/", "tmp")));
        assert!(rows_may_land(&d, &Location::new("/", "home")), "the parent folder");
        assert!(!rows_may_land(&d, &Location::new("/", "home/me")), "the folder they are in");
        assert!(!rows_may_land(&d, &Location::new("/", "home/me/docs")), "a folder into itself");
        assert!(!rows_may_land(&d, &Location::new("/", "home/me/docs/2024")), "a folder into its own subfolder");
        assert!(rows_may_land(&d, &Location::new("/", "home/me/docs2")), "a sibling whose name starts the same");
        assert!(rows_may_land(&d, &Location::new("gdrive:", "home/me/docs")), "another drive");
    }

    #[test]
    fn row_folders() {
        let here = Location::new("/", "home/me");
        let is_dir = |n: &str| n == "docs";
        assert_eq!(row_folder(&DropAt::Onto("docs".into()), &here, is_dir), Some(Location::new("/", "home/me/docs")));
        assert_eq!(row_folder(&DropAt::Onto(PARENT.into()), &here, is_dir), Some(Location::new("/", "home")));
        assert_eq!(row_folder(&DropAt::Onto("a.txt".into()), &here, is_dir), None, "a file row leaves the drop to the pane");
        assert_eq!(row_folder(&DropAt::Onto(PARENT.into()), &Location::new("/", ""), is_dir), None);
    }

    #[test]
    fn moves_unless_copy_keys() {
        let d = drag("home/me", &[("a.txt", false)]);
        let into = Location::new("/", "tmp");
        assert!(!drop_of(into.clone(), DropOperation::Move, Some(&d), None).unwrap().copy);
        assert!(drop_of(into.clone(), DropOperation::Copy, Some(&d), None).unwrap().copy);
        assert!(drop_of(d.from.clone(), DropOperation::Move, Some(&d), None).is_none());
        let sources = drop_of(into, DropOperation::Move, Some(&d), None).unwrap().sources();
        assert_eq!(sources, vec![(Location::new("/", "home/me/a.txt"), false)]);
    }
}
