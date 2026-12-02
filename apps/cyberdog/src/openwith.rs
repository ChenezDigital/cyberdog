//! Open With: the apps that open a kind of file, and starting one on a file.
//!
//! On Linux and the BSDs the list comes from the freedesktop.org records every desktop keeps: the file's type from
//! the shared MIME database's globs (`mime/globs2`), the apps that declare that type from their `.desktop` entries
//! (`applications/`, Flatpak's exports among them), and the user's and system's default from `mimeapps.list`, which
//! goes first. They are read once, at the first Open With, and kept. Windows has no list here: Open With shows the
//! system's own chooser. macOS shows neither, for now.

use std::path::{Path, PathBuf};

/// The menu lists the apps for a file (Linux, the BSDs).
pub const LISTS: bool = cfg!(all(unix, not(target_os = "macos"), not(target_os = "android")));
/// The menu has Open With… for the system's chooser (Windows).
pub const CHOOSER: bool = cfg!(windows);

/// An app that opens a kind of file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// The desktop file id (`org.gnome.Loupe.desktop`).
    pub id: String,
    /// Its name in the interface language when the entry has one.
    pub name: String,
    /// The command, with its field codes (`%f`, `%U`).
    exec: String,
    /// The default app for the file's type.
    pub default: bool,
}

/// The apps that open `file_name`, the default first, then by name. Empty where the system keeps no list.
pub fn apps_for(file_name: &str) -> Vec<App> {
    if !LISTS {
        return Vec::new();
    }
    let index = index();
    let Some(mime) = index.mime_of(file_name) else { return Vec::new() };
    // The type and the ones it is a kind of (a Python script is text/plain too), nearest first.
    let kinds = index.kinds_of(&mime);
    let default = kinds.iter().find_map(|k| index.defaults.iter().find(|(m, _)| m == k).and_then(|(_, ids)| ids.first()));
    let mut apps: Vec<App> = index
        .apps
        .iter()
        .filter(|a| kinds.iter().any(|k| a.mimes.contains(k) || index.added.iter().any(|(m, id)| m == k && *id == a.id)))
        .map(|a| App { id: a.id.clone(), name: a.name.clone(), exec: a.exec.clone(), default: default == Some(&a.id) })
        .collect();
    apps.sort_by(|a, b| b.default.cmp(&a.default).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    apps.dedup_by(|a, b| a.id == b.id);
    apps
}

/// The app `id` (a desktop file id) as [`apps_for`] gives it, for a file whose type it may not declare.
pub fn app(id: &str) -> Option<App> {
    index().apps.iter().find(|a| a.id == id).map(|a| App { id: a.id.clone(), name: a.name.clone(), exec: a.exec.clone(), default: false })
}

/// Starts `app` on the local file `path`.
pub fn launch(app: &App, path: &Path) -> std::io::Result<()> {
    let argv = command_line(&app.exec, path);
    let Some((program, args)) = argv.split_first() else {
        return Err(std::io::Error::other(format!("{} has no command", app.name)));
    };
    let mut child = std::process::Command::new(program).args(args).spawn()?;
    // Reaped when it ends, so a closed app leaves no zombie behind while Cyberdog runs.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Shows the system's own Open With chooser for the local file `path` (Windows).
pub fn system_chooser(path: &Path) -> std::io::Result<()> {
    if !CHOOSER {
        return Err(std::io::Error::other("this system has no Open With chooser"));
    }
    std::process::Command::new("rundll32").arg("shell32.dll,OpenAs_RunDLL").arg(path).spawn().map(|_| ())
}

/// The arguments of the desktop entry command `exec` run on `path`: its words, quoted ones unquoted, with the field
/// codes filled in (`%f` `%F` the path, `%u` `%U` its `file://` URI) or dropped (`%i` `%c` `%k`), and `%%` a `%`. A
/// command with no file code gets the path at its end, as the specification asks.
fn command_line(exec: &str, path: &Path) -> Vec<String> {
    let file = path.to_string_lossy().into_owned();
    let uri = format!("file://{}", percent_path(&file));
    let mut args = Vec::new();
    let mut took_file = false;
    for word in words(exec) {
        match word.as_str() {
            "%f" | "%F" => {
                args.push(file.clone());
                took_file = true;
            }
            "%u" | "%U" => {
                args.push(uri.clone());
                took_file = true;
            }
            "%i" | "%c" | "%k" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            _ => args.push(word.replace("%%", "%")),
        }
    }
    if !took_file {
        args.push(file);
    }
    args
}

/// The words of a desktop entry command: split at spaces outside double quotes; inside them `\"`, `` \` ``, `\$` and
/// `\\` stand for the character.
fn words(exec: &str) -> Vec<String> {
    let (mut out, mut word, mut quoted, mut any) = (Vec::new(), String::new(), false, false);
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            '\\' if quoted => {
                if let Some(next) = chars.next() {
                    word.push(next);
                }
            }
            ' ' | '\t' if !quoted => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                }
                any = false;
            }
            _ => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// `path` with the characters a URI cannot hold escaped.
fn percent_path(path: &str) -> String {
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What the records say, read once.
#[derive(Default)]
struct Index {
    /// Each glob of the MIME database: its weight, the type, the pattern in lowercase.
    globs: Vec<(u32, String, String)>,
    apps: Vec<Entry>,
    /// The default apps of each type, in the order the lists give them.
    defaults: Vec<(String, Vec<String>)>,
    /// Apps the user added for a type (`[Added Associations]`).
    added: Vec<(String, String)>,
    /// Old names of types and the current one (`application/x-matroska` → `video/matroska`).
    aliases: std::collections::HashMap<String, String>,
    /// Each type and the types it is a kind of (`text/x-python` → `text/plain`).
    parents: Vec<(String, String)>,
}

struct Entry {
    id: String,
    name: String,
    exec: String,
    mimes: Vec<String>,
}

fn index() -> &'static Index {
    static INDEX: std::sync::OnceLock<Index> = std::sync::OnceLock::new();
    INDEX.get_or_init(Index::read)
}

/// The data folders in precedence order: `$XDG_DATA_HOME`, then each of `$XDG_DATA_DIRS`.
fn data_dirs() -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let mut dirs = vec![std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share"))];
    let shared = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(shared.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    dirs
}

/// The `mimeapps.list` files in precedence order.
fn mimeapps_lists() -> Vec<PathBuf> {
    let home = std::env::home_dir().unwrap_or_default();
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let mut lists = vec![config.join("mimeapps.list")];
    let config_dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    lists.extend(config_dirs.split(':').map(|d| PathBuf::from(d).join("mimeapps.list")));
    lists.extend(data_dirs().into_iter().map(|d| d.join("applications/mimeapps.list")));
    lists
}

impl Index {
    fn read() -> Index {
        let mut index = Index::default();
        for dir in data_dirs() {
            if let Ok(text) = std::fs::read_to_string(dir.join("mime/globs2")) {
                index.globs.extend(text.lines().filter(|l| !l.starts_with('#')).filter_map(|l| {
                    let mut parts = l.split(':');
                    let weight = parts.next()?.parse().ok()?;
                    let mime = parts.next()?.to_string();
                    let glob = parts.next()?.to_lowercase();
                    Some((weight, mime, glob))
                }));
            }
        }
        for dir in data_dirs() {
            let pairs = |name: &str| -> Vec<(String, String)> {
                std::fs::read_to_string(dir.join("mime").join(name))
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|l| l.split_once(' ').map(|(a, b)| (a.to_string(), b.trim().to_string())))
                    .collect()
            };
            for (alias, canonical) in pairs("aliases") {
                index.aliases.entry(alias).or_insert(canonical);
            }
            index.parents.extend(pairs("subclasses"));
        }
        let lang = language();
        let mut seen = std::collections::HashSet::new();
        for dir in data_dirs() {
            let root = dir.join("applications");
            let mut files = Vec::new();
            collect_desktop_files(&root, &mut files, 0);
            for file in files {
                let id = file.strip_prefix(&root).map(|p| p.to_string_lossy().replace('/', "-")).unwrap_or_default();
                // The first folder that holds an id wins: the user's own entries over the system's.
                if !seen.insert(id.clone()) {
                    continue;
                }
                if let Some(mut entry) = std::fs::read_to_string(&file).ok().and_then(|text| parse_entry(&id, &text, &lang)) {
                    // Apps name types by old names too: their current names, as the globs give them.
                    entry.mimes = entry.mimes.iter().map(|m| index.canonical(m)).collect();
                    index.apps.push(entry);
                }
            }
        }
        for list in mimeapps_lists() {
            let Ok(text) = std::fs::read_to_string(list) else { continue };
            let mut section = String::new();
            for line in text.lines().map(str::trim) {
                if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                    section = name.to_string();
                    continue;
                }
                let Some((mime, ids)) = line.split_once('=') else { continue };
                let ids: Vec<String> = ids.split(';').filter(|i| !i.is_empty()).map(str::to_string).collect();
                match section.as_str() {
                    // The first list that names a type's default decides it.
                    "Default Applications" => {
                        let mime = index.canonical(mime);
                        if !index.defaults.iter().any(|(m, _)| *m == mime) {
                            index.defaults.push((mime, ids));
                        }
                    }
                    "Added Associations" => {
                        let mime = index.canonical(mime);
                        index.added.extend(ids.into_iter().map(|id| (mime.clone(), id)));
                    }
                    _ => {}
                }
            }
        }
        index
    }

    /// The current name of the type `mime`.
    fn canonical(&self, mime: &str) -> String {
        self.aliases.get(mime).cloned().unwrap_or_else(|| mime.to_string())
    }

    /// `mime` and every type it is a kind of, nearest first, each once.
    fn kinds_of(&self, mime: &str) -> Vec<String> {
        let mut kinds = vec![mime.to_string()];
        let mut at = 0;
        while at < kinds.len() && kinds.len() < 16 {
            let parents: Vec<String> = self.parents.iter().filter(|(child, _)| *child == kinds[at]).map(|(_, p)| self.canonical(p)).collect();
            for p in parents {
                if !kinds.contains(&p) {
                    kinds.push(p);
                }
            }
            at += 1;
        }
        kinds
    }

    /// The type of `file_name` by the database's globs: the heaviest match, then the longest pattern.
    fn mime_of(&self, file_name: &str) -> Option<String> {
        let name = file_name.to_lowercase();
        self.globs
            .iter()
            .filter(|(_, _, glob)| glob_matches(glob, &name))
            .max_by_key(|(weight, _, glob)| (*weight, glob.len()))
            .map(|(_, mime, _)| mime.clone())
    }
}

/// Whether the lowercase `name` matches the lowercase glob: `*.ext` ends, a plain name is the whole name.
fn glob_matches(glob: &str, name: &str) -> bool {
    match glob.strip_prefix('*') {
        Some(tail) if !tail.contains(['*', '?', '[']) => name.ends_with(tail),
        Some(_) => false,
        None if !glob.contains(['*', '?', '[']) => name == glob,
        None => false,
    }
}

fn collect_desktop_files(dir: &Path, out: &mut Vec<PathBuf>, depth: u8) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for item in read.flatten() {
        let path = item.path();
        if path.is_dir() && depth < 4 {
            collect_desktop_files(&path, out, depth + 1);
        } else if path.extension().is_some_and(|e| e == "desktop") {
            out.push(path);
        }
    }
}

/// The interface language's names for a localized key: `de_DE`, then `de`.
fn language() -> Vec<String> {
    let lang = std::env::var("LC_MESSAGES").or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let lang = lang.split(['.', '@']).next().unwrap_or_default().to_string();
    let short = lang.split('_').next().unwrap_or_default().to_string();
    [lang, short].into_iter().filter(|l| !l.is_empty() && l != "C" && l != "POSIX").collect()
}

/// An application entry from a `.desktop` file, or `None` for one hidden, not shown or not an application.
fn parse_entry(id: &str, text: &str, lang: &[String]) -> Option<Entry> {
    let mut in_entry = false;
    let (mut name, mut local_name, mut exec, mut mimes) = (None, None::<(usize, String)>, None, Vec::new());
    let mut application = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "Type" => application = value == "Application",
            "Name" => name = Some(value.to_string()),
            "Exec" => exec = Some(value.to_string()),
            "MimeType" => mimes = value.split(';').filter(|m| !m.is_empty()).map(str::to_string).collect(),
            "NoDisplay" | "Hidden" if value == "true" => return None,
            _ => {
                if let Some(code) = key.strip_prefix("Name[").and_then(|k| k.strip_suffix(']'))
                    && let Some(rank) = lang.iter().position(|l| l == code)
                    && local_name.as_ref().is_none_or(|(held, _)| rank < *held)
                {
                    local_name = Some((rank, value.to_string()));
                }
            }
        }
    }
    let name = local_name.map(|(_, n)| n).or(name)?;
    let exec = exec?;
    (application && !mimes.is_empty()).then(|| Entry { id: id.to_string(), name, exec, mimes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_field_codes() {
        let p = Path::new("/home/me/a b.png");
        assert_eq!(command_line("loupe %U", p), ["loupe", "file:///home/me/a%20b.png"]);
        assert_eq!(command_line("gimp-2.10 %f --new", p), ["gimp-2.10", "/home/me/a b.png", "--new"]);
        assert_eq!(command_line("\"/opt/My App/run\" --x=\"1 2\" %F", p), ["/opt/My App/run", "--x=1 2", "/home/me/a b.png"]);
        assert_eq!(command_line("viewer -i %i %c", p), ["viewer", "-i", "/home/me/a b.png"], "dropped codes, path appended");
        assert_eq!(command_line("flatpak run --command=x org.App @@u %U @@", p), ["flatpak", "run", "--command=x", "org.App", "@@u", "file:///home/me/a%20b.png", "@@"]);
        assert_eq!(command_line("echo 100%% %f", p), ["echo", "100%", "/home/me/a b.png"]);
    }

    #[test]
    fn reads_an_entry() {
        let text = "[Desktop Entry]\nType=Application\nName=Image Viewer\nName[de]=Bildbetrachter\nExec=loupe %U\nMimeType=image/png;image/jpeg;\n[Desktop Action new]\nName=Other\nExec=other\n";
        let e = parse_entry("org.gnome.Loupe.desktop", text, &["de_DE".into(), "de".into()]).unwrap();
        assert_eq!((e.name.as_str(), e.exec.as_str()), ("Bildbetrachter", "loupe %U"));
        assert_eq!(e.mimes, ["image/png", "image/jpeg"]);
        assert!(parse_entry("x.desktop", "[Desktop Entry]\nType=Application\nName=X\nExec=x\nMimeType=a/b;\nNoDisplay=true\n", &[]).is_none());
        assert!(parse_entry("x.desktop", "[Desktop Entry]\nType=Link\nName=X\nURL=x\n", &[]).is_none());
    }

    #[test]
    fn matches_globs() {
        let index = Index {
            globs: vec![(50, "application/gzip".into(), "*.gz".into()), (50, "application/x-compressed-tar".into(), "*.tar.gz".into()), (80, "text/x-makefile".into(), "makefile".into())],
            ..Index::default()
        };
        assert_eq!(index.mime_of("A.TAR.GZ").as_deref(), Some("application/x-compressed-tar"), "the longer pattern");
        assert_eq!(index.mime_of("x.gz").as_deref(), Some("application/gzip"));
        assert_eq!(index.mime_of("Makefile").as_deref(), Some("text/x-makefile"));
        assert_eq!(index.mime_of("readme"), None);
    }

    #[test]
    fn follows_aliases_and_kinds() {
        let index = Index {
            aliases: [("application/x-matroska".to_string(), "video/matroska".to_string())].into(),
            parents: vec![("text/x-python".into(), "text/x-script".into()), ("text/x-script".into(), "text/plain".into())],
            ..Index::default()
        };
        assert_eq!(index.canonical("application/x-matroska"), "video/matroska");
        assert_eq!(index.kinds_of("text/x-python"), ["text/x-python", "text/x-script", "text/plain"]);
    }
}
