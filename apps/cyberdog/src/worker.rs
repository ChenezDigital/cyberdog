//! Work off the UI thread: listings, file operations and transfers. Each job sends one or more [`Msg`]s back.

use crate::model::{FileEntry, list_local};
use crate::secrets::SecretSpec;
use cyberdog_rclone::{Daemon, JobStatus, Location, Provider, Rc, Remote, Stats};
use skeleton_ui::core::JobHandle;
use std::time::Duration;

pub enum Msg {
    Daemon(Result<Daemon, String>),
    Remotes(Result<Vec<Remote>, String>),
    Providers(Result<Vec<Provider>, String>),
    /// A folder listing for the tab `tab`, from its navigation number `generation`.
    Listed { tab: u64, generation: u64, result: Result<Vec<FileEntry>, String> },
    /// The top level of the bucketed connection `remote`, listed for its bucket picker.
    Buckets { remote: String, result: Result<Vec<FileEntry>, String> },
    /// The folders in `at`, for an address bar arrow's menu in the tab `tab`.
    Folders { tab: u64, at: Location, result: Result<Vec<FileEntry>, String> },
    /// More of what a search in the tab `tab` finds, for its listing `generation`.
    Found { tab: u64, generation: u64, items: Vec<FileEntry> },
    /// The search ended: whether it stopped at its most, or why it failed.
    Searched { tab: u64, generation: u64, result: Result<bool, String> },
    /// How far getting rclone has come, for the status bar.
    Installing(String),
    /// The WSL distributions, for the drive picker.
    Wsl(Vec<crate::drives::Drive>),
    /// A file-type icon the system gave, or `None`.
    Icon { key: crate::icons::IconKey, pixels: Option<crate::icons::Pixels> },
    /// The config file rclone reads and writes.
    ConfigPath(Result<String, String>),
    /// Every connection's settings in rclone.conf, for Manage Connections.
    Configs(Result<std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>, String>),
    /// An edited connection was saved; `Ok` carries a warning when its passwords could not go to the keyring.
    RemoteUpdated { name: String, spec: Option<SecretSpec>, result: Result<Option<String>, String> },
    /// A file operation ended; the folders in `refresh` changed.
    Done { what: String, result: Result<(), String>, refresh: Vec<Location> },
    /// A remote was deleted.
    RemoteChanged { what: String, result: Result<(), String> },
    /// A remote was created; `Ok` carries a warning when its passwords could not go to the keyring.
    /// `start`: the bucket to start in, from New Connection.
    RemoteCreated { name: String, spec: SecretSpec, start: Option<String>, result: Result<Option<String>, String> },
    /// The keyring was read at start-up; secrets found are in the rclone client.
    SecretsLoaded,
    /// Typed passwords are in the rclone client; `Ok` carries a warning when they could not go to the keyring.
    Unlocked { remote: String, keyring: bool, result: Result<Option<String>, String> },
    Transfer { id: u64, update: TransferUpdate },
    /// The latest release; `manual` when the user asked (Preferences › Check Now) rather than the start-up check.
    Release { result: Result<crate::update::Release, String>, manual: bool },
    /// How far installing an update has come.
    UpdateProgress(String),
    /// An update was installed in place of the running copy, at this path.
    Updated(Result<std::path::PathBuf, String>),
    /// A file to open in the system's app: local, or a remote one copied to a local file first.
    Fetched { result: Result<std::path::PathBuf, String>, with: Option<crate::pane::OpenWith> },
    /// A file's text for the preview of `at`.
    Previewed { at: Location, result: Result<Text, String> },
    /// The preview panel's image for `target`.
    /// The dry run of a sync, for the dialog that asks to go ahead.
    SyncPlanned { from: Location, to: Location, result: Result<cyberdog_rclone::SyncPlan, String> },
    PreviewLoaded { target: crate::preview::Target, result: Result<crate::preview::Loaded, String> },
    /// The files in the folders of the properties dialog and their total size.
    Sized { at: Vec<Location>, result: Result<(u64, u64), String> },
}

/// A file read for the preview.
pub struct Text {
    /// The bytes as read, for the editor to decode in the encoding it finds (or is told).
    pub bytes: Vec<u8>,
    /// Only the first [`PREVIEW_LIMIT`] bytes were read.
    pub cut: bool,
    /// The file is not text.
    pub binary: bool,
}

/// The most of a file the preview reads.
pub const PREVIEW_LIMIT: u64 = 32 * 1024 * 1024;

/// The path on disk of a local location (of the archive file, for a place in a local archive).
pub fn local_path(at: &Location) -> std::path::PathBuf {
    // On Windows with its own separator throughout, so the path reads as Windows writes it wherever it is shown.
    if cfg!(windows) {
        return std::path::Path::new(&at.fs).join(at.path.replace('/', "\\"));
    }
    std::path::Path::new(&at.fs).join(&at.path)
}

// --- archives --------------------------------------------------------------------------------------------------------

/// The archive file `at` lies in, on this computer, and its kind: the file itself when it is local, else a copy
/// downloaded from its connection and kept while it does not change there (size and time).
pub fn archive_file(rc: Option<&Rc>, at: &Location) -> Result<(std::path::PathBuf, crate::archive::Kind), String> {
    let file = at.archive_file();
    let kind = crate::archive::kind_of(file.name()).ok_or_else(|| format!("“{}” is not an archive Cyberdog opens", file.name()))?;
    if file.is_local() {
        return Ok((local_path(&file), kind));
    }
    let rc = rc.ok_or("rclone is not running")?;
    type Copies = std::sync::Mutex<std::collections::HashMap<String, ((i64, String), std::path::PathBuf)>>;
    static COPIES: std::sync::OnceLock<Copies> = std::sync::OnceLock::new();
    let copies = COPIES.get_or_init(Default::default);
    let stamp = remote_stamp(rc, &file)?;
    let key = file.display();
    if let Some((held, path)) = copies.lock().unwrap_or_else(|e| e.into_inner()).get(&key)
        && *held == stamp
        && path.is_file()
    {
        return Ok((path.clone(), kind));
    }
    let dir = std::env::temp_dir().join(format!("cyberdog-archives-{}", std::process::id())).join(format!("{:016x}", hash(&key)));
    let path = fetch_into(rc, &file, &dir)?;
    copies.lock().unwrap_or_else(|e| e.into_inner()).insert(key, (stamp, path.clone()));
    Ok((path, kind))
}

/// A file's size and time on its connection, which tell whether a downloaded copy is still the same file.
fn remote_stamp(rc: &Rc, file: &Location) -> Result<(i64, String), String> {
    let folder = file.parent().unwrap_or_else(|| file.clone());
    let entry = rc.list(&folder).map_err(|e| e.to_string())?.into_iter().find(|e| e.name == file.name());
    entry.map(|e| (e.size, e.mod_time)).ok_or_else(|| format!("“{}” is gone", file.name()))
}

fn hash(text: &str) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Makes `changes` to the archive `at` lies in, one change at a time per archive: an archive on a connection is
/// changed in its downloaded copy, which is uploaded in its place.
pub fn change_archive(rc: Option<&Rc>, at: &Location, changes: &[crate::archive::Change]) -> Result<(), String> {
    let file = at.archive_file();
    let lock = crate::archive::lock(&file.display());
    let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
    let (path, kind) = archive_file(rc, at)?;
    crate::archive::apply(&path, kind, changes)?;
    if !file.is_local() {
        let rc = rc.ok_or("rclone is not running")?;
        let job = rc.start_file(&Location::local(&path), &file, false).map_err(|e| e.to_string())?;
        let st = wait(rc, job, |_| {})?;
        if !st.success {
            return Err(format!("the changed archive could not be uploaded: {}", st.error));
        }
    }
    Ok(())
}

/// Writes the entries `picks` (all in one archive) into the local folder `dest`, each under its own name; the
/// archive's root (`inner` empty) is everything in it, straight into `dest`.
pub fn extract(rc: Option<&Rc>, picks: &[Location], dest: &std::path::Path) -> Result<(), String> {
    let Some(first) = picks.first() else { return Ok(()) };
    let (path, kind) = archive_file(rc, first)?;
    let inner: Vec<String> = picks.iter().map(|p| p.inner.clone().unwrap_or_default()).collect();
    crate::archive::extract(&path, kind, &inner, dest)
}

/// A temporary folder of its own, for one transfer or one file opened from an archive.
fn scratch(what: &str) -> std::path::PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::env::temp_dir().join(format!("cyberdog-{what}-{}-{n}", std::process::id()))
}

/// A copy on this computer of the file `at` inside an archive, to open or preview.
pub fn extract_file(rc: Option<&Rc>, at: &Location) -> Result<std::path::PathBuf, String> {
    let dir = scratch("open");
    extract(rc, std::slice::from_ref(at), &dir)?;
    Ok(dir.join(at.name()))
}

/// Copies or moves `from` to `to` where either lies in an archive: the source goes to this computer (extracted, or
/// downloaded from a connection), then into its destination (written into the archive, moved into place, or
/// uploaded), and a move deletes the source.
pub fn transfer_archive(rc: Option<&Rc>, from: &Location, to: &Location, is_dir: bool, mv: bool) -> Result<(), String> {
    // Out of an archive into a folder here: written straight into place, no copy in between.
    let root = from.inner.as_deref() == Some("");
    if from.is_archive() && to.is_local() && (root || to.name() == from.name()) {
        let dest = if root { local_path(to) } else { local_path(&to.parent().unwrap_or_else(|| to.clone())) };
        extract(rc, std::slice::from_ref(from), &dest)?;
        return if mv { delete(rc, from, is_dir) } else { Ok(()) };
    }
    let work = scratch("transfer");
    let result = (|| -> Result<(), String> {
        // `src`: the item on this computer, under its own name, or the folder whose contents an archive root is.
        let src = if from.is_archive() {
            let into = work.join("from");
            extract(rc, std::slice::from_ref(from), &into)?;
            if from.inner.as_deref() == Some("") { into } else { into.join(from.name()) }
        } else if from.is_local() {
            local_path(from)
        } else {
            let into = work.join("from").join(from.name());
            let rc = rc.ok_or("rclone is not running")?;
            let job = if is_dir { rc.start_dir(from, &Location::local(&into), false) } else { rc.start_file(from, &Location::local(&into), false) }
                .map_err(|e| e.to_string())?;
            let st = wait(rc, job, |_| {})?;
            if !st.success {
                return Err(st.error);
            }
            into
        };
        if let Some(inner) = &to.inner {
            if inner.is_empty() {
                return Err("an item needs a name inside the archive".into());
            }
            change_archive(rc, to, &[crate::archive::Change::Add { src: src.clone(), to: inner.clone() }])?;
        } else if to.is_local() {
            let dest = local_path(to);
            if from.is_archive() || !from.is_local() {
                // A copy made here: moved into place, else copied when it lies on another disk.
                if std::fs::rename(&src, &dest).is_err() {
                    crate::archive::copy_tree(&src, &dest)?;
                }
            } else {
                crate::archive::copy_tree(&src, &dest)?;
            }
        } else {
            let rc = rc.ok_or("rclone is not running")?;
            let job = if is_dir || src.is_dir() { rc.start_dir(&Location::local(&src), to, false) } else { rc.start_file(&Location::local(&src), to, false) }
                .map_err(|e| e.to_string())?;
            let st = wait(rc, job, |_| {})?;
            if !st.success {
                return Err(st.error);
            }
        }
        if mv {
            delete(rc, from, is_dir)?;
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// How far a copy has come: bytes done, of how many when known, and the speed when the copier measures it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub done: u64,
    pub total: Option<u64>,
    /// Bytes a second.
    pub speed: Option<f64>,
}

/// Copies or moves `from` to `to`, wherever each lies, to its end: on this computer directly, in or out of an archive
/// through it, otherwise with rclone (which only that needs). `progress` hears how far it is, as it goes; through an
/// archive only once, at the start, with nothing known. For the command line.
pub fn copy_any(rc: Option<&Rc>, from: &Location, to: &Location, is_dir: bool, mv: bool, progress: &mut dyn FnMut(Progress)) -> Result<(), String> {
    progress(Progress::default());
    if from.is_archive() || to.is_archive() {
        return transfer_archive(rc, from, to, is_dir, mv);
    }
    if from.is_local() && to.is_local() {
        let (src, dest) = (local_path(from), local_path(to));
        if mv && std::fs::rename(&src, &dest).is_ok() {
            return Ok(());
        }
        let total = if is_dir { size_of(None, std::slice::from_ref(from)).map(|(_, bytes)| bytes).ok() } else { std::fs::metadata(&src).map(|m| m.len()).ok() };
        let mut done = 0;
        copy_counted(&src, &dest, &mut |n| {
            done += n;
            progress(Progress { done, total, speed: None });
        })?;
        return if mv { delete(None, from, is_dir) } else { Ok(()) };
    }
    let rc = rc.ok_or("rclone is not running")?;
    let job = if is_dir { rc.start_dir(from, to, mv) } else { rc.start_file(from, to, mv) }.map_err(|e| e.to_string())?;
    let st = wait(rc, job, |s| {
        let total = (s.total_bytes > 0).then_some(s.total_bytes as u64);
        progress(Progress { done: s.bytes.max(0) as u64, total, speed: (s.speed > 0.0).then_some(s.speed) });
    })?;
    if !st.success {
        return Err(st.error);
    }
    if mv && is_dir {
        // rclone moves a folder's contents; the emptied folder goes too.
        let _ = rc.rmdir(from);
    }
    Ok(())
}

/// Copies the file or folder `src` to `to` as `archive::copy_tree` does, telling `on` each chunk of bytes written.
fn copy_counted(src: &std::path::Path, to: &std::path::Path, on: &mut dyn FnMut(u64)) -> Result<(), String> {
    use std::io::{Read as _, Write as _};
    let meta = std::fs::metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if meta.is_dir() {
        std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
        for child in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
            copy_counted(&child.path(), &to.join(child.file_name()), on)?;
        }
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let fail = |e: std::io::Error| format!("{}: {e}", src.display());
    let mut input = std::fs::File::open(src).map_err(fail)?;
    let mut output = std::fs::File::create(to).map_err(|e| format!("{}: {e}", to.display()))?;
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = input.read(&mut buf).map_err(fail)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", to.display()))?;
        on(n as u64);
    }
    let _ = output.set_permissions(meta.permissions());
    if let Ok(t) = meta.modified() {
        let _ = output.set_modified(t);
    }
    Ok(())
}

/// Deletes `at`: an entry from its archive, a file or folder on disk, or one on a connection.
pub fn delete(rc: Option<&Rc>, at: &Location, is_dir: bool) -> Result<(), String> {
    if let Some(inner) = &at.inner {
        return change_archive(rc, at, &[crate::archive::Change::Delete(inner.clone())]);
    }
    if at.is_local() {
        let path = local_path(at);
        return if is_dir { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) }.map_err(|e| e.to_string());
    }
    let rc = rc.ok_or("rclone is not running")?;
    if is_dir { rc.purge(at) } else { rc.delete_file(at) }.map_err(|e| e.to_string())
}

/// A local copy of the remote file `at`, in a temporary folder of its own (kept until the system cleans it).
pub fn fetch(rc: &Rc, at: &Location) -> Result<std::path::PathBuf, String> {
    if at.is_archive() {
        return extract_file(Some(rc), at);
    }
    fetch_into(rc, at, &std::env::temp_dir().join("cyberdog-open").join(format!("{}", std::process::id())))
}

/// A local copy of the remote file `at` in the folder `dir`, under its own name, waiting for the download.
pub fn fetch_into(rc: &Rc, at: &Location, dir: &std::path::Path) -> Result<std::path::PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(at.name());
    let job = rc.start_file(at, &Location::local(&path), false).map_err(|e| e.to_string())?;
    let st = wait(rc, job, |_| {})?;
    if st.success { Ok(path) } else { Err(st.error) }
}

/// The file `at` as a local path: itself when local, else a fetched copy.
pub fn local_copy(rc: Option<&Rc>, at: &Location) -> Result<std::path::PathBuf, String> {
    if at.is_local() {
        Ok(local_path(at))
    } else if at.is_archive() {
        extract_file(rc, at)
    } else {
        fetch(rc.ok_or("rclone is not running")?, at)
    }
}

/// Reads the start of the file `at` for the preview.
pub fn read_text(rc: Option<&Rc>, at: &Location) -> Result<Text, String> {
    use std::io::Read as _;
    let path = local_copy(rc, at)?;
    let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut bytes = Vec::new();
    file.take(PREVIEW_LIMIT).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    // UTF-16 holds zero bytes in its text: with its byte-order mark it is text, not binary.
    let utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
    let head = &bytes[..bytes.len().min(8192)];
    let binary = !utf16 && (head.contains(&0) || String::from_utf8_lossy(head).chars().filter(|&c| c == char::REPLACEMENT_CHARACTER).count() > 64);
    Ok(Text { binary, bytes, cut: size > PREVIEW_LIMIT })
}

/// The number of files in the folders `at`, everything below included, and their total size.
pub fn size_of(rc: Option<&Rc>, at: &[Location]) -> Result<(u64, u64), String> {
    fn walk(dir: &std::path::Path, total: &mut (u64, u64)) {
        let Ok(read) = std::fs::read_dir(dir) else { return };
        for item in read.flatten() {
            // Links are counted as themselves, not followed: no loops, no files counted twice.
            let Ok(meta) = item.path().symlink_metadata() else { continue };
            if meta.is_dir() {
                walk(&item.path(), total);
            } else {
                total.0 += 1;
                total.1 += meta.len();
            }
        }
    }
    let mut total = (0, 0);
    for l in at {
        if let Some(inner) = &l.inner {
            let (file, kind) = archive_file(rc, l)?;
            let (count, bytes) = crate::archive::size_of(&file, kind, std::slice::from_ref(inner))?;
            total.0 += count;
            total.1 += bytes;
        } else if l.is_local() {
            walk(&local_path(l), &mut total);
        } else {
            let (count, bytes) = rc.ok_or("rclone is not running")?.size(l).map_err(|e| e.to_string())?;
            total.0 += count.max(0) as u64;
            total.1 += bytes.max(0) as u64;
        }
    }
    Ok(total)
}

pub enum TransferUpdate {
    Started(i64),
    Progress(Stats),
    Finished(JobStatus),
    Failed(String),
}

/// Lists `at`: the local disk directly, a folder in an archive through the archive, remotes through rclone.
pub fn list(rc: Option<&Rc>, at: &Location) -> Result<Vec<FileEntry>, String> {
    if at.is_local() {
        return list_local(at);
    }
    if let Some(inner) = &at.inner {
        let (file, kind) = archive_file(rc, at)?;
        return crate::archive::list(&file, kind, inner);
    }
    let rc = rc.ok_or("rclone is not running")?;
    Ok(rc.list(at).map_err(|e| e.to_string())?.into_iter().map(FileEntry::from_rclone).collect())
}

/// Searches under the folder `at` for the names `query` matches (`crate::search`), until `stop` is set, handing
/// what it finds to `found` as it goes; returns whether it stopped at `search::MOST`.
pub fn search(
    rc: Option<&Rc>,
    at: &Location,
    query: &crate::search::Query,
    stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    found: &mut dyn FnMut(Vec<FileEntry>),
) -> Result<bool, String> {
    if at.inner.is_some() {
        return Err(crate::i18n::tr("Search does not look inside archives."));
    }
    if at.is_local() {
        return crate::search::local(&std::path::Path::new(&at.fs).join(&at.path), query, stop, found);
    }
    // rclone answers a recursive listing in one piece.
    let rc = rc.ok_or("rclone is not running")?;
    let entries = rc.find_under(at, &query.rclone_rule()).map_err(|e| e.to_string())?;
    let all = crate::search::keep_matches(entries, query);
    found(all.items);
    Ok(all.capped)
}

/// A file operation on one pane's folder.
#[derive(Clone, Debug)]
pub enum Op {
    Mkdir(Location),
    Delete(Vec<(Location, bool)>),
    Rename { from: Location, to: Location, is_dir: bool },
    /// Writes the text of the preview back to the local file.
    /// The file's new bytes, encoded as the editor says.
    Save { at: Location, bytes: Vec<u8> },
}

impl Op {
    pub fn describe(&self) -> String {
        match self {
            Op::Mkdir(l) => format!("Create folder “{}”", l.shown()),
            Op::Delete(items) if items.len() == 1 => format!("Delete “{}”", items[0].0.shown()),
            Op::Delete(items) => format!("Delete {}", crate::i18n::count(items.len() as u64, "{n} item", "{n} items")),
            Op::Rename { from, to, .. } => format!("Rename “{}” to “{}”", from.name(), to.name()),
            Op::Save { at, .. } => format!("Save “{}”", at.name()),
        }
    }

    pub fn run(&self, rc: Option<&Rc>) -> Result<(), String> {
        let need = || rc.ok_or_else(|| "rclone is not running".to_string());
        let path = |l: &Location| std::path::Path::new(&l.fs).join(&l.path);
        use crate::archive::Change;
        match self {
            Op::Mkdir(l) if l.is_archive() => change_archive(rc, l, &[Change::Mkdir(l.inner.clone().unwrap_or_default())]),
            Op::Mkdir(l) if l.is_local() => std::fs::create_dir(path(l)).map_err(|e| e.to_string()),
            Op::Mkdir(l) => need()?.mkdir(l).map_err(|e| e.to_string()),
            // Entries of one archive go in one change: the archive is written once.
            Op::Delete(items) if items.first().is_some_and(|(l, _)| l.is_archive()) => {
                let changes: Vec<Change> = items.iter().filter_map(|(l, _)| l.inner.clone()).map(Change::Delete).collect();
                change_archive(rc, &items[0].0, &changes)
            }
            Op::Delete(items) => {
                for (l, is_dir) in items {
                    delete(rc, l, *is_dir).map_err(|e| format!("{}: {e}", l.name()))?;
                }
                Ok(())
            }
            Op::Rename { from, to, .. } if from.is_archive() => {
                change_archive(rc, from, &[Change::Rename { from: from.inner.clone().unwrap_or_default(), to: to.inner.clone().unwrap_or_default() }])
            }
            Op::Save { at, bytes } => std::fs::write(path(at), bytes).map_err(|e| e.to_string()),
            Op::Rename { from, to, .. } if from.is_local() => std::fs::rename(path(from), path(to)).map_err(|e| e.to_string()),
            Op::Rename { from, to, is_dir } => {
                let rc = need()?;
                let job = if *is_dir { rc.start_dir(from, to, true) } else { rc.start_file(from, to, true) }.map_err(|e| e.to_string())?;
                let st = wait(rc, job, |_| {})?;
                if st.success && *is_dir {
                    let _ = rc.rmdir(from);
                }
                if st.success { Ok(()) } else { Err(st.error) }
            }
        }
    }

    /// The folders whose listing the operation changes.
    pub fn touched(&self) -> Vec<Location> {
        let parent = |l: &Location| l.parent().unwrap_or_else(|| l.clone());
        match self {
            Op::Mkdir(l) => vec![parent(l)],
            Op::Delete(items) => items.first().map(|(l, _)| vec![parent(l)]).unwrap_or_default(),
            Op::Rename { from, .. } | Op::Save { at: from, .. } => vec![parent(from)],
        }
    }
}

/// Polls `job` until it ends, giving each stats reading to `progress`.
fn wait(rc: &Rc, job: i64, mut progress: impl FnMut(Stats)) -> Result<JobStatus, String> {
    loop {
        let st = rc.job_status(job).map_err(|e| e.to_string())?;
        if let Ok(stats) = rc.stats(Some(job)) {
            progress(stats);
        }
        if st.finished {
            return Ok(st);
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// The size of what a transfer left at `at`: the file, or everything in the folder (`is_dir`). `None` when it cannot
/// be read.
fn landed_size(rc: &Rc, at: &Location, is_dir: bool) -> Option<u64> {
    if !is_dir && at.is_local() {
        return std::fs::metadata(local_path(at)).ok().map(|m| m.len());
    }
    // rclone's size of a folder refuses a file: a file on a connection is looked up by itself.
    if !is_dir && at.inner.is_none() {
        return rc.stat(at).ok().flatten().map(|e| u64::try_from(e.size).unwrap_or(0));
    }
    size_of(Some(rc), std::slice::from_ref(at)).ok().map(|(_, bytes)| bytes)
}

/// Before a successful transfer's end is reported, its size, read where it landed, when no progress reading gave one:
/// a small file is copied before the first reading, and one through an archive gives none. Without it the queue says
/// "Done · 0 B".
fn report_landed(send: &impl Fn(TransferUpdate), rc: &Rc, to: &Location, is_dir: bool) {
    if let Some(size) = landed_size(rc, to, is_dir) {
        let size = i64::try_from(size).unwrap_or(i64::MAX);
        send(TransferUpdate::Progress(Stats { bytes: size, total_bytes: size, ..Stats::default() }));
    }
}

/// Runs one copy or move in rclone and reports its progress as `Msg::Transfer`s.
pub fn transfer(h: JobHandle<Msg>, rc: Rc, id: u64, from: Location, to: Location, is_dir: bool, mv: bool) {
    let send = |update| h.send(Msg::Transfer { id, update });
    if from.is_archive() || to.is_archive() {
        // Through the archive, not rclone: no progress to report until it ends.
        send(TransferUpdate::Started(0));
        let result = transfer_archive(Some(&rc), &from, &to, is_dir, mv);
        if result.is_ok() {
            report_landed(&send, &rc, &to, is_dir);
        }
        let error = result.as_ref().err().cloned().unwrap_or_default();
        return send(TransferUpdate::Finished(JobStatus { id: 0, group: String::new(), finished: true, success: result.is_ok(), error, duration: 0.0 }));
    }
    let job = match if is_dir { rc.start_dir(&from, &to, mv) } else { rc.start_file(&from, &to, mv) } {
        Ok(j) => j,
        Err(e) => return send(TransferUpdate::Failed(e.to_string())),
    };
    send(TransferUpdate::Started(job));
    let mut sized = false;
    let progress = |s: Stats| {
        sized |= s.total_bytes > 0 || s.bytes > 0;
        send(TransferUpdate::Progress(s));
    };
    match wait(&rc, job, progress) {
        Ok(st) => {
            // sync/move leaves the (now empty) source folder itself behind.
            if mv && is_dir && st.success {
                let _ = rc.rmdir(&from);
            }
            if st.success && !sized {
                report_landed(&send, &rc, &to, is_dir);
            }
            send(TransferUpdate::Finished(st))
        }
        Err(e) => send(TransferUpdate::Failed(e)),
    }
}

/// Makes the empty file `at`: on this computer, in an archive (written into it), or on a connection (made here and
/// uploaded). A file already there is refused, never emptied.
pub fn new_file(rc: Option<&Rc>, at: &Location) -> Result<(), String> {
    if at.is_local() {
        return std::fs::File::create_new(local_path(at)).map(drop).map_err(|e| e.to_string());
    }
    let work = scratch("new-file");
    let result = (|| -> Result<(), String> {
        let empty = work.join(at.name());
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        std::fs::File::create_new(&empty).map_err(|e| e.to_string())?;
        if let Some(inner) = &at.inner {
            return change_archive(rc, at, &[crate::archive::Change::Add { src: empty, to: inner.clone() }]);
        }
        copy_any(rc, &Location::local(&empty), at, false, false, &mut |_| {})
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Makes the archive `at` (its kind from its name) holding `items`, under their own names: items on a connection or
/// in an archive are fetched to this computer first, and an archive meant for a connection is made here and uploaded.
pub fn make_archive(rc: Option<&Rc>, at: &Location, items: &[(Location, bool)]) -> Result<(), String> {
    if at.is_archive() {
        return Err("An archive cannot be made inside another archive.".into());
    }
    let work = scratch("archive");
    let result = (|| -> Result<(), String> {
        let mut sources = Vec::new();
        for (item, is_dir) in items {
            if item.is_local() {
                sources.push(local_path(item));
            } else {
                let copy = work.join("items").join(item.name());
                copy_any(rc, item, &Location::local(&copy), *is_dir, false, &mut |_| {})?;
                sources.push(copy);
            }
        }
        if at.is_local() {
            return crate::archive::create(&local_path(at), &sources);
        }
        let made = work.join(at.name());
        crate::archive::create(&made, &sources)?;
        copy_any(rc, &Location::local(&made), at, false, false, &mut |_| {})
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

// --- sync ------------------------------------------------------------------------------------------------------------

/// Why the folders `from` and `to` cannot be synced, `None` when they can: neither inside an archive, not the same
/// folder, neither inside the other.
pub fn sync_refusal(from: &Location, to: &Location) -> Option<String> {
    if from.is_archive() || to.is_archive() {
        return Some("Folders inside archives cannot be synchronized.".into());
    }
    let (a, b) = (from.display(), to.display());
    let inside = |x: &str, y: &str| x == y || x.starts_with(&format!("{}/", y.trim_end_matches('/')));
    if a == b {
        return Some("The two folders are the same folder.".into());
    }
    if inside(&a, &b) || inside(&b, &a) {
        return Some("One folder is inside the other; they cannot be synchronized.".into());
    }
    None
}

/// What syncing the folder `from` onto `to` would change, without changing anything: the dry run.
pub fn plan_sync(rc: &Rc, from: &Location, to: &Location) -> Result<cyberdog_rclone::SyncPlan, String> {
    if let Some(why) = sync_refusal(from, to) {
        return Err(why);
    }
    let job = rc.start_check(from, to).map_err(|e| e.to_string())?;
    let st = wait(rc, job, |_| {})?;
    if !st.success {
        return Err(st.error);
    }
    let mut plan = cyberdog_rclone::SyncPlan::from_check(&rc.job_output(job).map_err(|e| e.to_string())?);
    // The sizes of the files that change, for the dialog's Size column: one listing of each side that has any. A
    // listing that fails leaves the sizes out, not the plan.
    for (side, paths) in [(from, [plan.add.clone(), plan.replace.clone()].concat()), (to, plan.delete.clone())] {
        if paths.is_empty() {
            continue;
        }
        let wanted: std::collections::HashSet<&String> = paths.iter().collect();
        if let Ok(files) = rc.list_files_under(side) {
            let found: Vec<(String, u64)> = files.into_iter().filter(|e| e.size >= 0 && wanted.contains(&e.path)).map(|e| (e.path, e.size as u64)).collect();
            plan.sizes.extend(found);
        }
    }
    Ok(plan)
}

/// Makes the folder `to` the same as `from` (copying what is new or changed, deleting what `from` lacks), telling
/// `progress` how far it is. For the command line.
pub fn sync(rc: &Rc, from: &Location, to: &Location, progress: &mut dyn FnMut(Progress)) -> Result<(), String> {
    if let Some(why) = sync_refusal(from, to) {
        return Err(why);
    }
    progress(Progress::default());
    let job = rc.start_sync(from, to).map_err(|e| e.to_string())?;
    let st = wait(rc, job, |s| {
        let total = (s.total_bytes > 0).then_some(s.total_bytes as u64);
        progress(Progress { done: s.bytes.max(0) as u64, total, speed: (s.speed > 0.0).then_some(s.speed) });
    })?;
    if st.success { Ok(()) } else { Err(st.error) }
}

/// Runs a sync of `from` onto `to` in rclone for the transfer queue, reporting as `Msg::Transfer`s.
pub fn transfer_sync(h: JobHandle<Msg>, rc: Rc, id: u64, from: Location, to: Location) {
    let send = |update| h.send(Msg::Transfer { id, update });
    if let Some(why) = sync_refusal(&from, &to) {
        return send(TransferUpdate::Failed(why));
    }
    let job = match rc.start_sync(&from, &to) {
        Ok(j) => j,
        Err(e) => return send(TransferUpdate::Failed(e.to_string())),
    };
    send(TransferUpdate::Started(job));
    match wait(&rc, job, |s| send(TransferUpdate::Progress(s))) {
        Ok(st) => send(TransferUpdate::Finished(st)),
        Err(e) => send(TransferUpdate::Failed(e)),
    }
}

#[cfg(test)]
mod new_item_tests {
    use super::*;

    /// New File and Add to Archive without rclone: an empty file here and in a ZIP, never over an existing one; an
    /// archive made of picked items.
    #[test]
    fn makes_files_and_archives() {
        let dir = std::env::temp_dir().join(format!("cyberdog-new-items-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs/a.txt"), "a").unwrap();
        let here = Location::local(&dir);
        new_file(None, &here.join("empty.txt")).unwrap();
        assert_eq!(std::fs::metadata(dir.join("empty.txt")).unwrap().len(), 0);
        std::fs::write(dir.join("kept.txt"), "keep").unwrap();
        assert!(new_file(None, &here.join("kept.txt")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("kept.txt")).unwrap(), "keep", "never emptied");
        make_archive(None, &here.join("pack.zip"), &[(here.join("docs"), true), (here.join("kept.txt"), false)]).unwrap();
        let zip_root = Location::archive_root(&here.join("pack.zip"));
        let mut names: Vec<String> = list(None, &zip_root).unwrap().into_iter().map(|e| e.name).collect();
        names.sort();
        assert_eq!(names, ["docs", "kept.txt"]);
        new_file(None, &zip_root.join("docs").join("new.md")).unwrap();
        let mut inside: Vec<String> = list(None, &zip_root.join("docs")).unwrap().into_iter().map(|e| e.name).collect();
        inside.sort();
        assert_eq!(inside, ["a.txt", "new.md"]);
        assert!(make_archive(None, &zip_root.join("inner.zip"), &[]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, windows))]
mod path_tests {
    use super::*;

    #[test]
    fn local_paths_use_backslashes_on_windows() {
        let drive = Location::local(std::path::Path::new(r"C:\Users\me")).join("notes.txt");
        assert_eq!(local_path(&drive).display().to_string(), r"C:\Users\me\notes.txt");
        let wsl = Location::local(std::path::Path::new(r"\\wsl.localhost\Ubuntu\var\www")).join("sing");
        assert_eq!(local_path(&wsl).display().to_string(), r"\\wsl.localhost\Ubuntu\var\www\sing");
    }
}

#[cfg(test)]
mod archive_tests {
    use super::*;
    use crate::archive::Change;

    fn names(rc: Option<&Rc>, at: &Location) -> Vec<String> {
        let mut n: Vec<String> = list(rc, at).unwrap().into_iter().map(|e| if e.is_dir { format!("{}/", e.name) } else { e.name }).collect();
        n.sort();
        n
    }

    /// The archive paths of the app against a real rclone (skipped without one): a local ZIP and one on a
    /// connection, browsed, written into, extracted from and moved within.
    #[test]
    fn archives_through_the_app() {
        let Some(bin) = cyberdog_rclone::find_rclone() else {
            eprintln!("rclone not installed: skipped");
            return;
        };
        let root = std::env::temp_dir().join(format!("cyberdog-arc-it-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("disk/src/docs")).unwrap();
        std::fs::write(root.join("disk/src/a.txt"), "aaa").unwrap();
        std::fs::write(root.join("disk/src/docs/b.txt"), "bb").unwrap();
        let conf = root.join("rclone.conf");
        std::fs::write(&conf, "").unwrap();
        let d = cyberdog_rclone::Daemon::start(&bin, Some(&conf)).unwrap();
        let rc = d.rc().clone();
        rc.create_remote("box", "alias", serde_json::json!({ "remote": root.join("disk").to_str().unwrap() }).as_object().unwrap().clone()).unwrap();

        // A local ZIP: files go in from the disk, come out to the disk, and move inside it.
        let disk = Location::local(&root.join("disk"));
        let zip_file = disk.join("a.zip");
        zip::ZipWriter::new(std::fs::File::create(local_path(&zip_file)).unwrap()).finish().unwrap();
        let zip_root = Location::archive_root(&zip_file);
        transfer_archive(Some(&rc), &disk.join("src").join("a.txt"), &zip_root.join("a.txt"), false, false).unwrap();
        transfer_archive(Some(&rc), &disk.join("src").join("docs"), &zip_root.join("docs"), true, false).unwrap();
        assert_eq!(names(None, &zip_root), ["a.txt", "docs/"]);
        assert_eq!(names(None, &zip_root.join("docs")), ["b.txt"]);
        Op::Mkdir(zip_root.join("new")).run(Some(&rc)).unwrap();
        // Moved inside the archive: out and back in, the source deleted.
        transfer_archive(Some(&rc), &zip_root.join("a.txt"), &zip_root.join("new").join("a.txt"), false, true).unwrap();
        assert_eq!(names(None, &zip_root), ["docs/", "new/"]);
        assert_eq!(names(None, &zip_root.join("new")), ["a.txt"]);
        Op::Rename { from: zip_root.join("docs"), to: zip_root.join("papers"), is_dir: true }.run(Some(&rc)).unwrap();
        assert_eq!(names(None, &zip_root), ["new/", "papers/"]);
        // Out to the disk: one file, and everything into a folder (Extract to Folder).
        let out = disk.join("out");
        std::fs::create_dir_all(local_path(&out)).unwrap();
        transfer_archive(Some(&rc), &zip_root.join("papers").join("b.txt"), &out.join("b.txt"), false, false).unwrap();
        assert_eq!(std::fs::read_to_string(local_path(&out.join("b.txt"))).unwrap(), "bb");
        transfer_archive(Some(&rc), &zip_root, &disk.join("unpacked"), true, false).unwrap();
        assert_eq!(std::fs::read_to_string(local_path(&disk.join("unpacked/new/a.txt"))).unwrap(), "aaa");
        // From one archive into another of another kind.
        let tgz = disk.join("b.tar.gz");
        crate::archive::apply(&local_path(&zip_file), crate::archive::Kind::Zip, &[]).unwrap();
        {
            let plain = root.join("empty.tar");
            tar::Builder::new(std::fs::File::create(&plain).unwrap()).into_inner().unwrap();
            let mut enc = flate2::write::GzEncoder::new(std::fs::File::create(local_path(&tgz)).unwrap(), flate2::Compression::default());
            std::io::copy(&mut std::fs::File::open(&plain).unwrap(), &mut enc).unwrap();
            enc.finish().unwrap();
        }
        let tgz_root = Location::archive_root(&tgz);
        transfer_archive(Some(&rc), &zip_root.join("papers"), &tgz_root.join("papers"), true, false).unwrap();
        assert_eq!(names(None, &tgz_root.join("papers")), ["b.txt"]);
        Op::Delete(vec![(zip_root.join("new"), true), (zip_root.join("papers"), true)]).run(Some(&rc)).unwrap();
        assert!(names(None, &zip_root).is_empty());

        // A ZIP on a connection: downloaded to browse, changed and uploaded back.
        std::fs::copy(local_path(&disk.join("a.zip")), root.join("disk/remote.zip")).unwrap();
        let remote_root = Location::archive_root(&Location::new("box:", "remote.zip"));
        assert!(names(Some(&rc), &remote_root).is_empty());
        transfer_archive(Some(&rc), &disk.join("src").join("a.txt"), &remote_root.join("a.txt"), false, false).unwrap();
        assert_eq!(names(Some(&rc), &remote_root), ["a.txt"]);
        // The file on the connection itself holds it now, not only the downloaded copy.
        let uploaded = crate::archive::list(&root.join("disk/remote.zip"), crate::archive::Kind::Zip, "").unwrap();
        assert_eq!(uploaded.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["a.txt"]);
        // And out of it to the connection's own disk.
        transfer_archive(Some(&rc), &remote_root.join("a.txt"), &Location::new("box:", "from-remote.txt"), false, false).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("disk/from-remote.txt")).unwrap(), "aaa");
        // RAR is refused for writing with a reason.
        assert!(change_archive(None, &Location::archive_root(&disk.join("x.rar")), &[Change::Mkdir("a".into())]).is_err());

        drop(d);
        let _ = std::fs::remove_dir_all(&root);
    }
}
