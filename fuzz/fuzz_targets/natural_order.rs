//! The order of names in every listing (`natural`): a total order, as sorting needs (Rust's sort may panic on one
//! that is not).
#![no_main]

use cyberdog_rclone::natural;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|names: (String, String, String)| {
    let (a, b, c) = (&names.0, &names.1, &names.2);
    let ab = natural(a, b);
    assert_eq!(ab, natural(b, a).reverse(), "not antisymmetric: {a:?} {b:?}");
    assert_eq!(ab.is_eq(), a == b, "equal but different: {a:?} {b:?}");
    if ab.is_le() && natural(b, c).is_le() {
        assert!(natural(a, c).is_le(), "not transitive: {a:?} {b:?} {c:?}");
    }
    let mut all = [a.as_str(), b.as_str(), c.as_str()];
    all.sort_by(|x, y| natural(x, y));
});
