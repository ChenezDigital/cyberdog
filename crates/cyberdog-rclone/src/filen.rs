//! Signing in to Filen, for the API key its rclone back end needs.
//!
//! rclone's `filen` back end takes the account's email, password and an API key. The key comes from the v3 login:
//! `POST /v3/auth/info` gives the account's auth version and salt, the password is turned into the login password
//! the way that version says, and `POST /v3/login` answers with the key. The password itself never leaves this
//! computer, and the master keys derived beside the login password are not kept: rclone derives them again.
//!
//! Auth version 3 is Argon2id (3 passes, 64 MiB, 4 lanes, 64 bytes) over the password with the hex-decoded salt; the
//! second half of its hex is the login password. Version 2 is PBKDF2-HMAC-SHA512 (200 000 rounds, 64 bytes) with the
//! salt as text; the login password is the SHA-512 hex of its hex's second half. Version 1 accounts (from before
//! 2021) are not supported. As in Filen's own SDKs (filen-sdk-ts, filen-sdk-go).

use crate::Error;
use serde_json::{Value, json};
use sha2::{Digest, Sha512};

/// Filen's API gateway.
pub const GATEWAY: &str = "https://gateway.filen.io";

/// What `twoFactorCode` holds when the account has no two-factor authentication.
const NO_TWO_FACTOR: &str = "XXXXXX";

/// Signs in to Filen with `email` and `password` (and the two-factor code when the account has one) and returns the
/// API key. A wrong password, a missing or wrong two-factor code and network trouble are errors whose text says
/// which, for the New Connection dialog to show.
pub fn api_key(email: &str, password: &str, two_factor: Option<&str>) -> Result<String, Error> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let email = email.trim();
    let info = call(&agent, "/v3/auth/info", json!({ "email": email }))?;
    let version = info.get("authVersion").and_then(Value::as_u64).ok_or_else(|| Error::Login("Filen sent no auth version".into()))?;
    let salt = info.get("salt").and_then(Value::as_str).unwrap_or_default();
    let login_password = login_password(version, password, salt)?;
    let code = two_factor.map(str::trim).filter(|c| !c.is_empty()).unwrap_or(NO_TWO_FACTOR);
    let body = json!({ "email": email, "password": login_password, "twoFactorCode": code, "authVersion": version });
    let data = call(&agent, "/v3/login", body).map_err(|e| match e {
        Error::Login(m) if asks_two_factor(&m) && code == NO_TWO_FACTOR => {
            Error::Login("Filen asks for your two-factor code: enter it in “2FA code” and press Connect again.".into())
        }
        other => other,
    })?;
    data.get("apiKey").and_then(Value::as_str).filter(|k| !k.is_empty()).map(str::to_owned).ok_or_else(|| Error::Login("Filen sent no API key".into()))
}

/// The login password for an account of `version` with `salt`: hex, as `/v3/login` takes it.
pub fn login_password(version: u64, password: &str, salt: &str) -> Result<String, Error> {
    match version {
        3 => {
            let salt = hex_decode(salt).ok_or_else(|| Error::Login("Filen sent a salt that is not hex".into()))?;
            let params = argon2::Params::new(65_536, 3, 4, Some(64)).map_err(|e| Error::Login(format!("Argon2: {e}")))?;
            let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
            let mut out = [0u8; 64];
            argon.hash_password_into(password.as_bytes(), &salt, &mut out).map_err(|e| Error::Login(format!("Argon2: {e}")))?;
            Ok(hex(&out[32..]))
        }
        2 => {
            let mut out = [0u8; 64];
            pbkdf2::pbkdf2_hmac::<Sha512>(password.as_bytes(), salt.as_bytes(), 200_000, &mut out);
            let second = &hex(&out)[64..];
            Ok(hex(&Sha512::digest(second.as_bytes())))
        }
        1 => Err(Error::Login("This Filen account still signs in the 2020 way: sign in once at filen.io to update it, then try again.".into())),
        v => Err(Error::Login(format!("Filen uses a sign-in this app does not know (auth version {v})"))),
    }
}

/// Posts `body` to the gateway's `path` and returns the answer's `data`; Filen's `status: false` is an error with
/// its message and code.
fn call(agent: &ureq::Agent, path: &str, body: Value) -> Result<Value, Error> {
    let url = format!("{GATEWAY}{path}");
    let mut resp = agent
        .post(&url)
        .header("Accept", "application/json")
        .header("Checksum", hex(&Sha512::digest(body.to_string().as_bytes())))
        .send_json(&body)
        .map_err(|e| Error::Login(format!("cannot reach Filen: {e}")))?;
    let http = resp.status().as_u16();
    let answer: Value = resp.body_mut().read_json().map_err(|e| Error::Login(format!("unexpected answer from Filen ({http}): {e}")))?;
    if answer.get("status").and_then(Value::as_bool) == Some(true) {
        return Ok(answer.get("data").cloned().unwrap_or(Value::Null));
    }
    let message = answer.get("message").and_then(Value::as_str).unwrap_or("the request failed");
    let code = answer.get("code").and_then(Value::as_str).unwrap_or("");
    Err(Error::Login(if code.is_empty() { format!("Filen: {message}") } else { format!("Filen: {message} ({code})") }))
}

/// Whether Filen's refusal is about the two-factor code.
fn asks_two_factor(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("2fa") || m.contains("two factor") || m.contains("two-factor") || m.contains("twofactor")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Expected values from independent implementations: Python's hashlib.pbkdf2_hmac and Node's crypto.argon2Sync,
    // with the parameters above.

    #[test]
    fn auth_version_2_is_pbkdf2_then_sha512() {
        let got = login_password(2, "correct horse", "saltsaltsaltsaltsaltsalt").unwrap();
        assert_eq!(
            got,
            "e64107f2331fb64dbd64450a1ce8988bb14bc914f53f2e1e5bdaef518864aac85fffe3e94136f65a07e9a6bf57a0a9da05f0c80e4f45eb12bf0bc30e702348d4"
        );
    }

    #[test]
    fn auth_version_3_is_argon2id() {
        let salt = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        assert_eq!(login_password(3, "correct horse", salt).unwrap(), "88ef216d3ef119d024d5c9d98f0537f12f91ea0be9baa29d7b22cd4ab1cc6d74");
        assert!(login_password(3, "correct horse", "not hex").is_err());
    }

    #[test]
    fn old_and_unknown_versions_are_refused() {
        assert!(matches!(login_password(1, "pw", "salt"), Err(Error::Login(_))));
        assert!(matches!(login_password(9, "pw", "salt"), Err(Error::Login(_))));
    }

    #[test]
    fn two_factor_refusals() {
        assert!(asks_two_factor("Filen: Please enter your 2FA code (enter_2fa)"));
        assert!(asks_two_factor("Filen: Two Factor Authentication is required"));
        assert!(!asks_two_factor("Filen: Invalid email or password (email_or_password_wrong)"));
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(hex(&[0, 15, 255]), "000fff");
        assert_eq!(hex_decode("000fff"), Some(vec![0, 15, 255]));
        assert_eq!(hex_decode("0g"), None);
        assert_eq!(hex_decode("abc"), None);
    }
}
