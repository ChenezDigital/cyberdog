//! Signing in through the web browser, for back ends that use OAuth (Box, Google Drive, OneDrive, Dropbox, pCloud…).
//!
//! rclone's non-interactive `config/create` stops at "use a web browser to authenticate?" and leaves the remote
//! without a token, so every listing of it fails. `rclone authorize <backend>` does the browser step: it opens the
//! service's sign-in page, waits on a local port for the answer, and prints the token between
//! `Paste the following into your remote machine --->` and `<---End paste`. The token then goes to `config/create`.

use crate::Error;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long the sign-in in the browser may take.
pub const SIGN_IN_TIME: Duration = Duration::from_secs(300);

/// Opens the sign-in page of `backend` in the browser through rclone at `binary`, waits for it to be finished (at
/// most `limit`) and returns the token rclone printed: JSON, for the remote's `token` setting.
pub fn authorize(binary: &Path, backend: &str, limit: Duration) -> Result<String, Error> {
    let mut cmd = Command::new(binary);
    cmd.args(["authorize", backend]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| Error::Login(format!("cannot run rclone authorize: {e}")))?;
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut text);
            }
            text
        })
    };
    let out = read(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = read(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() > limit => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Login("The sign-in in the browser was not finished in time. Press Connect to try again.".into()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(Error::Login(format!("rclone authorize: {e}"))),
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    match token_from(&out).or_else(|| token_from(&err)) {
        Some(token) => Ok(token),
        None => {
            let last = err.lines().chain(out.lines()).map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("no token");
            Err(Error::Login(format!("The browser sign-in did not finish ({status}): {last}")))
        }
    }
}

/// The token in `rclone authorize`'s output: the JSON between its paste markers.
fn token_from(output: &str) -> Option<String> {
    let after = output.split_once("--->")?.1;
    let token = after.split_once("<---End paste")?.0.trim();
    (token.starts_with('{') && token.ends_with('}')).then(|| token.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_between_the_markers() {
        let out = "\nPaste the following into your remote machine --->\n{\"access_token\":\"a\",\"token_type\":\"bearer\",\"expiry\":\"2026-11-30T10:00:00Z\"}\n<---End paste\n";
        assert_eq!(token_from(out).as_deref(), Some(r#"{"access_token":"a","token_type":"bearer","expiry":"2026-11-30T10:00:00Z"}"#));
        assert_eq!(token_from("Waiting for code...\n"), None);
        assert_eq!(token_from("--->\nnot json\n<---End paste"), None);
    }
}
