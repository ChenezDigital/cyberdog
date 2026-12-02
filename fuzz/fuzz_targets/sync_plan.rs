//! The plan read from `rclone check`'s output (`SyncPlan::from_check`): any lines, as rclone could send them.
#![no_main]

use cyberdog_rclone::{SyncPlan, natural};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|lines: Vec<String>| {
    let plan = SyncPlan::from_check(&serde_json::json!({ "combined": lines }));
    let changes = plan.changes();
    assert_eq!(changes.len(), plan.add.len() + plan.replace.len() + plan.delete.len());
    assert!(changes.windows(2).all(|w| natural(w[0].1, w[1].1).is_le()), "changes are not in order");
    let _ = plan.is_empty();
});
