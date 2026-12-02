//! Permissions and owners as the panes' Permissions and Owner columns and Properties show them.

/// `rwxr-xr-x` for the low twelve bits of `mode`: set-user-ID and set-group-ID as `s` (`S` without execute), the
/// sticky bit as `t` (`T`), as `ls -l` writes them.
pub fn mode_text(mode: u32) -> String {
    let mut out: Vec<char> = (0..9).rev().map(|i| if mode & (1 << i) == 0 { '-' } else { ['x', 'w', 'r'][i % 3] }).collect();
    let special = |out: &mut Vec<char>, at: usize, bit: u32, set: char| {
        if mode & bit != 0 {
            out[at] = if out[at] == 'x' { set } else { set.to_ascii_uppercase() };
        }
    };
    special(&mut out, 2, 0o4000, 's');
    special(&mut out, 5, 0o2000, 's');
    special(&mut out, 8, 0o1000, 't');
    out.into_iter().collect()
}

#[cfg(unix)]
mod names {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};

    type Cache = Mutex<HashMap<u32, String>>;

    /// The name of `id`, looked up once: an id without an entry (a file from another system, a removed user) shows as
    /// its number.
    fn cached(cache: &'static OnceLock<Cache>, id: u32, look: impl FnOnce(u32) -> Option<String>) -> String {
        let cache = cache.get_or_init(Cache::default);
        if let Some(name) = cache.lock().ok().and_then(|c| c.get(&id).cloned()) {
            return name;
        }
        let name = look(id).unwrap_or_else(|| id.to_string());
        if let Ok(mut c) = cache.lock() {
            c.insert(id, name.clone());
        }
        name
    }

    pub fn user(uid: u32) -> String {
        static CACHE: OnceLock<Cache> = OnceLock::new();
        cached(&CACHE, uid, |uid| uzers::get_user_by_uid(uid).map(|u| u.name().to_string_lossy().into_owned()))
    }

    pub fn group(gid: u32) -> String {
        static CACHE: OnceLock<Cache> = OnceLock::new();
        cached(&CACHE, gid, |gid| uzers::get_group_by_gid(gid).map(|g| g.name().to_string_lossy().into_owned()))
    }
}

#[cfg(unix)]
pub use names::{group, user};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_read_as_ls_writes_them() {
        assert_eq!(mode_text(0o755), "rwxr-xr-x");
        assert_eq!(mode_text(0o640), "rw-r-----");
        assert_eq!(mode_text(0o4755), "rwsr-xr-x");
        assert_eq!(mode_text(0o2644), "rw-r-Sr--");
        assert_eq!(mode_text(0o1777), "rwxrwxrwt");
        assert_eq!(mode_text(0o1776), "rwxrwxrwT");
    }

    #[cfg(unix)]
    #[test]
    fn root_has_a_name() {
        assert_eq!(user(0), "root");
        assert!(!group(0).is_empty());
    }
}
