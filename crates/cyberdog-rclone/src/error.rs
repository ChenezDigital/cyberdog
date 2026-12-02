use std::fmt;

#[derive(Debug, Clone)]
pub enum Error {
    /// No rclone executable was found.
    NotInstalled,
    /// rclone could not be started or stopped answering.
    Daemon(String),
    /// The HTTP request failed (connection, timeout).
    Transport(String),
    /// rclone answered with an error.
    Rclone { status: u16, message: String },
    /// rclone's answer did not have the expected shape.
    Decode(String),
    /// Getting rclone failed: download, checksum, unpacking or winget.
    Install(String),
    /// Signing in to a service (Filen) failed: the text says why.
    Login(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotInstalled => write!(f, "rclone is not installed (install it from https://rclone.org/downloads/ or your package manager)"),
            Error::Daemon(m) => write!(f, "rclone daemon: {m}"),
            Error::Transport(m) => write!(f, "cannot reach rclone: {m}"),
            Error::Rclone { message, .. } => write!(f, "{message}"),
            Error::Decode(m) => write!(f, "unexpected answer from rclone: {m}"),
            Error::Install(m) => write!(f, "{m}"),
            Error::Login(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}
