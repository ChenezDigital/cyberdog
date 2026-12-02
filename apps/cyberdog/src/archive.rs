//! Archives as folders: ZIP, TAR (plain, gzip, bzip2, xz, zstd) and 7z read and written, RAR read.
//!
//! Everything here works on an archive file on this computer; the worker downloads one from a connection first and
//! uploads it again after a change (`worker::archive_file`, `worker::change_archive`).
//!
//! Reading lists every entry once and keeps the list until the file changes (its size or time), adding the folders
//! the entries' paths imply. An entry whose path climbs out of the archive (`..`) is left out, so nothing is ever
//! extracted outside the folder asked for.
//!
//! Writing never changes the file in place: the new archive is written beside it and renamed over it, so a failure
//! leaves the old one whole. ZIP entries that stay are copied without unpacking; a TAR is written out again entry by
//! entry; a 7z is unpacked to a temporary folder, changed there and packed again.

use crate::model::FileEntry;
use chrono::{DateTime, Local, TimeZone};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;

/// The kinds of archive Cyberdog opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Zip,
    Tar(Codec),
    SevenZ,
    Rar,
}

/// The compression around a TAR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    None,
    Gz,
    Bz2,
    Xz,
    Zst,
}

/// The archive kind of a file by its name, `None` for a file that is not one.
pub fn kind_of(name: &str) -> Option<Kind> {
    let n = name.to_lowercase();
    let ends = |exts: &[&str]| exts.iter().any(|e| n.ends_with(e) && n.len() > e.len());
    Some(if ends(&[".zip"]) {
        Kind::Zip
    } else if ends(&[".tar"]) {
        Kind::Tar(Codec::None)
    } else if ends(&[".tar.gz", ".tgz"]) {
        Kind::Tar(Codec::Gz)
    } else if ends(&[".tar.bz2", ".tbz2", ".tbz"]) {
        Kind::Tar(Codec::Bz2)
    } else if ends(&[".tar.xz", ".txz"]) {
        Kind::Tar(Codec::Xz)
    } else if ends(&[".tar.zst", ".tzst"]) {
        Kind::Tar(Codec::Zst)
    } else if ends(&[".7z"]) {
        Kind::SevenZ
    } else if ends(&[".rar"]) {
        Kind::Rar
    } else {
        return None;
    })
}

/// The archive formats Cyberdog writes, as the menus offer them: a label and the extension a new archive takes.
pub const WRITABLE: &[(&str, &str)] =
    &[("ZIP", ".zip"), ("7z", ".7z"), ("TAR", ".tar"), ("TAR.GZ", ".tar.gz"), ("TAR.BZ2", ".tar.bz2"), ("TAR.XZ", ".tar.xz"), ("TAR.ZST", ".tar.zst")];

/// Makes the archive `file` (its kind from its name) holding the files and folders `sources` under their own names,
/// or nothing. It is written beside `file` and renamed into place; a file already there is refused.
pub fn create(file: &Path, sources: &[PathBuf]) -> Result<(), String> {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = kind_of(&name).ok_or_else(|| format!("“{name}” has no archive extension Cyberdog writes"))?;
    if kind == Kind::Rar {
        return Err("RAR archives can be read but not changed.".into());
    }
    if file.exists() {
        return Err(format!("“{name}” already exists"));
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    let temp = dir.join(format!(".{name}.cyberdog-new-{}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let named = |src: &PathBuf| src.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| format!("{}: no name", src.display()));
        match kind {
            Kind::SevenZ => {
                // 7z packs a folder: the sources are gathered into one first.
                let stage = temp.with_extension("stage");
                let packed = (|| {
                    std::fs::create_dir_all(&stage).map_err(err)?;
                    for src in sources {
                        copy_tree(src, &stage.join(named(src)?))?;
                    }
                    sevenz_rust2::compress_to_path(&stage, &temp).map_err(err)
                })();
                let _ = std::fs::remove_dir_all(&stage);
                packed?;
            }
            Kind::Zip => {
                zip::ZipWriter::new(BufWriter::new(File::create(&temp).map_err(err)?)).finish().map_err(err)?.flush().map_err(err)?;
            }
            Kind::Tar(codec) => {
                let plain = temp.with_extension("empty-tar");
                tar::Builder::new(File::create(&plain).map_err(err)?).into_inner().map_err(err)?;
                let made = compress_tar(&plain, codec, &temp);
                let _ = std::fs::remove_file(&plain);
                made?;
            }
            Kind::Rar => unreachable!(),
        }
        if kind != Kind::SevenZ && !sources.is_empty() {
            let adds = sources.iter().map(|src| Ok(Change::Add { src: src.clone(), to: named(src)? })).collect::<Result<Vec<_>, String>>()?;
            apply(&temp, kind, &adds)?;
        }
        std::fs::rename(&temp, file).map_err(|e| format!("{}: {e}", file.display()))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// The name of an archive without its archive extension: the folder Extract to Folder makes (`photos.tar.gz` →
/// `photos`).
pub fn stem(name: &str) -> &str {
    let n = name.to_lowercase();
    for ext in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".tbz", ".txz", ".tzst", ".tar", ".zip", ".7z", ".rar"] {
        if n.ends_with(ext) && n.len() > ext.len() {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

/// What an archive holds: one entry, with the folders the paths imply added.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// The path inside the archive, without slashes at its ends.
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<DateTime<Local>>,
}

/// A change to an archive, by paths inside it.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// The file or folder `src` on this computer, as `to` (and everything in it under `to`). It replaces what is there.
    Add { src: PathBuf, to: String },
    Delete(String),
    Rename { from: String, to: String },
    Mkdir(String),
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// `name` cleaned: backslashes as slashes, no `.` or empty parts, no slashes at its ends. `None` for a path that
/// climbs out with `..`.
fn clean(name: &str) -> Option<String> {
    let name = name.replace('\\', "/");
    let mut parts = Vec::new();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}

/// Whether `path` is `at` or lies inside it.
fn under(path: &str, at: &str) -> bool {
    at.is_empty() || path == at || path.strip_prefix(at).is_some_and(|rest| rest.starts_with('/'))
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(p, _)| p)
}

/// A lock per archive file: two changes to the same archive never run at once.
pub fn lock(key: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let locks = LOCKS.get_or_init(Default::default);
    locks.lock().unwrap_or_else(|e| e.into_inner()).entry(key.to_string()).or_default().clone()
}

// --- reading -------------------------------------------------------------------------------------------------------

/// Every entry of the archive `file`, kept until the file changes.
pub fn items(file: &Path, kind: Kind) -> Result<Arc<Vec<Item>>, String> {
    type Cache = Mutex<HashMap<PathBuf, ((u64, Option<SystemTime>), Arc<Vec<Item>>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let meta = std::fs::metadata(file).map_err(err)?;
    let stamp = (meta.len(), meta.modified().ok());
    let cache = CACHE.get_or_init(Default::default);
    if let Some((held, items)) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(file)
        && *held == stamp
    {
        return Ok(items.clone());
    }
    let items = Arc::new(with_implied_folders(read_items(file, kind)?));
    cache.lock().unwrap_or_else(|e| e.into_inner()).insert(file.to_path_buf(), (stamp, items.clone()));
    Ok(items)
}

/// `items` with a folder for every path that holds entries but has none of its own, each path once (a later entry
/// of the same path wins, as when the archive is extracted).
fn with_implied_folders(items: Vec<Item>) -> Vec<Item> {
    let mut by_path: BTreeMap<String, Item> = BTreeMap::new();
    for item in items {
        let mut at = parent_of(&item.path).to_string();
        while !at.is_empty() {
            by_path.entry(at.clone()).or_insert(Item { path: at.clone(), is_dir: true, size: 0, modified: None });
            at = parent_of(&at).to_string();
        }
        if !item.path.is_empty() {
            by_path.insert(item.path.clone(), item);
        }
    }
    by_path.into_values().collect()
}

fn local_time(t: SystemTime) -> Option<DateTime<Local>> {
    (t > SystemTime::UNIX_EPOCH).then(|| DateTime::<Local>::from(t))
}

fn zip_time(t: Option<zip::DateTime>) -> Option<DateTime<Local>> {
    let naive = chrono::NaiveDateTime::try_from(t?).ok()?;
    Local.from_local_datetime(&naive).single()
}

fn read_items(file: &Path, kind: Kind) -> Result<Vec<Item>, String> {
    let mut out = Vec::new();
    match kind {
        Kind::Zip => {
            let mut zip = zip::ZipArchive::new(BufReader::new(File::open(file).map_err(err)?)).map_err(err)?;
            for i in 0..zip.len() {
                let entry = zip.by_index_raw(i).map_err(err)?;
                let Some(path) = entry.name().ok().and_then(|n| clean(&n)) else { continue };
                out.push(Item { path, is_dir: entry.is_dir(), size: entry.size(), modified: zip_time(entry.last_modified()) });
            }
        }
        Kind::Tar(codec) => {
            let mut tar = tar::Archive::new(tar_reader(file, codec)?);
            for entry in tar.entries().map_err(err)? {
                let entry = entry.map_err(err)?;
                let header = entry.header();
                let kind = header.entry_type();
                if !(kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_hard_link() || kind.is_contiguous()) {
                    continue;
                }
                let Some(path) = entry.path().ok().and_then(|p| clean(&p.to_string_lossy())) else { continue };
                let modified = header.mtime().ok().and_then(|s| Local.timestamp_opt(s as i64, 0).single()).filter(|t| t.timestamp() > 0);
                out.push(Item { path, is_dir: kind.is_dir(), size: header.size().unwrap_or(0), modified });
            }
        }
        Kind::SevenZ => {
            let archive = sevenz_rust2::Archive::open(file).map_err(err)?;
            for entry in &archive.files {
                let Some(path) = clean(entry.name()) else { continue };
                let modified = entry.has_last_modified_date.then(|| local_time(SystemTime::from(entry.last_modified_date()))).flatten();
                out.push(Item { path, is_dir: entry.is_directory(), size: entry.size(), modified });
            }
        }
        Kind::Rar => {
            let mut rar = unrar::Archive::new(file).open_for_listing().map_err(err)?;
            while let Some(header) = rar.read_header().map_err(err)? {
                let entry = header.entry();
                if let Some(path) = clean(&entry.filename.to_string_lossy()) {
                    let time = entry.file_time;
                    let modified = zip::DateTime::try_from_msdos((time >> 16) as u16, time as u16).ok().and_then(|t| zip_time(Some(t)));
                    out.push(Item { path, is_dir: entry.is_directory(), size: entry.unpacked_size, modified });
                }
                rar = header.skip().map_err(err)?;
            }
        }
    }
    Ok(out)
}

fn tar_reader(file: &Path, codec: Codec) -> Result<Box<dyn Read>, String> {
    let f = BufReader::new(File::open(file).map_err(err)?);
    Ok(match codec {
        Codec::None => Box::new(f),
        Codec::Gz => Box::new(flate2::read::MultiGzDecoder::new(f)),
        Codec::Bz2 => Box::new(bzip2::read::MultiBzDecoder::new(f)),
        Codec::Xz => Box::new(lzma_rust2::XzReader::new(f, true)),
        Codec::Zst => Box::new(ruzstd::decoding::StreamingDecoder::new(f).map_err(err)?),
    })
}

/// The entries directly in the folder `inner` of the archive, as a pane lists them.
pub fn list(file: &Path, kind: Kind, inner: &str) -> Result<Vec<FileEntry>, String> {
    let items = items(file, kind)?;
    if !inner.is_empty() && !items.iter().any(|i| i.path == inner && i.is_dir) {
        return Err(format!("“{inner}” is not a folder in this archive"));
    }
    Ok(items
        .iter()
        .filter(|i| parent_of(&i.path) == inner)
        .map(|i| FileEntry { name: i.path.rsplit('/').next().unwrap_or_default().to_string(), is_dir: i.is_dir, size: (!i.is_dir).then_some(i.size), modified: i.modified, ..Default::default() })
        .collect())
}

/// The number of files in the folders `inner` of the archive, everything below included, and their total size.
pub fn size_of(file: &Path, kind: Kind, inner: &[String]) -> Result<(u64, u64), String> {
    let items = items(file, kind)?;
    let files = items.iter().filter(|i| !i.is_dir && inner.iter().any(|d| under(&i.path, d) && i.path != *d));
    Ok(files.fold((0, 0), |(n, b), i| (n + 1, b + i.size)))
}

/// Writes the entries `picks` of the archive (files or folders, by path inside it; `""` for all of it) into the folder
/// `dest`: each under its own name, a folder with everything in it; all of it straight into `dest` for `""`.
pub fn extract(file: &Path, kind: Kind, picks: &[String], dest: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dest).map_err(err)?;
    // Where an entry goes: its path from the pick's parent down, under `dest`.
    let place = |path: &str| -> Option<PathBuf> {
        let pick = picks.iter().find(|p| under(path, p))?;
        let rel = if pick.is_empty() { path } else { path.strip_prefix(parent_of(pick)).unwrap_or(path).trim_start_matches('/') };
        (!rel.is_empty()).then(|| dest.join(rel))
    };
    // A folder picked is made even when nothing in the archive is its own entry.
    for item in items(file, kind)?.iter().filter(|i| i.is_dir) {
        if let Some(at) = place(&item.path) {
            std::fs::create_dir_all(at).map_err(err)?;
        }
    }
    let write = |to: &Path, reader: &mut dyn Read| -> Result<(), String> {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(err)?;
        }
        let mut out = BufWriter::new(File::create(to).map_err(|e| format!("{}: {e}", to.display()))?);
        io::copy(reader, &mut out).map_err(err)?;
        out.flush().map_err(err)
    };
    match kind {
        Kind::Zip => {
            let mut zip = zip::ZipArchive::new(BufReader::new(File::open(file).map_err(err)?)).map_err(err)?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).map_err(|e| match e {
                    zip::result::ZipError::UnsupportedArchive(m) if m.contains("assword") || m.contains("ncrypt") => {
                        "Encrypted archives are not supported.".to_string()
                    }
                    e => e.to_string(),
                })?;
                let Some(path) = entry.name().ok().and_then(|n| clean(&n)) else { continue };
                let Some(to) = place(&path) else { continue };
                if entry.is_dir() {
                    std::fs::create_dir_all(&to).map_err(err)?;
                    continue;
                }
                write(&to, &mut entry)?;
                #[cfg(unix)]
                if let Some(mode) = entry.unix_mode() {
                    use std::os::unix::fs::PermissionsExt as _;
                    let _ = std::fs::set_permissions(&to, std::fs::Permissions::from_mode(mode & 0o777));
                }
            }
        }
        Kind::Tar(codec) => {
            let mut tar = tar::Archive::new(tar_reader(file, codec)?);
            tar.set_preserve_mtime(true);
            for entry in tar.entries().map_err(err)? {
                let mut entry = entry.map_err(err)?;
                let kind = entry.header().entry_type();
                if !(kind.is_file() || kind.is_dir() || kind.is_symlink() || kind.is_contiguous()) {
                    continue;
                }
                let Some(path) = entry.path().ok().and_then(|p| clean(&p.to_string_lossy())) else { continue };
                let Some(to) = place(&path) else { continue };
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(err)?;
                }
                // `unpack` keeps the mode and time, and makes a symbolic link a link.
                entry.unpack(&to).map_err(|e| format!("{}: {e}", to.display()))?;
            }
        }
        Kind::SevenZ => {
            let mut failure = None;
            sevenz_rust2::decompress_file_with_extract_fn(file, dest, |entry, reader, _| {
                let target = clean(entry.name()).and_then(|p| place(&p));
                match target {
                    Some(to) if entry.is_directory() => std::fs::create_dir_all(&to)?,
                    Some(to) => {
                        if let Err(e) = write(&to, reader) {
                            failure = Some(e);
                            return Ok(false);
                        }
                    }
                    None => {
                        io::copy(reader, &mut io::sink())?;
                    }
                }
                Ok(true)
            })
            .map_err(err)?;
            if let Some(e) = failure {
                return Err(e);
            }
        }
        Kind::Rar => {
            let mut rar = unrar::Archive::new(file).open_for_processing().map_err(err)?;
            while let Some(header) = rar.read_header().map_err(err)? {
                let entry = header.entry();
                let target = clean(&entry.filename.to_string_lossy()).and_then(|p| place(&p));
                rar = match target {
                    Some(to) if entry.is_directory() => {
                        std::fs::create_dir_all(&to).map_err(err)?;
                        header.skip().map_err(err)?
                    }
                    Some(to) => {
                        if let Some(parent) = to.parent() {
                            std::fs::create_dir_all(parent).map_err(err)?;
                        }
                        header.extract_to(&to).map_err(err)?
                    }
                    None => header.skip().map_err(err)?,
                };
            }
        }
    }
    Ok(())
}

// --- writing -------------------------------------------------------------------------------------------------------

/// Where an entry at `path` goes after `changes`: its new path, or `None` for one deleted or replaced.
fn mapped(path: &str, changes: &[Change]) -> Option<String> {
    let mut path = path.to_string();
    for change in changes {
        match change {
            Change::Delete(at) if under(&path, at) => return None,
            Change::Add { to, .. } if under(&path, to) => return None,
            Change::Rename { from, to } if under(&path, from) => path = format!("{to}{}", &path[from.len()..]),
            _ => {}
        }
    }
    Some(path)
}

/// Makes `changes` to the archive `file`: the new archive is written beside it and renamed over it.
pub fn apply(file: &Path, kind: Kind, changes: &[Change]) -> Result<(), String> {
    if kind == Kind::Rar {
        return Err("RAR archives can be read but not changed.".into());
    }
    for change in changes {
        let paths: Vec<&String> = match change {
            Change::Add { to, .. } | Change::Delete(to) | Change::Mkdir(to) => vec![to],
            Change::Rename { from, to } => vec![from, to],
        };
        if paths.iter().any(|p| clean(p).as_deref() != Some(p.as_str()) || p.is_empty()) {
            return Err(format!("not a path inside an archive: {change:?}"));
        }
    }
    let dir = file.parent().unwrap_or(Path::new("."));
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temp = dir.join(format!(".{name}.cyberdog-{}", std::process::id()));
    let result = match kind {
        Kind::Zip => write_zip(file, &temp, changes),
        Kind::Tar(codec) => write_tar(file, codec, &temp, changes),
        Kind::SevenZ => write_7z(file, &temp, changes),
        Kind::Rar => unreachable!(),
    };
    if let Err(e) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(e);
    }
    // The new archive keeps the old one's permissions, then takes its place in one step.
    if let Ok(meta) = std::fs::metadata(file) {
        let _ = std::fs::set_permissions(&temp, meta.permissions());
    }
    std::fs::rename(&temp, file).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("{}: {e}", file.display())
    })
}

/// The files and folders below `src` (itself first), each with its path relative to `src`'s parent mapped under `to`.
fn walk(src: &Path, to: &str, out: &mut Vec<(PathBuf, String)>) -> Result<(), String> {
    out.push((src.to_path_buf(), to.to_string()));
    let meta = std::fs::symlink_metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if meta.is_dir() {
        let mut children: Vec<_> = std::fs::read_dir(src).map_err(err)?.flatten().collect();
        children.sort_by_key(|c| c.file_name());
        for child in children {
            walk(&child.path(), &format!("{to}/{}", child.file_name().to_string_lossy()), out)?;
        }
    }
    Ok(())
}

/// The new folders the changes ask for, and the files and folders they add.
fn additions(changes: &[Change]) -> Result<Vec<(Option<PathBuf>, String)>, String> {
    let mut out = Vec::new();
    for change in changes {
        match change {
            Change::Mkdir(at) => out.push((None, at.clone())),
            Change::Add { src, to } => {
                let mut found = Vec::new();
                walk(src, to, &mut found)?;
                out.extend(found.into_iter().map(|(p, n)| (Some(p), n)));
            }
            _ => {}
        }
    }
    Ok(out)
}

fn write_zip(file: &Path, temp: &Path, changes: &[Change]) -> Result<(), String> {
    use zip::write::SimpleFileOptions;
    let mut old = zip::ZipArchive::new(BufReader::new(File::open(file).map_err(err)?)).map_err(err)?;
    let mut new = zip::ZipWriter::new(BufWriter::new(File::create(temp).map_err(err)?));
    for i in 0..old.len() {
        let entry = old.by_index_raw(i).map_err(err)?;
        let Some(path) = entry.name().ok().and_then(|n| clean(&n)) else { continue };
        let Some(to) = mapped(&path, changes) else { continue };
        let to = if entry.is_dir() { format!("{to}/") } else { to };
        // Copied as it is, compressed: nothing is unpacked and packed again.
        new.raw_copy_file_rename(entry, to).map_err(err)?;
    }
    for (src, to) in additions(changes)? {
        let meta = src.as_ref().map(|p| std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))).transpose()?;
        let mut options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        if let Some(t) = meta.as_ref().and_then(|m| m.modified().ok()) {
            let local = DateTime::<Local>::from(t).naive_local();
            if let Ok(t) = zip::DateTime::try_from(local) {
                options = options.last_modified_time(t);
            }
        }
        #[cfg(unix)]
        if let Some(m) = &meta {
            use std::os::unix::fs::PermissionsExt as _;
            options = options.unix_permissions(m.permissions().mode() & 0o777);
        }
        match (&src, &meta) {
            (Some(path), Some(m)) if m.is_file() => {
                new.start_file(to, options.large_file(m.len() >= u64::from(u32::MAX))).map_err(err)?;
                io::copy(&mut BufReader::new(File::open(path).map_err(err)?), &mut new).map_err(err)?;
            }
            (_, Some(m)) if !m.is_dir() => {}
            _ => new.add_directory(format!("{to}/"), options).map_err(err)?,
        }
    }
    new.finish().map_err(err)?.flush().map_err(err)
}

fn write_tar(file: &Path, codec: Codec, temp: &Path, changes: &[Change]) -> Result<(), String> {
    // The TAR is written plain first, then compressed into `temp`: one codec (zstd) compresses only from a reader.
    let plain = temp.with_extension("tar-plain");
    let built = (|| -> Result<(), String> {
        let mut new = tar::Builder::new(BufWriter::new(File::create(&plain).map_err(err)?));
        new.follow_symlinks(false);
        let mut old = tar::Archive::new(tar_reader(file, codec)?);
        for entry in old.entries().map_err(err)? {
            let mut entry = entry.map_err(err)?;
            let Some(path) = entry.path().ok().and_then(|p| clean(&p.to_string_lossy())) else { continue };
            let Some(to) = mapped(&path, changes) else { continue };
            let mut header = entry.header().clone();
            if header.entry_type().is_symlink() || header.entry_type().is_hard_link() {
                let target = entry.link_name().map_err(err)?.map(|t| t.into_owned()).unwrap_or_default();
                new.append_link(&mut header, &to, target).map_err(err)?;
            } else {
                new.append_data(&mut header, &to, &mut entry).map_err(err)?;
            }
        }
        for (src, to) in additions(changes)? {
            match &src {
                Some(path) if std::fs::symlink_metadata(path).map_err(err)?.is_dir() => new.append_dir(&to, path).map_err(err)?,
                Some(path) => new.append_path_with_name(path, &to).map_err(|e| format!("{}: {e}", path.display()))?,
                None => {
                    let mut header = tar::Header::new_gnu();
                    header.set_entry_type(tar::EntryType::Directory);
                    header.set_mode(0o755);
                    header.set_size(0);
                    header.set_mtime(SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
                    new.append_data(&mut header, format!("{to}/"), io::empty()).map_err(err)?;
                }
            }
        }
        new.into_inner().map_err(err)?.flush().map_err(err)
    })();
    let result = built.and_then(|()| compress_tar(&plain, codec, temp));
    let _ = std::fs::remove_file(&plain);
    result
}

/// Compresses the plain TAR `plain` into `temp` with `codec` (a move for none).
fn compress_tar(plain: &Path, codec: Codec, temp: &Path) -> Result<(), String> {
    if codec == Codec::None {
        return std::fs::rename(plain, temp).map_err(err);
    }
    let mut source = BufReader::new(File::open(plain).map_err(err)?);
    let target = BufWriter::new(File::create(temp).map_err(err)?);
    match codec {
        Codec::Gz => {
            let mut enc = flate2::write::GzEncoder::new(target, flate2::Compression::default());
            io::copy(&mut source, &mut enc).map_err(err)?;
            enc.finish().map_err(err)?.flush().map_err(err)
        }
        Codec::Bz2 => {
            let mut enc = bzip2::write::BzEncoder::new(target, bzip2::Compression::default());
            io::copy(&mut source, &mut enc).map_err(err)?;
            enc.finish().map_err(err)?.flush().map_err(err)
        }
        Codec::Xz => {
            let mut enc = lzma_rust2::XzWriter::new(target, lzma_rust2::XzOptions::with_preset(6)).map_err(err)?;
            io::copy(&mut source, &mut enc).map_err(err)?;
            enc.finish().map_err(err)?.flush().map_err(err)
        }
        Codec::Zst => {
            let mut target = target;
            ruzstd::encoding::compress(source, &mut target, ruzstd::encoding::CompressionLevel::Fastest);
            target.flush().map_err(err)
        }
        Codec::None => unreachable!(),
    }
}

fn write_7z(file: &Path, temp: &Path, changes: &[Change]) -> Result<(), String> {
    let work = temp.with_extension("d");
    let result = (|| -> Result<(), String> {
        let content = work.join("content");
        std::fs::create_dir_all(&content).map_err(err)?;
        sevenz_rust2::decompress_file(file, &content).map_err(err)?;
        let at = |p: &str| content.join(p);
        for change in changes {
            match change {
                Change::Delete(p) => {
                    let path = at(p);
                    if path.is_dir() { std::fs::remove_dir_all(&path) } else { std::fs::remove_file(&path) }.map_err(|e| format!("{p}: {e}"))?;
                }
                Change::Rename { from, to } => {
                    if let Some(parent) = at(to).parent() {
                        std::fs::create_dir_all(parent).map_err(err)?;
                    }
                    std::fs::rename(at(from), at(to)).map_err(|e| format!("{from}: {e}"))?;
                }
                Change::Mkdir(p) => std::fs::create_dir_all(at(p)).map_err(err)?,
                Change::Add { src, to } => {
                    let target = at(to);
                    if target.is_dir() {
                        std::fs::remove_dir_all(&target).map_err(err)?;
                    }
                    copy_tree(src, &target)?;
                }
            }
        }
        sevenz_rust2::compress_to_path(&content, temp).map_err(err)
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// Copies the file or folder `src` to `to`, folders with everything in them.
pub fn copy_tree(src: &Path, to: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(src).map_err(|e| format!("{}: {e}", src.display()))?;
    if meta.is_dir() {
        std::fs::create_dir_all(to).map_err(err)?;
        for child in std::fs::read_dir(src).map_err(err)?.flatten() {
            copy_tree(&child.path(), &to.join(child.file_name()))?;
        }
        Ok(())
    } else {
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent).map_err(err)?;
        }
        std::fs::copy(src, to).map(drop).map_err(|e| format!("{}: {e}", src.display()))
    }
}

/// The path inside a local archive that `path` names through the archive file, for a path typed into the path bar:
/// `/home/me/a.zip/docs` is `("/home/me/a.zip", "docs")`. `None` when no part of the path is an archive file.
pub fn split_local(path: &Path) -> Option<(PathBuf, String)> {
    let mut at = PathBuf::new();
    let mut parts = path.components();
    for part in parts.by_ref() {
        at.push(part);
        if at.is_file() && kind_of(&at.to_string_lossy()).is_some() {
            let rest: Vec<String> = parts.map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            return Some((at, rest.join("/")));
        }
        if !at.is_dir() {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder under the system's temporary one, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("cyberdog-archive-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A small tree: `top.txt`, `docs/a.txt`, `docs/deep/b.txt`, `empty/`.
    fn tree(at: &Path) -> PathBuf {
        let src = at.join("src");
        std::fs::create_dir_all(src.join("docs/deep")).unwrap();
        std::fs::create_dir_all(src.join("empty")).unwrap();
        std::fs::write(src.join("top.txt"), "top").unwrap();
        std::fs::write(src.join("docs/a.txt"), "a").unwrap();
        std::fs::write(src.join("docs/deep/b.txt"), "bbb").unwrap();
        src
    }

    fn names(file: &Path, kind: Kind, inner: &str) -> Vec<String> {
        let mut n: Vec<String> = list(file, kind, inner).unwrap().into_iter().map(|e| if e.is_dir { format!("{}/", e.name) } else { e.name }).collect();
        n.sort();
        n
    }

    /// Builds an archive of every writable kind from nothing, then lists, extracts, adds, renames, deletes and makes a
    /// folder in it.
    #[test]
    fn every_writable_kind_round_trips() {
        for (name, kind) in [
            ("a.zip", Kind::Zip),
            ("a.tar", Kind::Tar(Codec::None)),
            ("a.tar.gz", Kind::Tar(Codec::Gz)),
            ("a.tar.bz2", Kind::Tar(Codec::Bz2)),
            ("a.tar.xz", Kind::Tar(Codec::Xz)),
            ("a.tar.zst", Kind::Tar(Codec::Zst)),
            ("a.7z", Kind::SevenZ),
        ] {
            let s = Scratch::new(&name.replace('.', "-"));
            let src = tree(&s.0);
            let file = s.0.join(name);
            assert_eq!(kind_of(name), Some(kind));
            new_archive(&file, kind);
            apply(&file, kind, &[Change::Add { src: src.join("top.txt"), to: "top.txt".into() }, Change::Add { src: src.join("docs"), to: "docs".into() }, Change::Add { src: src.join("empty"), to: "empty".into() }]).unwrap();
            assert_eq!(names(&file, kind, ""), ["docs/", "empty/", "top.txt"], "{name}");
            assert_eq!(names(&file, kind, "docs"), ["a.txt", "deep/"], "{name}");
            assert_eq!(list(&file, kind, "docs/deep").unwrap()[0].size, Some(3), "{name}");
            // Extract one folder and one file.
            let out = s.0.join("out");
            extract(&file, kind, &["docs".into(), "top.txt".into()], &out).unwrap();
            assert_eq!(std::fs::read_to_string(out.join("docs/deep/b.txt")).unwrap(), "bbb", "{name}");
            assert_eq!(std::fs::read_to_string(out.join("top.txt")).unwrap(), "top", "{name}");
            // Everything, into a folder.
            let all = s.0.join("all");
            extract(&file, kind, &[String::new()], &all).unwrap();
            assert!(all.join("empty").is_dir() && all.join("docs/a.txt").is_file(), "{name}");
            // Change it.
            apply(&file, kind, &[Change::Rename { from: "docs".into(), to: "papers".into() }, Change::Delete("top.txt".into()), Change::Mkdir("new".into())]).unwrap();
            assert_eq!(names(&file, kind, ""), ["empty/", "new/", "papers/"], "{name}");
            assert_eq!(names(&file, kind, "papers/deep"), ["b.txt"], "{name}");
            let again = s.0.join("again");
            extract(&file, kind, &["papers/deep/b.txt".into()], &again).unwrap();
            assert_eq!(std::fs::read_to_string(again.join("b.txt")).unwrap(), "bbb", "{name}");
            // Replace a file by adding one of the same name.
            std::fs::write(s.0.join("b.txt"), "replaced").unwrap();
            apply(&file, kind, &[Change::Add { src: s.0.join("b.txt"), to: "papers/deep/b.txt".into() }]).unwrap();
            let replaced = s.0.join("replaced");
            extract(&file, kind, &["papers/deep/b.txt".into()], &replaced).unwrap();
            assert_eq!(std::fs::read_to_string(replaced.join("b.txt")).unwrap(), "replaced", "{name}");
            assert_eq!(names(&file, kind, "papers/deep"), ["b.txt"], "{name}: once");
        }
    }

    /// An empty archive of `kind` at `file`, as a test starts from.
    fn new_archive(file: &Path, kind: Kind) {
        match kind {
            Kind::Zip => {
                zip::ZipWriter::new(File::create(file).unwrap()).finish().unwrap();
            }
            Kind::Tar(codec) => {
                let plain = file.with_extension("empty-tar");
                tar::Builder::new(File::create(&plain).unwrap()).into_inner().unwrap();
                compress_tar(&plain, codec, file).unwrap();
                let _ = std::fs::remove_file(&plain);
            }
            Kind::SevenZ => {
                let empty = file.with_extension("empty-dir");
                std::fs::create_dir_all(&empty).unwrap();
                std::fs::write(empty.join(".keep"), "").unwrap();
                sevenz_rust2::compress_to_path(&empty, file).unwrap();
                std::fs::remove_dir_all(&empty).unwrap();
                apply(file, kind, &[Change::Delete(".keep".into())]).unwrap();
            }
            Kind::Rar => unreachable!(),
        }
    }

    /// What Cyberdog writes opens in other tools: `7z t` tests each kind it reads, GNU tar lists the zstd TAR
    /// (each skipped without the tool).
    #[test]
    fn other_tools_read_what_is_written() {
        let s = Scratch::new("interop");
        let src = tree(&s.0);
        let run = |cmd: &str, args: &[&std::ffi::OsStr]| std::process::Command::new(cmd).args(args).output();
        for (name, kind) in [("a.zip", Kind::Zip), ("a.7z", Kind::SevenZ), ("a.tar.gz", Kind::Tar(Codec::Gz)), ("a.tar.bz2", Kind::Tar(Codec::Bz2)), ("a.tar.xz", Kind::Tar(Codec::Xz)), ("a.tar.zst", Kind::Tar(Codec::Zst))] {
            let file = s.0.join(name);
            new_archive(&file, kind);
            apply(&file, kind, &[Change::Add { src: src.clone(), to: "src".into() }]).unwrap();
            let checked = if kind == Kind::Tar(Codec::Zst) {
                run("tar", &["--zstd".as_ref(), "-tf".as_ref(), file.as_os_str()])
            } else {
                run("7z", &["t".as_ref(), file.as_os_str()])
            };
            let Ok(out) = checked else {
                eprintln!("no tool for {name}: skipped");
                continue;
            };
            assert!(out.status.success(), "{name}: {}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            let listed = String::from_utf8_lossy(&out.stdout);
            assert!(listed.contains("b.txt") || listed.contains("Everything is Ok"), "{name}: {listed}");
        }
    }

    /// RAR is read only: listed and extracted, from an archive the `rar` tool makes (skipped without it).
    #[test]
    fn reads_rar() {
        let s = Scratch::new("rar");
        let src = tree(&s.0);
        let file = s.0.join("a.rar");
        let made = std::process::Command::new("rar").arg("a").arg("-r").arg("-idq").arg(&file).arg(".").current_dir(&src).status();
        if !made.is_ok_and(|st| st.success()) {
            eprintln!("rar not installed: skipped");
            return;
        }
        assert_eq!(names(&file, Kind::Rar, ""), ["docs/", "empty/", "top.txt"]);
        assert_eq!(names(&file, Kind::Rar, "docs/deep"), ["b.txt"]);
        let out = s.0.join("out");
        extract(&file, Kind::Rar, &["docs".into()], &out).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("docs/deep/b.txt")).unwrap(), "bbb");
        assert!(apply(&file, Kind::Rar, &[Change::Mkdir("x".into())]).unwrap_err().contains("RAR"));
    }

    /// A new archive of every writable kind, empty or holding a file and a folder, reads back.
    #[test]
    fn creates_every_writable_kind() {
        let s = Scratch::new("create");
        let src = tree(&s.0);
        for (_, ext) in WRITABLE {
            let kind = kind_of(ext.trim_start_matches('.')).or_else(|| kind_of(&format!("x{ext}"))).unwrap();
            let empty = s.0.join(format!("empty{ext}"));
            create(&empty, &[]).unwrap();
            assert!(list(&empty, kind, "").unwrap().is_empty(), "{ext}");
            let full = s.0.join(format!("full{ext}"));
            create(&full, &[src.join("top.txt"), src.join("docs")]).unwrap();
            assert_eq!(names(&full, kind, ""), ["docs/", "top.txt"], "{ext}");
            assert_eq!(names(&full, kind, "docs/deep"), ["b.txt"], "{ext}");
            assert!(create(&full, &[]).unwrap_err().contains("already exists"), "{ext}");
        }
        assert!(create(&s.0.join("x.rar"), &[]).is_err());
        assert!(create(&s.0.join("x.txt"), &[]).is_err());
    }

    #[test]
    fn leaves_out_paths_that_climb_out() {
        assert_eq!(clean("a/./b//c/"), Some("a/b/c".into()));
        assert_eq!(clean("\\\\win\\path.txt"), Some("win/path.txt".into()));
        assert_eq!(clean("../etc/passwd"), None);
        assert_eq!(clean("a/../../b"), None);
        let s = Scratch::new("slip");
        let file = s.0.join("evil.zip");
        let mut w = zip::ZipWriter::new(File::create(&file).unwrap());
        w.start_file("../evil.txt", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(b"x").unwrap();
        w.start_file("ok.txt", zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(b"y").unwrap();
        w.finish().unwrap();
        assert_eq!(names(&file, Kind::Zip, ""), ["ok.txt"]);
        let out = s.0.join("out");
        extract(&file, Kind::Zip, &[String::new()], &out).unwrap();
        assert!(!s.0.join("evil.txt").exists() && out.join("ok.txt").is_file());
    }

    #[test]
    fn implies_folders_and_names_stems() {
        let items = with_implied_folders(vec![Item { path: "a/b/c.txt".into(), is_dir: false, size: 1, modified: None }]);
        assert_eq!(items.iter().map(|i| (i.path.as_str(), i.is_dir)).collect::<Vec<_>>(), [("a", true), ("a/b", true), ("a/b/c.txt", false)]);
        assert_eq!(stem("Photos.TAR.GZ"), "Photos");
        assert_eq!(stem("x.7z"), "x");
        assert_eq!(kind_of(".zip"), None);
        assert_eq!(kind_of("notes.txt"), None);
        assert!(apply(Path::new("/nonexistent.rar"), Kind::Rar, &[]).unwrap_err().contains("RAR"));
    }

    #[test]
    fn finds_an_archive_in_a_typed_path() {
        let s = Scratch::new("split");
        let file = s.0.join("a.zip");
        zip::ZipWriter::new(File::create(&file).unwrap()).finish().unwrap();
        assert_eq!(split_local(&file.join("docs/x")), Some((file.clone(), "docs/x".into())));
        assert_eq!(split_local(&file), Some((file.clone(), String::new())));
        assert_eq!(split_local(&s.0), None);
    }
}
