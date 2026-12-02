//! The command line: `cyberdog ls|cp|mv|rm|mkdir|cat|extract|remotes …` does without a window what the panes do, on
//! the same code: local paths, rclone connections (`remote:path`) and paths through archives (`a.zip/docs`).
//!
//! rclone starts only when a command names a connection, with the program, config file and keyring passwords set in
//! Preferences. Errors go to stderr; the exit code is 0 on success, 1 when something failed, 2 for a usage mistake.

use crate::{archive, model::FileEntry, worker};
use cyberdog_rclone::{Daemon, Location, Rc};
use std::io::{BufRead as _, Write as _};
use std::path::Path;

/// Whether the first argument starts a command line rather than the app: any word (an unknown one gets the usage),
/// or a request for help. The app's own options start with `--`.
pub fn is_command(first: &str) -> bool {
    !first.starts_with('-') || matches!(first, "--help" | "-h")
}

pub const USAGE: &str = "\
Usage: cyberdog <command> [options] <places>

Commands:
  ls [-l] [-a] [PLACE]       List a folder (default: the current one). -l shows type, size and
                             time; -a shows hidden files too. An archive lists as a folder.
  cp [-q] SOURCE... DEST     Copy files and folders (folders with everything in them).
  mv [-q] SOURCE... DEST     Move files and folders.
  sync [-n] [-q] SOURCE DEST Make the folder DEST the same as SOURCE: copy what is new or changed,
                             DELETE what SOURCE does not have. -n (--dry-run) lists the changes
                             and changes nothing: + copy, * replace, - delete.
  rm PLACE...                Delete files and folders (folders with everything in them).
  mkdir PLACE...             Make folders.
  cat FILE                   Write a file's contents to standard output.
  extract [-q] ARCHIVE [DEST]
                             Extract everything in an archive into DEST, by default into a new
                             folder beside it named after it (photos.zip -> photos/).
  df REMOTE:                 Show the space used and free on a connection.
  link PLACE                 Print a public link to a file or folder on a connection.
  help                       Show this help.

Connections:
  remote list                List the connections and their types (also: cyberdog remotes).
  remote types [WORD]        List the kinds of connection, those matching WORD when given.
  remote options TYPE [-a]   List the settings a kind of connection takes; -a adds advanced ones.
  remote add NAME TYPE [KEY=VALUE]...
                             Add a connection. KEY=- reads the value from standard input (a line),
                             so a password stays out of the shell's history.
  remote set NAME KEY=VALUE...
                             Change settings of a connection (KEY=- as for add).
  remote show NAME           Show a connection's settings, passwords and keys masked.
  remote test NAME           Check that a connection opens.
  remote rm NAME...          Remove connections, with their passwords in the system keyring.

Places:
  /home/me/file.txt, docs    A path on this computer, relative to the current folder.
  remote:path/to/file        A path on an rclone connection.
  photos.zip/2024/a.jpg      A path through an archive: inside it. ZIP, TAR (.tar.gz, .tar.bz2,
  box:backup.7z/docs         .tar.xz, .tar.zst), 7z read and write; RAR read only.
  photos.zip/                An archive's own contents (a trailing slash); photos.zip alone is the
                             archive file itself (except for ls, which opens it).

With several sources, or a DEST that is a folder or ends with a slash, each source goes into
DEST under its own name; otherwise the one source is copied or moved to the name DEST.

cp, mv, extract and sync show their progress on standard error when it is a terminal; -q hides it.

Exit status: 0 on success, 1 when an operation failed, 2 for a usage mistake.";

/// What went wrong: a usage mistake (exit 2) or a failed operation (exit 1).
#[derive(Debug, PartialEq)]
pub enum Failure {
    Usage(String),
    Failed(String),
}

impl From<String> for Failure {
    fn from(e: String) -> Self {
        Failure::Failed(e)
    }
}

/// Runs the command line `args` (without the program name); returns the exit code.
pub fn run(args: &[String]) -> i32 {
    let mut out = std::io::stdout().lock();
    // Progress for people watching: only when standard error is a terminal, never into a file or a pipe.
    use std::io::IsTerminal as _;
    let mut session = Session { progress: std::io::stderr().is_terminal(), ..Session::default() };
    match execute(args, &mut out, &mut session) {
        Ok(()) => 0,
        Err(Failure::Usage(e)) => {
            eprintln!("cyberdog: {e}\nTry “cyberdog help”.");
            2
        }
        Err(Failure::Failed(e)) => {
            eprintln!("cyberdog: {e}");
            1
        }
    }
}

/// rclone, started once a command needs it.
#[derive(Default)]
pub struct Session {
    daemon: Option<Daemon>,
    /// A client given instead of starting rclone (the tests').
    pub given: Option<Rc>,
    /// Where `KEY=-` values are read from: standard input, or the tests' lines.
    pub input: Option<Box<dyn std::io::BufRead>>,
    /// Cyberdog's saved state, for the connection passwords it keeps; the tests leave it out.
    pub state_file: Option<std::path::PathBuf>,
    /// Copies show their progress on standard error.
    pub progress: bool,
}

impl Session {
    /// The next line of input, for a `KEY=-` value.
    fn read_line(&mut self, key: &str) -> Result<String, Failure> {
        let mut line = String::new();
        let read = match &mut self.input {
            Some(input) => input.read_line(&mut line),
            None => std::io::stdin().lock().read_line(&mut line),
        };
        match read {
            Ok(0) => Err(Failure::Failed(format!("{key}: no value on standard input"))),
            Ok(_) => Ok(line.trim_end_matches(['\r', '\n']).to_string()),
            Err(e) => Err(Failure::Failed(format!("{key}: {e}"))),
        }
    }

    fn state_path(&self) -> std::path::PathBuf {
        self.state_file.clone().unwrap_or_else(|| skeleton_ui::core::AppPaths::for_app(crate::INFO.id).config.join("state.toml"))
    }
}

impl Session {
    /// The rclone client when one of `places` is on a connection, `None` when all are on this computer.
    fn rc_for(&mut self, places: &[&Location]) -> Result<Option<Rc>, Failure> {
        if places.iter().all(|p| p.outer_is_local()) {
            return Ok(None);
        }
        if let Some(rc) = &self.given {
            return Ok(Some(rc.clone()));
        }
        Ok(Some(self.start()?))
    }

    fn start(&mut self) -> Result<Rc, Failure> {
        if let Some(d) = &self.daemon {
            return Ok(d.rc().clone());
        }
        if let Some(rc) = &self.given {
            return Ok(rc.clone());
        }
        let paths = skeleton_ui::core::AppPaths::for_app(crate::INFO.id);
        let state = skeleton_ui::core::Settings::<crate::State>::load(self.state_path()).value;
        let how = crate::StartRclone { downloaded: paths.data.join("rclone"), program: state.rclone_program.clone(), config: state.rclone_config_file.clone() };
        let daemon = crate::start_rclone(&how).map_err(|e| Failure::Failed(format!("rclone: {e}")))?;
        // Passwords kept in the system keyring, as the app gives them.
        for (name, spec) in state.secrets.iter().filter(|(_, s)| s.keyring) {
            if let Some(found) = spec.load(name) {
                let _ = daemon.rc().set_secrets(name, &found);
            }
        }
        let rc = daemon.rc().clone();
        self.daemon = Some(daemon);
        Ok(rc)
    }
}

/// Runs one command, writing its output to `out`.
pub fn execute(args: &[String], out: &mut dyn std::io::Write, session: &mut Session) -> Result<(), Failure> {
    let Some((command, rest)) = args.split_first() else { return Err(Failure::Usage("no command given".into())) };
    let (flags, places): (Vec<&String>, Vec<&String>) = rest.iter().partition(|a| a.starts_with('-') && a.len() > 1);
    let allow = |known: &[&str]| -> Result<(), Failure> {
        match flags.iter().find(|f| !known.contains(&f.as_str())) {
            Some(f) => Err(Failure::Usage(format!("{command}: unknown option {f}"))),
            None => Ok(()),
        }
    };
    let write = |out: &mut dyn std::io::Write, text: String| writeln!(out, "{text}").map_err(|e| Failure::Failed(e.to_string()));
    match command.as_str() {
        "help" | "--help" | "-h" => write(out, USAGE.to_string()),
        "ls" => {
            allow(&["-l", "-a", "-la", "-al"])?;
            let long = flags.iter().any(|f| f.contains('l'));
            let all = flags.iter().any(|f| f.contains('a'));
            let at = match places.as_slice() {
                [] => place(".", true),
                [p] => place(p, true),
                _ => return Err(Failure::Usage("ls: one place at a time".into())),
            };
            let rc = session.rc_for(&[&at])?;
            let mut entries: Vec<FileEntry> = worker::list(rc.as_ref(), &at)?.into_iter().filter(|e| all || !e.is_hidden()).collect();
            entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
            for e in entries {
                let name = if e.is_dir { format!("{}/", e.name) } else { e.name.clone() };
                if long {
                    let size = e.size.map(crate::model::human_size).unwrap_or_else(|| "-".into());
                    let time = e.modified.map(|t| t.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_else(|| "-".into());
                    write(out, format!("{:<6} {size:>10}  {time:<16}  {name}", if e.is_dir { "folder" } else { "file" }))?;
                } else {
                    write(out, name)?;
                }
            }
            Ok(())
        }
        "cp" | "mv" => {
            allow(&["-q"])?;
            let shows = session.progress && flags.is_empty();
            let mv = command == "mv";
            let Some((dest, sources)) = places.split_last().filter(|(_, s)| !s.is_empty()) else {
                return Err(Failure::Usage(format!("{command}: give a source and a destination")));
            };
            let dest_at = place(dest, false);
            let froms: Vec<Location> = sources.iter().map(|s| place(s, false)).collect();
            let mut all: Vec<&Location> = froms.iter().collect();
            all.push(&dest_at);
            let rc = session.rc_for(&all)?;
            let into = sources.len() > 1 || dest.ends_with('/') || dest.ends_with('\\') || kind(rc.as_ref(), &dest_at)? == Some(true);
            for from in &froms {
                let Some(is_dir) = kind(rc.as_ref(), from)? else { return Err(Failure::Failed(format!("{}: no such file or folder", from.shown()))) };
                let to = if into { dest_at.join(from.name()) } else { dest_at.clone() };
                if from.display() == to.display() {
                    return Err(Failure::Failed(format!("{}: source and destination are the same", from.shown())));
                }
                let label = if froms.len() > 1 { format!("[{}/{}] {}", froms.iter().position(|f| f == from).unwrap_or(0) + 1, froms.len(), from.name()) } else { from.name().to_string() };
                let meter = shows.then(|| Meter::start(label));
                let result = worker::copy_any(rc.as_ref(), from, &to, is_dir, mv, &mut |p| {
                    if let Some(m) = &meter {
                        m.update(p);
                    }
                });
                if let Some(m) = meter {
                    m.finish(result.is_ok());
                }
                result.map_err(|e| Failure::Failed(format!("{}: {e}", from.shown())))?;
            }
            Ok(())
        }
        "sync" => {
            allow(&["-n", "--dry-run", "-q"])?;
            let dry = flags.iter().any(|f| *f == "-n" || *f == "--dry-run");
            let shows = session.progress && !flags.iter().any(|f| *f == "-q");
            let [src, dst] = places.as_slice() else { return Err(Failure::Usage("sync: give a source folder and a destination folder".into())) };
            let (from, to) = (place(src, false), place(dst, false));
            if let Some(why) = worker::sync_refusal(&from, &to) {
                return Err(Failure::Failed(why));
            }
            let rc = session.start()?;
            if kind(Some(&rc), &from)? != Some(true) {
                return Err(Failure::Failed(format!("{}: no such folder", from.shown())));
            }
            if kind(Some(&rc), &to)? == Some(false) {
                return Err(Failure::Failed(format!("{}: is a file, not a folder", to.shown())));
            }
            if dry {
                let plan = worker::plan_sync(&rc, &from, &to)?;
                for (mark, path) in plan.changes() {
                    write(out, format!("{mark} {path}"))?;
                }
                for path in &plan.errors {
                    write(out, format!("! {path}"))?;
                }
                return write(out, format!("{} to copy, {} to replace, {} to delete, {} unchanged", plan.add.len(), plan.replace.len(), plan.delete.len(), plan.same));
            }
            let meter = shows.then(|| Meter::start(format!("sync {}", from.name())));
            let result = worker::sync(&rc, &from, &to, &mut |p| {
                if let Some(m) = &meter {
                    m.update(p);
                }
            });
            if let Some(m) = meter {
                m.finish(result.is_ok());
            }
            result.map_err(Failure::Failed)
        }
        "rm" => {
            allow(&["-r", "-rf", "-f"])?;
            if places.is_empty() {
                return Err(Failure::Usage("rm: give what to delete".into()));
            }
            for p in places {
                let at = place(p, false);
                let rc = session.rc_for(&[&at])?;
                if at.inner.as_deref() == Some("") {
                    return Err(Failure::Failed(format!("{}: to delete the archive, leave out the trailing slash", at.shown())));
                }
                let Some(is_dir) = kind(rc.as_ref(), &at)? else { return Err(Failure::Failed(format!("{}: no such file or folder", at.shown()))) };
                worker::delete(rc.as_ref(), &at, is_dir).map_err(|e| Failure::Failed(format!("{}: {e}", at.shown())))?;
            }
            Ok(())
        }
        "mkdir" => {
            allow(&["-p"])?;
            if places.is_empty() {
                return Err(Failure::Usage("mkdir: give the folder to make".into()));
            }
            for p in places {
                let at = place(p, false);
                let rc = session.rc_for(&[&at])?;
                let result = if at.is_local() {
                    std::fs::create_dir_all(worker::local_path(&at)).map_err(|e| e.to_string())
                } else {
                    worker::Op::Mkdir(at.clone()).run(rc.as_ref())
                };
                result.map_err(|e| Failure::Failed(format!("{}: {e}", at.shown())))?;
            }
            Ok(())
        }
        "cat" => {
            allow(&[])?;
            let [p] = places.as_slice() else { return Err(Failure::Usage("cat: one file at a time".into())) };
            let at = place(p, false);
            let rc = session.rc_for(&[&at])?;
            if kind(rc.as_ref(), &at)? != Some(false) {
                return Err(Failure::Failed(format!("{}: not a file", at.shown())));
            }
            let copy = worker::local_copy(rc.as_ref(), &at)?;
            let result = std::fs::File::open(&copy).and_then(|mut f| std::io::copy(&mut f, out)).map(drop).map_err(|e| Failure::Failed(e.to_string()));
            if !at.is_local() {
                let _ = std::fs::remove_file(&copy);
            }
            result
        }
        "extract" => {
            allow(&["-q"])?;
            let shows = session.progress && flags.is_empty();
            let (file, dest) = match places.as_slice() {
                [a] => (place(a, false), None),
                [a, d] => (place(a, false), Some(place(d, false))),
                _ => return Err(Failure::Usage("extract: give an archive and, if you like, where to".into())),
            };
            let file = file.archive_file();
            if archive::kind_of(file.name()).is_none() {
                return Err(Failure::Failed(format!("{}: not an archive Cyberdog opens", file.shown())));
            }
            let dest = dest.unwrap_or_else(|| file.parent().unwrap_or_else(|| file.clone()).join(archive::stem(file.name())));
            let rc = session.rc_for(&[&file, &dest])?;
            if kind(rc.as_ref(), &file)? != Some(false) {
                return Err(Failure::Failed(format!("{}: no such archive", file.shown())));
            }
            if dest.is_local() {
                std::fs::create_dir_all(worker::local_path(&dest)).map_err(|e| e.to_string())?;
            }
            let meter = shows.then(|| Meter::start(format!("extract {}", file.name())));
            let result = worker::copy_any(rc.as_ref(), &Location::archive_root(&file), &dest, true, false, &mut |p| {
                if let Some(m) = &meter {
                    m.update(p);
                }
            });
            if let Some(m) = meter {
                m.finish(result.is_ok());
            }
            result.map_err(Failure::Failed)
        }
        "remotes" => {
            allow(&[])?;
            remote(&["list".to_string()], out, session)
        }
        "remote" => remote(rest, out, session),
        "df" => {
            allow(&[])?;
            let [p] = places.as_slice() else { return Err(Failure::Usage("df: one connection at a time".into())) };
            let at = place(p, false);
            if at.outer_is_local() {
                return Err(Failure::Usage(format!("df: “{p}” is not a connection (remote:)")));
            }
            let rc = session.start()?;
            let u = rc.about(&at.fs).map_err(|e| Failure::Failed(e.to_string()))?;
            let size = |v: Option<i64>| v.map(|b| crate::model::human_size(b.max(0) as u64)).unwrap_or_else(|| "-".into());
            write(out, format!("total {}\nused  {}\nfree  {}", size(u.total), size(u.used), size(u.free)))
        }
        "link" => {
            allow(&[])?;
            let [p] = places.as_slice() else { return Err(Failure::Usage("link: one place at a time".into())) };
            let at = place(p, false);
            if !at.outer_is_local() && !at.is_archive() {
                let rc = session.start()?;
                let url = rc.public_link(&at).map_err(|e| Failure::Failed(format!("{}: {e}", at.shown())))?;
                return write(out, url);
            }
            Err(Failure::Usage(format!("link: “{p}” is not a file or folder on a connection")))
        }
        other => Err(Failure::Usage(format!("unknown command “{other}”"))),
    }
}

/// One copy's progress line on standard error, drawn again in place every so often by a thread of its own, so it
/// moves (the spinner, the time) even while the copier has nothing new to tell.
struct Meter {
    shown: std::sync::Arc<std::sync::Mutex<(worker::Progress, bool)>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    label: String,
    since: std::time::Instant,
}

impl Meter {
    fn start(label: String) -> Self {
        let shown = std::sync::Arc::new(std::sync::Mutex::new((worker::Progress::default(), false)));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let since = std::time::Instant::now();
        let thread = {
            let (shown, stop, label) = (shown.clone(), stop.clone(), label.clone());
            std::thread::spawn(move || {
                let width = std::env::var("COLUMNS").ok().and_then(|c| c.parse::<usize>().ok()).unwrap_or(80);
                let mut frame = 0;
                // A quick copy finishes before anything is drawn: no line flashes up for it. Waits are parks, which
                // `finish` cuts short.
                let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
                while !stopped() && since.elapsed() < std::time::Duration::from_millis(300) {
                    std::thread::park_timeout(std::time::Duration::from_millis(300).saturating_sub(since.elapsed()));
                }
                while !stopped() {
                    let (p, _) = *shown.lock().unwrap_or_else(|e| e.into_inner());
                    let text = line(&label, p, since.elapsed(), frame);
                    eprint!("\r\x1b[K{}", fit(&text, width.saturating_sub(1)));
                    let _ = std::io::stderr().flush();
                    frame += 1;
                    std::thread::park_timeout(std::time::Duration::from_millis(120));
                }
            })
        };
        Meter { shown, stop, thread: Some(thread), label, since }
    }

    fn update(&self, p: worker::Progress) {
        *self.shown.lock().unwrap_or_else(|e| e.into_inner()) = (p, true);
    }

    /// Takes the line away; a copy that took a while leaves one line saying what it did.
    fn finish(mut self, ok: bool) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
        let took = self.since.elapsed();
        if took.as_millis() >= 300 {
            eprint!("\r\x1b[K");
            if ok {
                let (p, _) = *self.shown.lock().unwrap_or_else(|e| e.into_inner());
                let size = if p.done > 0 { format!("{} ", crate::model::human_size(p.done)) } else { String::new() };
                eprintln!("✓ {}  {size}in {}", self.label, clock(took.as_secs_f64()));
            }
        }
    }
}

/// The progress line: what is copied, how much of how much, the speed and the time left (or taken, when the size
/// is unknown).
fn line(label: &str, p: worker::Progress, elapsed: std::time::Duration, frame: usize) -> String {
    const SPIN: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    let spin = SPIN[frame % SPIN.len()];
    let secs = elapsed.as_secs_f64();
    let size = crate::model::human_size;
    let speed = p.speed.or_else(|| (secs >= 0.5 && p.done > 0).then(|| p.done as f64 / secs));
    let rate = speed.map(|s| format!("  {}/s", size(s as u64))).unwrap_or_default();
    match p.total {
        Some(total) if total > 0 => {
            let pct = (p.done as f64 * 100.0 / total as f64).min(100.0);
            let left = speed.filter(|s| *s > 0.0).map(|s| format!("  {} left", clock(total.saturating_sub(p.done) as f64 / s))).unwrap_or_default();
            format!("{spin} {label}  {} / {}  {pct:.0}%{rate}{left}", size(p.done), size(total))
        }
        _ if p.done > 0 => format!("{spin} {label}  {}{rate}  {}", size(p.done), clock(secs)),
        _ => format!("{spin} {label}  {}", clock(secs)),
    }
}

/// Seconds as `m:ss`, or `h:mm:ss` from an hour.
fn clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// `text` cut to `width` characters, an ellipsis showing the cut.
fn fit(text: &str, width: usize) -> String {
    if text.chars().count() <= width || width < 2 {
        return text.to_string();
    }
    let mut cut: String = text.chars().take(width - 1).collect();
    cut.push('…');
    cut
}

/// `cyberdog remote …`: the connections themselves.
fn remote(args: &[String], out: &mut dyn std::io::Write, session: &mut Session) -> Result<(), Failure> {
    let write = |out: &mut dyn std::io::Write, text: String| writeln!(out, "{text}").map_err(|e| Failure::Failed(e.to_string()));
    let failed = |e: cyberdog_rclone::Error| Failure::Failed(e.to_string());
    let Some((sub, rest)) = args.split_first() else { return Err(Failure::Usage("remote: say what to do: list, types, options, add, set, show, test or rm".into())) };
    let (flags, words): (Vec<&String>, Vec<&String>) = rest.iter().partition(|a| a.starts_with('-') && a.len() > 1 && !a.contains('='));
    if let Some(f) = flags.iter().find(|f| !(sub == "options" && f.as_str() == "-a")) {
        return Err(Failure::Usage(format!("remote {sub}: unknown option {f}")));
    }
    // A connection's name as written, with or without its colon.
    let name_of = |w: &str| w.trim_end_matches(':').to_string();
    match sub.as_str() {
        "list" | "ls" => {
            for r in session.start()?.remotes().map_err(failed)? {
                write(out, format!("{}:\t{}", r.name, r.kind))?;
            }
            Ok(())
        }
        "types" => {
            let word = words.first().map(|w| w.to_lowercase());
            for p in session.start()?.providers().map_err(failed)? {
                let line = format!("{:<20} {}", p.prefix, p.description);
                if word.as_ref().is_none_or(|w| line.to_lowercase().contains(w)) {
                    write(out, line.trim_end().to_string())?;
                }
            }
            Ok(())
        }
        "options" => {
            let [kind] = words.as_slice() else { return Err(Failure::Usage("remote options: give a type (see “cyberdog remote types”)".into())) };
            let advanced = !flags.is_empty();
            let p = provider(&session.start()?, kind)?;
            for o in p.options.iter().filter(|o| advanced || !o.advanced) {
                let mut marks = Vec::new();
                if o.required {
                    marks.push("required");
                }
                if crate::secrets::is_secret(o) {
                    marks.push("secret");
                }
                if o.advanced {
                    marks.push("advanced");
                }
                let marks = if marks.is_empty() { String::new() } else { format!(" ({})", marks.join(", ")) };
                let default = if o.default_str.is_empty() { String::new() } else { format!(" [default: {}]", o.default_str) };
                let help = o.help.lines().next().unwrap_or_default();
                write(out, format!("{}{marks}{default}\n    {help}", o.name))?;
            }
            Ok(())
        }
        "add" => {
            let [name, kind, settings @ ..] = words.as_slice() else { return Err(Failure::Usage("remote add: give a name and a type".into())) };
            let name = name_of(name);
            check_name(&name)?;
            let rc = session.start()?;
            if rc.remotes().map_err(failed)?.iter().any(|r| r.name == name) {
                return Err(Failure::Failed(format!("a connection named “{name}” already exists; change it with “cyberdog remote set”")));
            }
            let kind = provider(&rc, kind)?.prefix;
            let params = settings_of(settings, session)?;
            rc.create_remote(&name, &kind, params).map_err(failed)
        }
        "set" => {
            let [name, settings @ ..] = words.as_slice() else { return Err(Failure::Usage("remote set: give a name and KEY=VALUE settings".into())) };
            if settings.is_empty() {
                return Err(Failure::Usage("remote set: give KEY=VALUE settings".into()));
            }
            let name = name_of(name);
            let rc = session.start()?;
            known(&rc, &name)?;
            let params = settings_of(settings, session)?;
            rc.update_remote(&name, params).map_err(failed)
        }
        "show" => {
            let [name] = words.as_slice() else { return Err(Failure::Usage("remote show: one name".into())) };
            let name = name_of(name);
            let rc = session.start()?;
            known(&rc, &name)?;
            let config = rc.remote_config(&name).map_err(failed)?;
            let kind = config.get("type").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let secret: Vec<String> = provider(&rc, &kind).map(|p| p.options.iter().filter(|o| crate::secrets::is_secret(o)).map(|o| o.name.clone()).collect()).unwrap_or_default();
            write(out, format!("[{name}]\ntype = {kind}"))?;
            let mut keys: Vec<&String> = config.keys().filter(|k| k.as_str() != "type").collect();
            keys.sort();
            for k in keys {
                let value = match &config[k] {
                    serde_json::Value::String(s) => s.clone(),
                    v => v.to_string(),
                };
                let masked = secret.contains(k) || ["pass", "secret", "token"].iter().any(|w| k.contains(w));
                write(out, format!("{k} = {}", if masked && !value.is_empty() { "********".to_string() } else { value }))?;
            }
            Ok(())
        }
        "test" => {
            let [name] = words.as_slice() else { return Err(Failure::Usage("remote test: one name".into())) };
            let name = name_of(name);
            let rc = session.start()?;
            known(&rc, &name)?;
            let n = rc.list(&Location::new(format!("{name}:"), "")).map_err(|e| Failure::Failed(format!("{name}: {e}")))?.len();
            write(out, format!("{name}: opens, {}", crate::i18n::count(n as u64, "{n} item at the top", "{n} items at the top")))
        }
        "rm" | "remove" | "delete" => {
            if words.is_empty() {
                return Err(Failure::Usage("remote rm: give the connections to remove".into()));
            }
            let rc = session.start()?;
            for name in &words {
                let name = name_of(name);
                known(&rc, &name)?;
                rc.delete_remote(&name).map_err(failed)?;
                rc.forget_secrets(&name);
                // Its passwords in the keyring, as the app's Remove does, and Cyberdog's note of them.
                let path = session.state_path();
                if path.is_file() {
                    let mut state = skeleton_ui::core::Settings::<crate::State>::load(path);
                    if let Some(spec) = state.value.secrets.remove(&name) {
                        for k in &spec.keys {
                            crate::secrets::delete(&name, &k.key);
                        }
                        state.save().map_err(|e| Failure::Failed(format!("saving Cyberdog's settings: {e}")))?;
                    }
                }
            }
            Ok(())
        }
        other => Err(Failure::Usage(format!("remote: unknown command “{other}”"))),
    }
}

/// The kind of connection `kind` names, by its type (`sftp`) or its description, ignoring case.
fn provider(rc: &Rc, kind: &str) -> Result<cyberdog_rclone::Provider, Failure> {
    let all = rc.providers().map_err(|e| Failure::Failed(e.to_string()))?;
    let k = kind.to_lowercase();
    all.into_iter()
        .find(|p| p.prefix.to_lowercase() == k || p.name.to_lowercase() == k || p.description.to_lowercase() == k)
        .ok_or_else(|| Failure::Failed(format!("no connection type “{kind}”; see “cyberdog remote types”")))
}

fn known(rc: &Rc, name: &str) -> Result<(), Failure> {
    if rc.remotes().map_err(|e| Failure::Failed(e.to_string()))?.iter().any(|r| r.name == name) {
        Ok(())
    } else {
        Err(Failure::Failed(format!("no connection named “{name}”; see “cyberdog remote list”")))
    }
}

/// A name rclone takes for a connection: letters, digits and `_ - . + @` and spaces inside, not starting with `-`.
fn check_name(name: &str) -> Result<(), Failure> {
    let fine = !name.is_empty()
        && !name.starts_with(['-', ' '])
        && !name.ends_with(' ')
        && name.chars().all(|c| c.is_alphanumeric() || "_-.+@ ".contains(c));
    if fine { Ok(()) } else { Err(Failure::Usage(format!("“{name}” is not a name a connection can have"))) }
}

/// `KEY=VALUE` settings as rclone takes them; `KEY=-` reads the value from the input.
fn settings_of(args: &[&String], session: &mut Session) -> Result<serde_json::Map<String, serde_json::Value>, Failure> {
    let mut map = serde_json::Map::new();
    for a in args {
        let Some((key, value)) = a.split_once('=').filter(|(k, _)| !k.is_empty()) else {
            return Err(Failure::Usage(format!("“{a}” is not a KEY=VALUE setting")));
        };
        let value = if value == "-" { session.read_line(key)? } else { value.to_string() };
        map.insert(key.to_string(), serde_json::Value::String(value));
    }
    Ok(map)
}

/// The place an argument names: `remote:path` on a connection, else a path here (relative to the current folder).
/// A path that runs through an archive file is a place inside it; the archive itself is its contents when `open`
/// (for `ls`) or the argument ends with a slash.
pub fn place(arg: &str, open: bool) -> Location {
    let trailing = arg.len() > 1 && (arg.ends_with('/') || arg.ends_with('\\'));
    if let Some((name, rest)) = remote_of(arg) {
        let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        let at = |n: usize| Location::new(format!("{name}:"), parts[..n].join("/"));
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            if archive::kind_of(part).is_some() && (!last || trailing || open) {
                let inner = parts[i + 1..].join("/");
                let root = Location::archive_root(&at(i + 1));
                return if inner.is_empty() { root } else { root.join(&inner) };
            }
        }
        return at(parts.len());
    }
    let path = std::path::absolute(Path::new(arg)).unwrap_or_else(|_| Path::new(arg).to_path_buf());
    // `.` and `..` resolved, so a path names one place.
    let mut clean = std::path::PathBuf::new();
    for c in path.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                clean.pop();
            }
            c => clean.push(c),
        }
    }
    match archive::split_local(&clean) {
        Some((file, inner)) if !inner.is_empty() || trailing || open => {
            let root = Location::archive_root(&Location::local(&file));
            if inner.is_empty() { root } else { root.join(&inner) }
        }
        _ => Location::local(&clean),
    }
}

/// `remote:path` split into the remote's name and the path. A single letter before the colon is a Windows drive.
fn remote_of(arg: &str) -> Option<(&str, &str)> {
    let (name, rest) = arg.split_once(':')?;
    let drive = cfg!(windows) && name.len() == 1;
    (!name.is_empty() && !drive && !name.contains(['/', '\\'])).then_some((name, rest))
}

/// Whether `at` is a folder (`Some(true)`), a file (`Some(false)`) or not there (`None`).
fn kind(rc: Option<&Rc>, at: &Location) -> Result<Option<bool>, String> {
    if let Some(inner) = &at.inner {
        let file = at.archive_file();
        if kind(rc, &file)? != Some(false) {
            return Ok(None);
        }
        if inner.is_empty() {
            return Ok(Some(true));
        }
        let (path, k) = worker::archive_file(rc, at)?;
        return Ok(archive::items(&path, k)?.iter().find(|i| i.path == *inner).map(|i| i.is_dir));
    }
    if at.is_local() {
        return Ok(std::fs::metadata(worker::local_path(at)).ok().map(|m| m.is_dir()));
    }
    let rc = rc.ok_or("rclone is not running")?;
    let Some(parent) = at.parent().filter(|_| !at.path.is_empty()) else { return Ok(Some(true)) };
    let entries = rc.list(&parent).map_err(|e| e.to_string())?;
    Ok(entries.into_iter().find(|e| e.name == at.name()).map(|e| e.is_dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("cyberdog-cli-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn p(&self, rel: &str) -> String {
            self.0.join(rel).to_string_lossy().into_owned()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Runs `args`, giving what it wrote or how it failed.
    fn cmd(session: &mut Session, args: &[&str]) -> Result<String, Failure> {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        let mut out = Vec::new();
        execute(&args, &mut out, session).map(|()| String::from_utf8(out).unwrap())
    }

    fn ok(session: &mut Session, args: &[&str]) -> String {
        cmd(session, args).unwrap_or_else(|e| panic!("{args:?}: {e:?}"))
    }

    #[test]
    fn progress_lines() {
        use std::time::Duration;
        let p = |done, total, speed| worker::Progress { done, total, speed };
        let mb = 1024 * 1024;
        assert_eq!(line("a.iso", p(0, None, None), Duration::from_secs(3), 0), "⠋ a.iso  0:03");
        assert_eq!(line("a.iso", p(25 * mb, Some(100 * mb), Some(5.0 * mb as f64)), Duration::from_secs(5), 1), "⠙ a.iso  25 MB / 100 MB  25%  5.0 MB/s  0:15 left");
        // No speed from the copier: measured from the bytes and the time.
        assert_eq!(line("x", p(10 * mb, None, None), Duration::from_secs(2), 0), "⠋ x  10 MB  5.0 MB/s  0:02");
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 4), "abc");
    }

    #[test]
    fn reads_places() {
        let l = place("box:photos/2024", false);
        assert_eq!((l.fs.as_str(), l.path.as_str(), l.inner.as_deref()), ("box:", "photos/2024", None));
        let l = place("box:backup.7z/docs/a.txt", false);
        assert_eq!((l.path.as_str(), l.inner.as_deref()), ("backup.7z", Some("docs/a.txt")));
        // The archive file itself, its contents with a slash, and opened by ls.
        assert_eq!(place("box:a.zip", false).inner, None);
        assert_eq!(place("box:a.zip/", false).inner.as_deref(), Some(""));
        assert_eq!(place("box:a.zip", true).inner.as_deref(), Some(""));
        assert_eq!(place("box:", false).path, "");
        let s = Scratch::new("places");
        zip::ZipWriter::new(std::fs::File::create(s.0.join("a.zip")).unwrap()).finish().unwrap();
        assert_eq!(place(&s.p("a.zip/x/y"), false).inner.as_deref(), Some("x/y"));
        assert_eq!(place(&s.p("a.zip"), false).inner, None);
        assert_eq!(place(&s.p("sub/../a.zip/"), false).inner.as_deref(), Some(""));
        assert!(place("relative/file.txt", false).is_local());
    }

    /// Every command on this computer and in archives, without rclone.
    #[test]
    fn local_and_archive_commands() {
        let s = Scratch::new("local");
        let mut se = Session::default();
        ok(&mut se, &["mkdir", &s.p("src/docs/deep")]);
        std::fs::write(s.0.join("src/a.txt"), "hello").unwrap();
        std::fs::write(s.0.join("src/.hidden"), "").unwrap();
        std::fs::write(s.0.join("src/docs/deep/b.txt"), "bb").unwrap();
        assert_eq!(ok(&mut se, &["ls", &s.p("src")]), "docs/\na.txt\n");
        assert_eq!(ok(&mut se, &["ls", "-a", &s.p("src")]), "docs/\n.hidden\na.txt\n");
        let long = ok(&mut se, &["ls", "-l", &s.p("src")]);
        assert!(long.contains("folder") && long.contains("5 B") && long.contains("a.txt"), "{long}");
        assert_eq!(ok(&mut se, &["cat", &s.p("src/a.txt")]), "hello");

        // Copy to a new name, into a folder, several at once; move; delete.
        ok(&mut se, &["cp", &s.p("src/a.txt"), &s.p("copy.txt")]);
        ok(&mut se, &["mkdir", &s.p("dst")]);
        ok(&mut se, &["cp", &s.p("src/a.txt"), &s.p("src/docs"), &s.p("dst")]);
        assert_eq!(ok(&mut se, &["ls", &s.p("dst")]), "docs/\na.txt\n");
        assert_eq!(std::fs::read_to_string(s.0.join("dst/docs/deep/b.txt")).unwrap(), "bb");
        ok(&mut se, &["mv", &s.p("copy.txt"), &s.p("dst/")]);
        assert!(!s.0.join("copy.txt").exists() && s.0.join("dst/copy.txt").is_file());
        ok(&mut se, &["rm", &s.p("dst/docs"), &s.p("dst/copy.txt")]);
        assert_eq!(ok(&mut se, &["ls", &s.p("dst")]), "a.txt\n");

        // Into an archive and out again: an archive is a folder to every command.
        let zip = s.0.join("pack.zip");
        zip::ZipWriter::new(std::fs::File::create(&zip).unwrap()).finish().unwrap();
        ok(&mut se, &["cp", &s.p("src/docs"), &s.p("src/a.txt"), &s.p("pack.zip/")]);
        assert_eq!(ok(&mut se, &["ls", &s.p("pack.zip")]), "docs/\na.txt\n");
        assert_eq!(ok(&mut se, &["cat", &s.p("pack.zip/docs/deep/b.txt")]), "bb");
        ok(&mut se, &["mkdir", &s.p("pack.zip/new")]);
        ok(&mut se, &["mv", &s.p("pack.zip/a.txt"), &s.p("pack.zip/new/")]);
        assert_eq!(ok(&mut se, &["ls", &s.p("pack.zip/new")]), "a.txt\n");
        ok(&mut se, &["cp", &s.p("pack.zip/new/a.txt"), &s.p("out.txt")]);
        assert_eq!(std::fs::read_to_string(s.0.join("out.txt")).unwrap(), "hello");
        ok(&mut se, &["rm", &s.p("pack.zip/new")]);
        assert_eq!(ok(&mut se, &["ls", &s.p("pack.zip/")]), "docs/\n");

        // Extract beside the archive, and to a place given; from one archive into another.
        ok(&mut se, &["extract", &s.p("pack.zip")]);
        assert!(s.0.join("pack/docs/deep/b.txt").is_file());
        ok(&mut se, &["extract", &s.p("pack.zip"), &s.p("elsewhere")]);
        assert!(s.0.join("elsewhere/docs/deep/b.txt").is_file());
        let tar = s.0.join("t.tar");
        tar::Builder::new(std::fs::File::create(&tar).unwrap()).into_inner().unwrap();
        ok(&mut se, &["cp", &s.p("pack.zip/docs"), &s.p("t.tar/")]);
        assert_eq!(ok(&mut se, &["ls", &s.p("t.tar/docs/deep")]), "b.txt\n");
        // The archive itself, without a slash, is a file like any other.
        ok(&mut se, &["cp", &s.p("t.tar"), &s.p("t2.tar")]);
        ok(&mut se, &["rm", &s.p("t.tar")]);
        assert!(!tar.exists());
        assert_eq!(ok(&mut se, &["ls", &s.p("t2.tar")]), "docs/\n");
    }

    #[test]
    fn mistakes_and_failures() {
        let s = Scratch::new("fail");
        let mut se = Session::default();
        assert!(matches!(cmd(&mut se, &[]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["frobnicate"]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["ls", "-z"]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["cp", &s.p("x")]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["cp", &s.p("nothing"), &s.p("y")]), Err(Failure::Failed(e)) if e.contains("no such")));
        assert!(matches!(cmd(&mut se, &["ls", &s.p("nothing")]), Err(Failure::Failed(_))));
        assert!(matches!(cmd(&mut se, &["cat", &s.0.to_string_lossy()]), Err(Failure::Failed(e)) if e.contains("not a file")));
        assert!(matches!(cmd(&mut se, &["extract", &s.p("nope.txt")]), Err(Failure::Failed(e)) if e.contains("not an archive")));
        assert!(ok(&mut se, &["help"]).contains("Usage: cyberdog"));
    }

    /// Managing connections through a real rclone with an empty config (skipped without one).
    #[test]
    fn connection_management() {
        let Some(bin) = cyberdog_rclone::find_rclone() else {
            eprintln!("rclone not installed: skipped");
            return;
        };
        let s = Scratch::new("manage");
        std::fs::create_dir_all(s.0.join("disk/a")).unwrap();
        let conf = s.0.join("rclone.conf");
        std::fs::write(&conf, "").unwrap();
        let d = Daemon::start(&bin, Some(&conf)).unwrap();
        let mut se = Session {
            given: Some(d.rc().clone()),
            input: Some(Box::new(std::io::Cursor::new("s3cret\n"))),
            state_file: Some(s.0.join("state.toml")),
            ..Session::default()
        };
        assert_eq!(ok(&mut se, &["remote", "list"]), "");
        let types = ok(&mut se, &["remote", "types", "ftp"]);
        assert!(types.lines().any(|l| l.starts_with("ftp ")), "{types}");
        assert!(!types.contains("alias"), "{types}");
        let options = ok(&mut se, &["remote", "options", "FTP"]);
        assert!(options.contains("host (required)") && options.contains("pass (secret)"), "{options}");
        assert!(!options.contains("advanced"));
        assert!(ok(&mut se, &["remote", "options", "ftp", "-a"]).contains("(advanced"));

        // Add, with the password from standard input; it is kept obscured and shown masked.
        ok(&mut se, &["remote", "add", "box", "alias", &format!("remote={}", s.p("disk"))]);
        ok(&mut se, &["remote", "add", "files:", "ftp", "host=ftp.example.com", "user=me", "pass=-"]);
        assert_eq!(ok(&mut se, &["remotes"]), "box:\talias\nfiles:\tftp\n");
        let shown = ok(&mut se, &["remote", "show", "files"]);
        assert!(shown.contains("type = ftp") && shown.contains("host = ftp.example.com") && shown.contains("pass = ********"), "{shown}");
        let stored = std::fs::read_to_string(&conf).unwrap();
        assert!(stored.contains("pass = ") && !stored.contains("s3cret"), "{stored}");
        // Change a setting; test and use the connection.
        ok(&mut se, &["remote", "set", "files", "port=2121"]);
        assert!(ok(&mut se, &["remote", "show", "files:"]).contains("port = 2121"));
        assert_eq!(ok(&mut se, &["remote", "test", "box"]), "box: opens, 1 item at the top\n");
        assert_eq!(ok(&mut se, &["ls", "box:"]), "a/\n");
        let df = ok(&mut se, &["df", "box:"]);
        assert!(df.starts_with("total ") && df.contains("free "), "{df}");

        // Mistakes.
        assert!(matches!(cmd(&mut se, &["remote", "add", "box", "alias", "remote=/x"]), Err(Failure::Failed(e)) if e.contains("already exists")));
        assert!(matches!(cmd(&mut se, &["remote", "add", "new", "no-such-type"]), Err(Failure::Failed(e)) if e.contains("no connection type")));
        assert!(matches!(cmd(&mut se, &["remote", "add", "-bad", "alias"]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["remote", "add", "bad/name", "alias"]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["remote", "set", "box", "novalue"]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["remote", "show", "ghost"]), Err(Failure::Failed(e)) if e.contains("no connection named")));
        assert!(matches!(cmd(&mut se, &["remote", "add", "x", "ftp", "pass=-"]), Err(Failure::Failed(e)) if e.contains("standard input")));
        assert!(matches!(cmd(&mut se, &["remote", "frob"]), Err(Failure::Usage(_))));
        assert!(matches!(cmd(&mut se, &["df", "/tmp"]), Err(Failure::Usage(_))));

        ok(&mut se, &["remote", "rm", "box", "files:"]);
        assert_eq!(ok(&mut se, &["remote", "list"]), "");
    }

    /// A sync through a real rclone (skipped without one): the dry run lists the changes and changes nothing, the
    /// sync makes the destination the same, a second dry run finds nothing to do.
    #[test]
    fn sync_with_dry_run() {
        let Some(bin) = cyberdog_rclone::find_rclone() else {
            eprintln!("rclone not installed: skipped");
            return;
        };
        let s = Scratch::new("sync");
        for (path, text) in [("a/same.txt", "same"), ("a/new.txt", "new"), ("a/sub/changed.txt", "v2"), ("b/same.txt", "same"), ("b/sub/changed.txt", "version1"), ("b/old/extra.txt", "gone")] {
            std::fs::create_dir_all(s.0.join(path).parent().unwrap()).unwrap();
            std::fs::write(s.0.join(path), text).unwrap();
        }
        let conf = s.0.join("rclone.conf");
        std::fs::write(&conf, "").unwrap();
        let d = Daemon::start(&bin, Some(&conf)).unwrap();
        d.rc().create_remote("box", "alias", serde_json::json!({ "remote": s.p("") }).as_object().unwrap().clone()).unwrap();
        let mut se = Session { given: Some(d.rc().clone()), ..Session::default() };
        let dry = ok(&mut se, &["sync", "--dry-run", &s.p("a"), "box:b"]);
        assert_eq!(dry, "+ new.txt\n- old/extra.txt\n* sub/changed.txt\n1 to copy, 1 to replace, 1 to delete, 1 unchanged\n");
        assert!(s.0.join("b/old/extra.txt").is_file(), "a dry run changes nothing");
        assert_eq!(ok(&mut se, &["sync", &s.p("a"), "box:b"]), "");
        assert_eq!(std::fs::read_to_string(s.0.join("b/sub/changed.txt")).unwrap(), "v2");
        assert!(s.0.join("b/new.txt").is_file() && !s.0.join("b/old/extra.txt").exists());
        assert_eq!(ok(&mut se, &["sync", "-n", &s.p("a"), &s.p("b")]), "0 to copy, 0 to replace, 0 to delete, 3 unchanged\n");
        // Into a folder not there yet: everything to copy.
        assert!(ok(&mut se, &["sync", "-n", &s.p("a"), &s.p("fresh")]).ends_with("3 to copy, 0 to replace, 0 to delete, 0 unchanged\n"));
        // Refused before anything runs.
        assert!(matches!(cmd(&mut se, &["sync", &s.p("a"), &s.p("a/sub")]), Err(Failure::Failed(e)) if e.contains("inside")));
        assert!(matches!(cmd(&mut se, &["sync", &s.p("a"), &s.p("a")]), Err(Failure::Failed(e)) if e.contains("same folder")));
        assert!(matches!(cmd(&mut se, &["sync", &s.p("nothing"), &s.p("b")]), Err(Failure::Failed(e)) if e.contains("no such folder")));
        assert!(matches!(cmd(&mut se, &["sync", &s.p("a")]), Err(Failure::Usage(_))));
    }

    /// Connections through a real rclone (skipped without one): listing, copying both ways, an archive on a
    /// connection, and the list of connections.
    #[test]
    fn connection_commands() {
        let Some(bin) = cyberdog_rclone::find_rclone() else {
            eprintln!("rclone not installed: skipped");
            return;
        };
        let s = Scratch::new("remote");
        std::fs::create_dir_all(s.0.join("disk/dir")).unwrap();
        std::fs::write(s.0.join("disk/dir/r.txt"), "remote").unwrap();
        std::fs::write(s.0.join("here.txt"), "here").unwrap();
        let conf = s.0.join("rclone.conf");
        std::fs::write(&conf, "").unwrap();
        let d = Daemon::start(&bin, Some(&conf)).unwrap();
        d.rc().create_remote("box", "alias", serde_json::json!({ "remote": s.p("disk") }).as_object().unwrap().clone()).unwrap();
        let mut se = Session { given: Some(d.rc().clone()), ..Session::default() };
        assert_eq!(ok(&mut se, &["remotes"]), "box:\talias\n");
        assert_eq!(ok(&mut se, &["ls", "box:"]), "dir/\n");
        assert_eq!(ok(&mut se, &["cat", "box:dir/r.txt"]), "remote");
        ok(&mut se, &["cp", &s.p("here.txt"), "box:dir/"]);
        ok(&mut se, &["mv", "box:dir/r.txt", &s.p("back.txt")]);
        assert_eq!(std::fs::read_to_string(s.0.join("back.txt")).unwrap(), "remote");
        assert_eq!(ok(&mut se, &["ls", "box:dir"]), "here.txt\n");
        ok(&mut se, &["mkdir", "box:made"]);
        ok(&mut se, &["mv", "box:dir", "box:made/"]);
        assert_eq!(ok(&mut se, &["ls", "box:"]), "made/\n");
        assert_eq!(ok(&mut se, &["ls", "box:made/dir"]), "here.txt\n");
        // An archive on the connection: written into, read, extracted.
        zip::ZipWriter::new(std::fs::File::create(s.0.join("disk/z.zip")).unwrap()).finish().unwrap();
        ok(&mut se, &["cp", &s.p("here.txt"), "box:z.zip/"]);
        assert_eq!(ok(&mut se, &["ls", "box:z.zip"]), "here.txt\n");
        assert_eq!(ok(&mut se, &["cat", "box:z.zip/here.txt"]), "here");
        ok(&mut se, &["extract", "box:z.zip"]);
        assert_eq!(std::fs::read_to_string(s.0.join("disk/z/here.txt")).unwrap(), "here");
        ok(&mut se, &["rm", "box:made", "box:z.zip", "box:z"]);
        assert_eq!(ok(&mut se, &["ls", "box:"]), "");
    }
}
