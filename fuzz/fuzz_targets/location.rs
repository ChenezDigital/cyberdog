//! What a person types into the path bar (`Location::parse`), and walking the place it names.
#![no_main]

use cyberdog_rclone::Location;
use libfuzzer_sys::fuzz_target;
use std::path::Path;

fuzz_target!(|text: &str| {
    let Some(at) = Location::parse(text, Path::new("/home/user")) else {
        return;
    };
    let _ = (at.display(), at.shown(), at.name(), at.remote_name(), at.is_local(), at.is_archive());
    // Inside an archive at that place, and back out.
    let inside = Location::archive_root(&at).join("doc.txt");
    let _ = (inside.display(), inside.archive_file(), inside.outer_is_local());
    // Going up always reaches the top: every step drops a part of the path.
    let mut up = Some(at);
    let mut steps = 0;
    while let Some(place) = up {
        up = place.parent();
        steps += 1;
        assert!(steps <= text.len() + 2, "parent() does not reach the top");
    }
});
