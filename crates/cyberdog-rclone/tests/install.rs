//! Downloads the current rclone release for real. Ignored by default (it fetches about 25 MB from rclone.org); run it
//! with a target folder:
//!
//! ```text
//! CYBERDOG_INSTALL_DIR=/some/folder cargo test -p cyberdog-rclone --test install -- --ignored
//! ```

use cyberdog_rclone::install::{self, Progress};
use std::path::PathBuf;

#[test]
#[ignore = "downloads rclone from rclone.org"]
fn downloads_and_verifies_the_current_release() {
    let dir = std::env::var_os("CYBERDOG_INSTALL_DIR").map(PathBuf::from).expect("set CYBERDOG_INSTALL_DIR");
    let mut steps = Vec::new();
    let mut last = 0;
    let path = install::download(&dir, &mut |p| {
        if let Progress::Downloading { done, .. } = p {
            assert!(done >= last);
            last = done;
        }
        if steps.last() != Some(&std::mem::discriminant(&p)) {
            steps.push(std::mem::discriminant(&p));
        }
    })
    .unwrap();
    assert_eq!(steps.len(), 3, "checking, downloading, verifying");
    assert!(path.is_file());
    let out = std::process::Command::new(&path).arg("version").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && text.starts_with("rclone v"), "{text}");
    println!("{}: {}", path.display(), text.lines().next().unwrap_or(""));
}
