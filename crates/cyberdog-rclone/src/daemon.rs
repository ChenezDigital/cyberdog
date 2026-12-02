use crate::{Error, Rc};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Where rclone is: `$CYBERDOG_RCLONE`, then beside the app's own executable (a bundled copy), then `PATH`, then the
/// usual install places.
pub fn find_rclone() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CYBERDOG_RCLONE").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    let exe = if cfg!(windows) { "rclone.exe" } else { "rclone" };
    let beside_app = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_owned));
    let path = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    beside_app.into_iter().chain(path).chain(install_dirs()).map(|d| d.join(exe)).find(|p| p.is_file())
}

/// Where package managers put rclone when `PATH` does not have it (a GUI started before the install, say).
fn install_dirs() -> Vec<PathBuf> {
    let env = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let mut dirs = Vec::new();
    if cfg!(windows) {
        // winget's command links, Scoop's shims, Chocolatey's bin and a manual install under Program Files.
        dirs.extend(env("LOCALAPPDATA").map(|d| d.join(r"Microsoft\WinGet\Links")));
        dirs.extend(env("USERPROFILE").map(|d| d.join(r"scoop\shims")));
        dirs.extend(env("ProgramData").map(|d| d.join(r"chocolatey\bin")));
        dirs.extend(env("ProgramFiles").map(|d| d.join("rclone")));
    } else {
        if let Some(home) = env("HOME") {
            dirs.push(home.join(".local/bin"));
            dirs.push(home.join("bin"));
        }
        dirs.extend(["/usr/local/bin", "/usr/bin", "/opt/homebrew/bin"].map(PathBuf::from));
    }
    dirs
}

/// A private `rclone rcd` for this app: localhost only, random port and password. Stopped on drop.
pub struct Daemon {
    child: Child,
    rc: Rc,
    binary: PathBuf,
    version: String,
}

impl Daemon {
    /// Starts rclone and waits until it answers. `config` picks the rclone config file; `None` uses rclone's
    /// own default (`~/.config/rclone/rclone.conf`), so remotes made with `rclone config` show up.
    pub fn start(binary: &Path, config: Option<&Path>) -> Result<Self, Error> {
        let port = free_port().map_err(|e| Error::Daemon(format!("no free port: {e}")))?;
        let pass = secret();
        let addr = format!("127.0.0.1:{port}");
        let mut cmd = Command::new(binary);
        cmd.args(["rcd", "--rc-addr", &addr, "--rc-user", "cyberdog", "--rc-pass", &pass])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(c) = config {
            cmd.arg("--config").arg(c);
        }
        // rclone is a console program: without this, Windows opens a console window for it when the app has none.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| Error::Daemon(format!("cannot run {}: {e}", binary.display())))?;
        let rc = Rc::new(format!("http://{addr}"), Some(("cyberdog", &pass)));
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            match rc.version() {
                Ok(version) => {
                    log::info!("rclone {version} listening on {addr}");
                    return Ok(Self { child, rc, binary: binary.to_owned(), version });
                }
                Err(e) => {
                    if let Ok(Some(status)) = child.try_wait() {
                        return Err(Error::Daemon(format!("rclone exited at start ({status})")));
                    }
                    if Instant::now() > deadline {
                        let _ = child.kill();
                        return Err(Error::Daemon(format!("rclone did not answer: {e}")));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    /// Finds rclone and starts it.
    pub fn start_found(config: Option<&Path>) -> Result<Self, Error> {
        Self::start(&find_rclone().ok_or(Error::NotInstalled)?, config)
    }

    pub fn rc(&self) -> &Rc {
        &self.rc
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn binary(&self) -> &Path {
        &self.binary
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.rc.quit();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn free_port() -> std::io::Result<u16> {
    Ok(std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

/// A password nobody else on the machine can guess: hashed from the OS-seeded hasher keys, the time and the pid.
fn secret() -> String {
    use std::hash::{BuildHasher, Hasher};
    (0..4)
        .map(|i| {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            h.write_u32(std::process::id());
            h.write_u8(i);
            format!("{:016x}", h.finish())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::find_rclone;

    // A copy shipped beside the executable wins over one on PATH. (The test binary stands in for the app.)
    #[test]
    fn finds_a_bundled_copy_beside_the_executable() {
        if std::env::var_os("CYBERDOG_RCLONE").is_some() {
            return;
        }
        let dir = std::env::current_exe().unwrap().parent().unwrap().to_owned();
        let bundled = dir.join(if cfg!(windows) { "rclone.exe" } else { "rclone" });
        if bundled.exists() {
            return;
        }
        std::fs::write(&bundled, b"").unwrap();
        let found = find_rclone();
        std::fs::remove_file(&bundled).unwrap();
        assert_eq!(found, Some(bundled));
    }
}
