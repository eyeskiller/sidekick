//! Secrets live in Windows Credential Manager on Windows, macOS Keychain on macOS,
//! and in the Secret Service (GNOME Keyring, KWallet) on Linux, via `keyring`,
//! never on disk in plain text and never in the WebView.

use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

use keyring::Entry;

use crate::error::AppResult;

fn service() -> &'static str {
    crate::channel::keyring_service(crate::channel::nightly())
}

const CLIENT_ID: &str = "kick.client_id";
const CLIENT_SECRET: &str = "kick.client_secret";
const REFRESH_TOKEN: &str = "kick.refresh_token";
/// kick.com website session (see web_session.rs). Full account access.
const WEB_SESSION: &str = "kick.web_session";
const TWITCH_REFRESH_TOKEN: &str = "twitch.refresh_token";

/// In-memory cache over the OS keyring so hot API calls don't block Tokio worker threads
/// on Windows Credential Manager / Linux Secret Service IPC on every request.
static CACHE: LazyLock<RwLock<HashMap<&'static str, Option<String>>>> = LazyLock::new(|| RwLock::new(HashMap::new()));

pub struct AppCredentials {
    pub client_id: String,
    /// `None`: token requests go through the proxy, which holds the secret (release builds).
    pub client_secret: Option<String>,
}

fn read_keyring(key: &str) -> AppResult<Option<String>> {
    match Entry::new(service(), key)?.get_password() {
        Ok(value) => Ok(Some(value)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Refresh tokens rotate on every use and another instance (DEV next to release) shares the keyring: always read them fresh.
fn cacheable(key: &str) -> bool {
    key != REFRESH_TOKEN && key != TWITCH_REFRESH_TOKEN
}

fn read(key: &'static str) -> AppResult<Option<String>> {
    if !cacheable(key) {
        return read_keyring(key);
    }
    if let Ok(cache) = CACHE.read() {
        if let Some(cached) = cache.get(key) {
            return Ok(cached.clone());
        }
    }
    let value = read_keyring(key)?;
    if let Ok(mut cache) = CACHE.write() {
        cache.insert(key, value.clone());
    }
    Ok(value)
}

fn write(key: &'static str, value: &str) -> AppResult<()> {
    Entry::new(service(), key)?.set_password(value)?;
    if let Ok(mut cache) = CACHE.write() {
        cache.insert(key, Some(value.to_owned()));
    }
    Ok(())
}

fn delete(key: &'static str) -> AppResult<()> {
    match Entry::new(service(), key)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {
            if let Ok(mut cache) = CACHE.write() {
                cache.insert(key, None);
            }
            Ok(())
        }
        Err(error) => Err(error.into()),
    }
}

/// The Kick developer app baked into this build (see build.rs), if any. The client ID is public.
/// The secret is only baked in for local builds without a proxy; releases leave it out.
pub fn builtin_credentials() -> Option<AppCredentials> {
    let client_id = option_env!("KICK_CLIENT_ID").filter(|v| !v.is_empty())?;
    let client_secret = option_env!("KICK_CLIENT_SECRET").filter(|v| !v.is_empty()).map(str::to_owned);
    Some(AppCredentials { client_id: client_id.to_owned(), client_secret })
}

/// A developer app the user entered themselves; it takes precedence over the built-in one.
pub fn custom_credentials() -> AppResult<Option<AppCredentials>> {
    let (Some(client_id), Some(client_secret)) = (read(CLIENT_ID)?, read(CLIENT_SECRET)?) else {
        return Ok(None);
    };
    Ok(Some(AppCredentials { client_id, client_secret: Some(client_secret) }))
}

pub fn app_credentials() -> AppResult<Option<AppCredentials>> {
    Ok(custom_credentials()?.or_else(builtin_credentials))
}

pub fn save_app_credentials(credentials: &AppCredentials) -> AppResult<()> {
    write(CLIENT_ID, &credentials.client_id)?;
    write(CLIENT_SECRET, credentials.client_secret.as_deref().unwrap_or_default())
}

pub fn clear_app_credentials() -> AppResult<()> {
    delete(CLIENT_ID)?;
    delete(CLIENT_SECRET)
}

pub fn refresh_token() -> AppResult<Option<String>> {
    read(REFRESH_TOKEN)
}

pub fn save_refresh_token(token: &str) -> AppResult<()> {
    write(REFRESH_TOKEN, token)
}

pub fn clear_refresh_token() -> AppResult<()> {
    delete(REFRESH_TOKEN)
}

pub fn web_session() -> AppResult<Option<String>> {
    read(WEB_SESSION)
}

pub fn save_web_session(token: &str) -> AppResult<()> {
    write(WEB_SESSION, token)
}

pub fn clear_web_session() -> AppResult<()> {
    delete(WEB_SESSION)
}

pub fn twitch_refresh_token() -> AppResult<Option<String>> {
    read(TWITCH_REFRESH_TOKEN)
}

pub fn save_twitch_refresh_token(token: &str) -> AppResult<()> {
    write(TWITCH_REFRESH_TOKEN, token)
}

pub fn clear_twitch_refresh_token() -> AppResult<()> {
    delete(TWITCH_REFRESH_TOKEN)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// Needs a running Secret Service, so it is opt-in: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn a_secret_outlives_its_entry() {
        let key = "test.roundtrip";
        write(key, "value").unwrap();
        // A fresh `Entry`: the mock store, which `keyring` falls back to without a backend, fails here.
        assert_eq!(read_keyring(key).unwrap().as_deref(), Some("value"));
        delete(key).unwrap();
        assert_eq!(read_keyring(key).unwrap(), None);
    }
}
