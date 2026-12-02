//! The services' logos, from `assets/connections`, shrunk and embedded by the build script. A logo is named after
//! the identifier the app already has for its service: rclone's back-end name with spaces as hyphens
//! (`drive`, `google-photos`), or for an S3 provider `s3-` and rclone's provider value in lower case
//! (`s3-cloudflare`), `s3` for one without a logo of its own.
//!
//! Each logo is decoded and turned into a texture the first time it is shown, and kept for the rest of the run.

use crate::icons::Picture;
use gui::ui::primitives::IconSpec;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

include!(concat!(env!("OUT_DIR"), "/logos.rs"));

/// The logos made into textures so far, by name; `None` for one whose PNG did not decode.
static LOADED: LazyLock<Mutex<HashMap<&'static str, Option<&'static Picture>>>> = LazyLock::new(Default::default);

/// The names a service's logo may have, the most fitting first: an S3 provider's own, then S3's.
pub fn names(kind: &str, s3_provider: Option<&str>) -> Vec<String> {
    match (kind, s3_provider.filter(|p| !p.is_empty())) {
        ("s3", Some(p)) => vec![format!("s3-{}", p.to_ascii_lowercase()), "s3".into()],
        _ => vec![kind.replace(' ', "-")],
    }
}

/// The logo of the service `kind` (an S3 one by its provider), as an icon; `None` when there is none.
pub fn of(ctx: &egui::Context, kind: &str, s3_provider: Option<&str>) -> Option<IconSpec<'static>> {
    names(kind, s3_provider).iter().find_map(|name| picture(ctx, name)).map(|p| IconSpec::glyph(p))
}

/// The logo `name` as a texture, made the first time it is asked for.
fn picture(ctx: &egui::Context, name: &str) -> Option<&'static Picture> {
    let (key, bytes) = LOGOS.iter().find(|(n, _)| *n == name)?;
    let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    *loaded.entry(key).or_insert_with(|| {
        let rgba = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?.to_rgba8();
        let image = egui::ColorImage::from_rgba_unmultiplied([rgba.width() as usize, rgba.height() as usize], rgba.as_raw());
        let texture = ctx.load_texture(format!("logo:{key}"), image, egui::TextureOptions::LINEAR);
        let picture: &'static Picture = Box::leak(Box::new(Picture { texture: texture.id() }));
        // Kept for the run, as the picture that names it is.
        std::mem::forget(texture);
        Some(picture)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_service() {
        assert_eq!(names("drive", None), ["drive"]);
        assert_eq!(names("google photos", None), ["google-photos"]);
        assert_eq!(names("s3", Some("Cloudflare")), ["s3-cloudflare", "s3"]);
        assert_eq!(names("s3", None), ["s3"]);
    }

    /// Every embedded logo decodes, and the common services have one.
    #[test]
    fn logos_load() {
        let ctx = egui::Context::default();
        for (name, _) in LOGOS {
            assert!(picture(&ctx, name).is_some(), "{name}.png does not decode");
        }
        for (kind, provider) in [("drive", None), ("onedrive", None), ("dropbox", None), ("s3", Some("Cloudflare")), ("s3", Some("Exaba")), ("b2", None)] {
            assert!(of(&ctx, kind, provider).is_some(), "no logo for {kind} {provider:?}");
        }
        assert!(of(&ctx, "alias", None).is_none());
    }
}
