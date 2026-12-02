//! Connection passwords kept out of rclone.conf: in the system keyring, or in memory for this session only.
//!
//! Each saved secret is one keyring entry, service `cyberdog`, account `<remote>/<option>`.

use serde::{Deserialize, Serialize};

const SERVICE: &str = "cyberdog";

/// Which settings of a remote live outside rclone.conf, remembered in Cyberdog's state.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SecretSpec {
    pub keys: Vec<SecretKey>,
    /// Saved in the system keyring; otherwise asked once per session.
    pub keyring: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SecretKey {
    pub key: String,
    /// rclone reads it obscured.
    pub password: bool,
}

impl SecretSpec {
    pub fn of(secrets: &[cyberdog_rclone::Secret], keyring: bool) -> Self {
        Self { keys: secrets.iter().map(|s| SecretKey { key: s.key.clone(), password: s.password }).collect(), keyring }
    }

    /// The saved values, when every one is in the keyring.
    pub fn load(&self, remote: &str) -> Option<Vec<cyberdog_rclone::Secret>> {
        self.keys.iter().map(|k| Some(cyberdog_rclone::Secret { key: k.key.clone(), value: load(remote, &k.key)?, password: k.password })).collect()
    }
}

/// Saves `secrets` of `remote` in the keyring.
pub fn save_all(remote: &str, secrets: &[cyberdog_rclone::Secret]) -> Result<(), String> {
    secrets.iter().try_for_each(|s| save(remote, &s.key, &s.value))
}

fn entry(remote: &str, key: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &format!("{remote}/{key}")).map_err(|e| e.to_string())
}

pub fn save(remote: &str, key: &str, value: &str) -> Result<(), String> {
    entry(remote, key)?.set_password(value).map_err(|e| format!("system keyring: {e}"))
}

/// The saved value, `None` when there is none (or the keyring is unavailable).
pub fn load(remote: &str, key: &str) -> Option<String> {
    entry(remote, key).ok()?.get_password().ok()
}

pub fn delete(remote: &str, key: &str) {
    if let Ok(e) = entry(remote, key) {
        let _ = e.inner.delete_credential();
    }
}

/// Options rclone treats as secrets though it does not obscure them; with the `IsPassword` ones, these are the
/// settings kept out of rclone.conf.
const SECRET_OPTIONS: &[&str] =
    &["key", "secret_access_key", "client_secret", "bearer_token", "application_credential_secret", "auth_token", "connection_string", "sas_url", "session_token"];

pub fn is_secret(o: &cyberdog_rclone::ProviderOption) -> bool {
    o.is_password || SECRET_OPTIONS.contains(&o.name.as_str())
}
