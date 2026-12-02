//! Icons: the system's icon for each file type (as Explorer and Finder show it), and coloured icons from the toolkit's
//! set for folders and wherever the system has none (Linux, a lookup that failed, the moment before one loads).
//!
//! System icons come from `file_icon_provider` on Windows and macOS. The system keys most icons on the extension alone,
//! so one placeholder file per extension in a temporary folder stands in for every file of that type, local or on a
//! connection. Programs, shortcuts and icon files carry their own icon, so a local one is looked up by its own path.
//! Folders keep the toolkit's folder in amber: the shell's picture for a folder at this size is a narrow,
//! thumbnail-style one, not the flat folder of a list view. Lookups run in the background; a row shows the coloured
//! fallback until its icon arrives.

use crate::model::{FileEntry, PARENT};
use cyberdog_rclone::Location;
use gui::behavior::IconId;
use gui::ui::contract::MemoProps;
use gui::ui::primitives::{Glyph, IconSpec};
use gui::ui::style::DataColor;
use std::collections::HashMap;
use std::path::PathBuf;

/// Pixels asked of the system: sharp at twice the row icon's size.
#[cfg(any(windows, target_os = "macos"))]
pub const PIXELS: u16 = 32;

/// What an icon is looked up by.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconKey {
    Folder,
    /// A lowercase extension, `""` for a file without one.
    Extension(String),
    /// A local file whose icon is its own (`.exe`, `.lnk`, `.ico`).
    Own(PathBuf),
}

/// An icon the system gave: RGBA pixels.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Paints one texture (a system icon, a service's logo) into the icon square.
pub(crate) struct Picture {
    pub(crate) texture: egui::TextureId,
}

impl MemoProps for Picture {
    fn key(&self, key: &mut gui::ui::contract::MemoKey) {
        key.feed_hash(&self.texture);
    }
}

impl Glyph for Picture {
    fn paint(&self, painter: &egui::Painter, _: &gui::ui::style::UiTokens, rect: egui::Rect, _: egui::Color32, _: bool) {
        let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        painter.image(self.texture, rect, uv, egui::Color32::WHITE);
    }
}

enum Slot {
    /// Asked for; the lookup has not answered.
    Pending,
    /// The system's icon. Leaked: one small value per file type, alive as long as the app.
    Ready(&'static Picture),
    /// The system had none: the fallback stays.
    None,
}

/// The icons known so far, and the lookups to start.
pub struct FileIcons {
    slots: HashMap<IconKey, Slot>,
    /// Keep the textures alive.
    textures: Vec<egui::TextureHandle>,
    /// Keys seen this frame that have no slot yet: the app starts their lookups.
    wanted: Vec<IconKey>,
    /// Whether system icons are looked up at all (not on Linux).
    system: bool,
}

impl FileIcons {
    pub fn new() -> Self {
        Self { slots: HashMap::new(), textures: Vec::new(), wanted: Vec::new(), system: cfg!(any(windows, target_os = "macos")) }
    }

    /// The icon of `entry` in the folder `at`.
    pub fn of(&mut self, entry: &FileEntry, at: &Location) -> IconSpec<'static> {
        if entry.name == PARENT {
            return IconSpec::svg(IconId::new("chevron_up"));
        }
        let key = key_of(entry, at);
        // Folders keep the toolkit's folder: the shell's picture for a folder is a narrow, thumbnail-style one.
        if self.system && key != IconKey::Folder {
            match self.slots.get(&key) {
                Some(Slot::Ready(picture)) => return IconSpec::glyph(*picture),
                Some(_) => {}
                None => {
                    self.slots.insert(key.clone(), Slot::Pending);
                    self.wanted.push(key.clone());
                }
            }
        }
        fallback(&key)
    }

    /// The lookups to start: each key once.
    pub fn take_wanted(&mut self) -> Vec<IconKey> {
        std::mem::take(&mut self.wanted)
    }

    /// A lookup answered.
    pub fn arrived(&mut self, ctx: &egui::Context, key: IconKey, pixels: Option<Pixels>) {
        let slot = match pixels {
            Some(p) if p.width > 0 && p.rgba.len() == (p.width * p.height * 4) as usize => {
                let image = egui::ColorImage::from_rgba_unmultiplied([p.width as usize, p.height as usize], &p.rgba);
                let texture = ctx.load_texture(format!("file-icon:{key:?}"), image, egui::TextureOptions::LINEAR);
                let picture: &'static Picture = Box::leak(Box::new(Picture { texture: texture.id() }));
                self.textures.push(texture);
                Slot::Ready(picture)
            }
            _ => Slot::None,
        };
        self.slots.insert(key, slot);
    }
}

/// Files whose icon is their own, not their type's.
const OWN_ICON: [&str; 4] = ["exe", "lnk", "ico", "url"];

fn key_of(entry: &FileEntry, at: &Location) -> IconKey {
    if entry.is_dir {
        return IconKey::Folder;
    }
    let ext = extension(&entry.name);
    if at.is_local() && OWN_ICON.contains(&ext.as_str()) {
        let path = std::path::Path::new(&at.fs).join(&at.path).join(&entry.name);
        return IconKey::Own(path);
    }
    IconKey::Extension(ext)
}

/// The lowercase extension of `name`; none for a dotfile such as `.bashrc`.
pub fn extension(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.len() <= 16 => ext.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Looks up the system's icon for `key`; runs off the UI thread. `placeholders` is a folder for stand-in files.
pub fn look_up(key: &IconKey, placeholders: &std::path::Path) -> Option<Pixels> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let path = match key {
            IconKey::Folder => {
                std::fs::create_dir_all(placeholders).ok()?;
                placeholders.to_owned()
            }
            IconKey::Extension(ext) => {
                std::fs::create_dir_all(placeholders).ok()?;
                let file = placeholders.join(if ext.is_empty() { "file".to_string() } else { format!("file.{ext}") });
                if !file.exists() {
                    std::fs::write(&file, b"").ok()?;
                }
                file
            }
            IconKey::Own(path) => path.clone(),
        };
        let icon = file_icon_provider::get_file_icon(&path, PIXELS).ok()?;
        Some(Pixels { width: icon.width, height: icon.height, rgba: icon.pixels })
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (key, placeholders);
        None
    }
}

/// What kind of file an extension names, for the coloured fallback icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Image,
    Text,
    Code,
    Archive,
    Media,
    Program,
    Other,
}

pub fn kind_of(ext: &str) -> Kind {
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "ico" | "tif" | "tiff" | "heic" | "avif" | "raw" => Kind::Image,
        "txt" | "md" | "pdf" | "doc" | "docx" | "odt" | "rtf" | "csv" | "xls" | "xlsx" | "ppt" | "pptx" | "log" => Kind::Text,
        "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp" | "cs" | "go" | "java" | "kt" | "rb" | "php" | "html" | "css"
        | "json" | "toml" | "yaml" | "yml" | "xml" | "sh" | "ps1" | "bat" | "sql" => Kind::Code,
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "dmg" => Kind::Archive,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "mp4" | "mkv" | "avi" | "mov" | "webm" => Kind::Media,
        "exe" | "msi" | "app" | "apk" | "deb" | "rpm" | "dll" | "so" => Kind::Program,
        _ => Kind::Other,
    }
}

/// A colour that reads on both light and dark surfaces.
pub fn tint(r: u8, g: u8, b: u8) -> DataColor {
    DataColor(egui::Color32::from_rgb(r, g, b))
}

/// The toolkit icon, coloured by kind, shown where the system has no icon.
fn fallback(key: &IconKey) -> IconSpec<'static> {
    let (icon, color) = match key {
        IconKey::Folder => ("folder", tint(232, 176, 58)),
        IconKey::Own(_) => ("app_window", tint(86, 156, 214)),
        IconKey::Extension(ext) => match kind_of(ext) {
            Kind::Image => ("image", tint(176, 110, 214)),
            Kind::Text => ("text", tint(86, 156, 214)),
            Kind::Code => ("file", tint(78, 186, 120)),
            Kind::Archive => ("layers", tint(214, 150, 60)),
            Kind::Media => ("play", tint(222, 96, 96)),
            Kind::Program => ("app_window", tint(86, 156, 214)),
            Kind::Other => ("file", tint(150, 160, 172)),
        },
    };
    IconSpec::svg(IconId::new(icon)).data_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions() {
        assert_eq!(extension("Report.PDF"), "pdf");
        assert_eq!(extension("archive.tar.gz"), "gz");
        assert_eq!(extension(".bashrc"), "");
        assert_eq!(extension("README"), "");
        assert_eq!(extension("trailing."), "");
    }

    #[test]
    fn programs_on_a_connection_share_their_type_icon() {
        let exe = FileEntry { name: "setup.exe".into(), is_dir: false, size: Some(1), modified: None, ..Default::default() };
        assert_eq!(key_of(&exe, &Location::new("s3:", "b")), IconKey::Extension("exe".into()));
        let local = Location::local(std::path::Path::new(if cfg!(windows) { r"C:\x" } else { "/x" }));
        assert!(matches!(key_of(&exe, &local), IconKey::Own(_)));
        let dir = FileEntry { name: "src".into(), is_dir: true, size: None, modified: None, ..Default::default() };
        assert_eq!(key_of(&dir, &local), IconKey::Folder);
    }

    #[cfg(windows)]
    #[test]
    fn the_system_has_icons_for_common_types() {
        let dir = std::env::temp_dir().join(format!("cyberdog-icons-test-{}", std::process::id()));
        for key in [IconKey::Extension("txt".into()), IconKey::Extension("zip".into()), IconKey::Extension("pdf".into())] {
            let icon = look_up(&key, &dir).unwrap_or_else(|| panic!("no icon for {key:?}"));
            assert!(icon.width > 0 && icon.rgba.len() == (icon.width * icon.height * 4) as usize, "{key:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
