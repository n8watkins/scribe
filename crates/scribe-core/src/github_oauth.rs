//! GitHub App Device Flow for the notes backup. The device flow needs no client
//! secret and no PKCE. The public client id is injected at build time through
//! `SCRIBE_GITHUB_APP_CLIENT_ID` so local and release builds can use different
//! GitHub App registrations without changing source.
//!
//! Device flow is two HTTP steps: (1) POST `/login/device/code` to get a
//! `device_code` + a human `user_code` the user types at github.com/login/device;
//! (2) poll `/login/oauth/access_token` until GitHub reports the user authorized.
//! GitHub returns HTTP 200 even while the user is still authorizing, so the poll
//! branches on the JSON `error` field, not the status code.
//!
//! Access and refresh tokens are persisted together only in the OS keychain
//! through `keyring` (Windows Credential Manager, the macOS Keychain, or the
//! freedesktop Secret Service on Linux), never in settings or SQLite.
//! Expiring GitHub App user tokens are refreshed before use and each rotated
//! refresh token replaces its predecessor in the same keychain credential.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::backend::BackendState;
use crate::core::Core;
use crate::error::CommandError;
use crate::host::Host;
use crate::settings::AppSettings;
use crate::settings_store;

/// Public GitHub App client id for the device flow. GitHub App client ids use
/// the `Iv` prefix. OAuth App ids use `Ov` and are deliberately rejected so a
/// build cannot silently regain the classic, account-wide `repo` scope.
const CLIENT_ID: Option<&str> = option_env!("SCRIBE_GITHUB_APP_CLIENT_ID");

const DEVICE_CODE_URI: &str = "https://github.com/login/device/code";
const ACCESS_TOKEN_URI: &str = "https://github.com/login/oauth/access_token";
const USER_URI: &str = "https://api.github.com/user";
/// Username component of the keychain entry. The service component is the app's
/// bundle identifier (passed in) so the Dev flavor and stable keep separate
/// tokens.
const KEYCHAIN_USER: &str = "github-access-token";
const CREDENTIAL_VERSION: u8 = 1;

const HTTP_TIMEOUT: Duration = Duration::from_secs(30);
/// Device codes expire after ~15 minutes; stop polling a little after that.
const POLL_TIMEOUT: Duration = Duration::from_secs(900);
/// Refresh before expiry so a request cannot start with an almost-dead token.
const REFRESH_WINDOW: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StoredCredential {
    version: u8,
    access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_token_expires_at: Option<u64>,
}

impl std::fmt::Debug for StoredCredential {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StoredCredential")
            .field("version", &self.version)
            .field("access_token", &"[redacted]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[redacted]"),
            )
            .field("expires_at", &self.expires_at)
            .field("refresh_token_expires_at", &self.refresh_token_expires_at)
            .finish()
    }
}

impl StoredCredential {
    fn legacy(access_token: String) -> Self {
        Self {
            version: CREDENTIAL_VERSION,
            access_token,
            refresh_token: None,
            expires_at: None,
            refresh_token_expires_at: None,
        }
    }

    fn needs_refresh(&self, now: u64) -> bool {
        self.expires_at
            .is_some_and(|expires_at| expires_at <= now.saturating_add(REFRESH_WINDOW.as_secs()))
    }
}

/// Active device-flow polls keyed by GitHub's opaque device code.
///
/// The cancellation flag is shared with the blocking HTTP poll so a frontend
/// cancel request stops both network polling and credential persistence.
#[derive(Default)]
pub struct DeviceFlowRegistry {
    attempts: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl DeviceFlowRegistry {
    pub fn start(&self, device_code: &str) -> Arc<AtomicBool> {
        let cancelled = Arc::new(AtomicBool::new(false));
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(device_code.to_string(), cancelled.clone());
        cancelled
    }

    pub fn get(&self, device_code: &str) -> Option<Arc<AtomicBool>> {
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(device_code)
            .cloned()
    }

    pub fn cancel(&self, device_code: &str) -> bool {
        let attempt = self
            .attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(device_code);
        if let Some(cancelled) = attempt {
            cancelled.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub fn finish(&self, device_code: &str) {
        self.attempts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(device_code);
    }
}

/// What the UI needs to show the user to complete the device flow.
#[derive(Clone)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

/// The codes are hidden, so a `{:?}` in a log or a failed assertion never
/// writes a one-time code.
impl std::fmt::Debug for DeviceCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DeviceCode")
            .field("device_code", &"[redacted]")
            .field("user_code", &"[redacted]")
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish()
    }
}

/// True once the shipped client id has been filled in. The UI uses this to
/// explain that GitHub sync needs a configured build, rather than failing
/// mid-flow against GitHub.
pub fn is_configured() -> bool {
    client_id().is_ok()
}

/// Step 1 of the device flow: ask GitHub for a device + user code.
pub fn request_device_code() -> Result<DeviceCode, CommandError> {
    let client_id = client_id()?;
    // GitHub App user tokens are constrained by the app's fine-grained
    // permissions and installation repository selection. Do not send a
    // classic OAuth scope, especially the account-wide `repo` scope.
    let body = format!("client_id={}", form_encode(client_id));
    let client = http_client()?;
    let response = client
        .post(DEVICE_CODE_URI)
        .timeout(HTTP_TIMEOUT)
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .map_err(|error| failure(format!("Could not reach GitHub. {error}")))?;

    let status = response.status();
    let text = response
        .text()
        .map_err(|error| failure(format!("Could not read GitHub's response. {error}")))?;
    if !status.is_success() {
        return Err(failure(format!(
            "GitHub rejected the device-code request (HTTP {status}). {}",
            truncate(&text, 300)
        )));
    }
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        failure(format!(
            "Could not parse GitHub's response: {}.",
            CommandError::json_problem(&error)
        ))
    })?;

    Ok(DeviceCode {
        device_code: json_str(&json, "device_code")?,
        user_code: json_str(&json, "user_code")?,
        verification_uri: json_str(&json, "verification_uri")?,
        expires_in: json
            .get("expires_in")
            .and_then(|v| v.as_u64())
            .unwrap_or(900),
        interval: json.get("interval").and_then(|v| v.as_u64()).unwrap_or(5),
    })
}

/// Step 2 of the device flow: poll until the user authorizes (or the code
/// expires / is denied). Returns the long-lived access token.
///
/// CRITICAL: GitHub returns HTTP 200 even when authorization is still pending,
/// so this branches on the JSON `error` field, not the status code.
pub fn poll_for_token(
    device_code: &str,
    interval_secs: u64,
    cancelled: &AtomicBool,
) -> Result<StoredCredential, CommandError> {
    ensure_attempt_active(cancelled)?;
    poll_token_endpoint(
        ACCESS_TOKEN_URI,
        client_id()?,
        device_code,
        interval_secs,
        cancelled,
        std::thread::sleep,
    )
}

/// [`poll_for_token`] with the endpoint, the client id and the wait between
/// polls given, so a test needs neither GitHub nor real waits.
fn poll_token_endpoint(
    token_uri: &str,
    client_id: &str,
    device_code: &str,
    interval_secs: u64,
    cancelled: &AtomicBool,
    mut wait: impl FnMut(Duration),
) -> Result<StoredCredential, CommandError> {
    let client = http_client()?;
    let deadline = Instant::now() + POLL_TIMEOUT;
    let mut interval = interval_secs.max(1);

    loop {
        ensure_attempt_active(cancelled)?;
        if Instant::now() >= deadline {
            return Err(failure(
                "Timed out waiting for GitHub authorization. Please try again.",
            ));
        }
        wait(Duration::from_secs(interval));
        ensure_attempt_active(cancelled)?;

        let body = format!(
            "client_id={}&device_code={}&grant_type=urn:ietf:params:oauth:grant-type:device_code",
            form_encode(client_id),
            form_encode(device_code),
        );
        let response = client
            .post(token_uri)
            .timeout(HTTP_TIMEOUT)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .map_err(|error| failure(format!("Could not reach GitHub. {error}")))?;

        // GitHub returns 200 for pending/slow-down too, so we do NOT gate on
        // status here — we read the body and branch on its `error` field.
        let text = response
            .text()
            .map_err(|error| failure(format!("Could not read GitHub's response. {error}")))?;
        let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
            failure(format!(
                "Could not parse GitHub's response: {}.",
                CommandError::json_problem(&error)
            ))
        })?;

        if json.get("access_token").is_some() {
            ensure_attempt_active(cancelled)?;
            return credential_from_response(&json, unix_timestamp()?);
        }

        match json.get("error").and_then(|v| v.as_str()) {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                // Per the device-flow spec, back off by 5s on slow_down.
                interval += 5;
                continue;
            }
            Some("expired_token") => {
                return Err(failure(
                    "The GitHub sign-in code expired before you authorized it. Please try again.",
                ))
            }
            Some("access_denied") => return Err(failure("GitHub sign-in was denied.")),
            Some(other) => {
                let detail = json
                    .get("error_description")
                    .and_then(|v| v.as_str())
                    .unwrap_or(other);
                return Err(failure(format!("GitHub sign-in failed: {detail}")));
            }
            None => {
                return Err(failure(format!(
                    "GitHub returned an unexpected response. {}",
                    truncate(&text, 300)
                )))
            }
        }
    }
}

pub fn ensure_attempt_active(cancelled: &AtomicBool) -> Result<(), CommandError> {
    if cancelled.load(Ordering::SeqCst) {
        Err(CommandError::new(
            "github_auth_cancelled",
            "GitHub sign-in was cancelled.",
        ))
    } else {
        Ok(())
    }
}

/// Reads the stored access token and refreshes an expiring GitHub App user
/// token before use. Legacy raw OAuth tokens remain readable so installing a
/// migrated build never disconnects an existing user unexpectedly.
pub fn access_token(service: &str) -> Result<String, CommandError> {
    let credential = load_credential(service)?;
    let now = unix_timestamp()?;
    if !credential.needs_refresh(now) {
        return Ok(credential.access_token);
    }

    let refresh_token = credential
        .refresh_token
        .as_deref()
        .ok_or_else(unauthorized)?;
    if credential
        .refresh_token_expires_at
        .is_some_and(|expires_at| expires_at <= now)
    {
        forget_credential(service, &credential);
        return Err(unauthorized());
    }

    match refresh_credential(refresh_token, now) {
        Ok(refreshed) => replace_credential(service, &credential, &refreshed),
        Err(error) if error.code == "github_unauthorized" => {
            forget_credential(service, &credential);
            Err(error)
        }
        Err(error) => Err(error),
    }
}

/// Clears `dead`, a credential that can't be renewed any more (best-effort),
/// but no sign-in made since it was read.
fn forget_credential(service: &str, dead: &StoredCredential) {
    let _changes = lock_credential();
    if load_credential(service).is_ok_and(|stored| stored == *dead) {
        let _ = clear_credential(service);
    }
}

/// Removes the stored access token. Signing out is best-effort: a missing entry
/// is success.
pub fn sign_out(service: &str) -> Result<(), CommandError> {
    let _changes = lock_credential();
    clear_credential(service)
}

fn clear_credential(service: &str) -> Result<(), CommandError> {
    let entry = keychain_entry(service)?;
    match entry.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(keychain_failure(
            "Could not clear the saved GitHub token.",
            error,
        )),
    }
}

/// True when an access token is present in the keychain for `service`.
pub fn has_stored_token(service: &str) -> bool {
    keychain_entry(service)
        .and_then(|entry| match entry.get_password() {
            Ok(_) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(error) => Err(failure(error.to_string())),
        })
        .unwrap_or(false)
}

/// Held while the stored credential is removed or replaced.
fn lock_credential() -> std::sync::MutexGuard<'static, ()> {
    static CHANGES: Mutex<()> = Mutex::new(());
    CHANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Stores `fresh`, what `renewed` was renewed to, over it.
fn replace_credential(
    service: &str,
    renewed: &StoredCredential,
    fresh: &StoredCredential,
) -> Result<String, CommandError> {
    let _changes = lock_credential();
    keep_renewed(renewed, fresh, load_credential(service), |credential| {
        store_credential(service, credential)
    })
}

/// [`replace_credential`] over what is `stored` now and how to `store`, so a
/// test needs no keychain. Answers the access token to use. GitHub may have
/// been disconnected during the renewal, and stays so; or connected anew
/// after that, and then the new sign-in is kept and used.
fn keep_renewed(
    renewed: &StoredCredential,
    fresh: &StoredCredential,
    stored: Result<StoredCredential, CommandError>,
    store: impl FnOnce(&StoredCredential) -> Result<(), CommandError>,
) -> Result<String, CommandError> {
    match stored {
        Err(error) if error.code == "github_not_signed_in" => return Err(error),
        Ok(stored) if stored != *renewed => return Ok(stored.access_token),
        // Also when it can't be read now: the one before it no longer works.
        _ => store(fresh)?,
    }
    Ok(fresh.access_token.clone())
}

/// Stores a complete GitHub App credential in the keychain under `service`.
pub fn store_credential(service: &str, credential: &StoredCredential) -> Result<(), CommandError> {
    let encoded = serde_json::to_string(credential)
        .map_err(|error| failure(format!("Could not encode the GitHub credential. {error}")))?;
    keychain_entry(service)?
        .set_password(&encoded)
        .map_err(|error| {
            keychain_failure("Could not save the GitHub token to the keychain.", error)
        })
}

/// GET `/user` to learn the connected account's `login` for display.
/// api.github.com requires a User-Agent header, which the shared `http_client()` builder sets.
pub fn fetch_login(service: &str) -> Result<String, CommandError> {
    let token = access_token(service)?;
    let client = http_client()?;
    let response = client
        .get(USER_URI)
        .timeout(HTTP_TIMEOUT)
        .header("Authorization", format!("Bearer {token}"))
        .header("Accept", "application/json")
        .send()
        .map_err(|error| failure(format!("Could not reach GitHub. {error}")))?;

    let status = response.status();
    if status.as_u16() == 401 {
        // The token was revoked/expired on GitHub's side. Clear it so the app
        // reflects "not connected" instead of a stuck "Connected" state.
        let _ = sign_out(service);
        return Err(unauthorized());
    }
    let text = response
        .text()
        .map_err(|error| failure(format!("Could not read GitHub's response. {error}")))?;
    if !status.is_success() {
        return Err(failure(format!(
            "GitHub returned HTTP {status} reading the account. {}",
            truncate(&text, 300)
        )));
    }
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        failure(format!(
            "Could not parse GitHub's response: {}.",
            CommandError::json_problem(&error)
        ))
    })?;
    Ok(json
        .get("login")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string())
}

fn refresh_credential(refresh_token: &str, now: u64) -> Result<StoredCredential, CommandError> {
    let client_id = client_id()?;
    refresh_credential_at(ACCESS_TOKEN_URI, client_id, refresh_token, now)
}

pub(crate) fn refresh_credential_at(
    endpoint: &str,
    client_id: &str,
    refresh_token: &str,
    now: u64,
) -> Result<StoredCredential, CommandError> {
    let body = format!(
        "client_id={}&grant_type=refresh_token&refresh_token={}",
        form_encode(client_id),
        form_encode(refresh_token),
    );
    let response = http_client()?
        .post(endpoint)
        .timeout(HTTP_TIMEOUT)
        .header("Accept", "application/json")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .map_err(|error| {
            // Its own code: the sign-in is fine, so the backup tries again.
            CommandError::new(
                "github_unreachable",
                format!("Could not refresh the GitHub connection. {error}"),
            )
        })?;
    let status = response.status();
    let text = response
        .text()
        .map_err(|error| failure(format!("Could not read GitHub's response. {error}")))?;
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|error| {
        failure(format!(
            "Could not parse GitHub's response: {}.",
            CommandError::json_problem(&error)
        ))
    })?;

    if matches!(
        json.get("error").and_then(|value| value.as_str()),
        Some("bad_refresh_token") | Some("incorrect_client_credentials")
    ) {
        return Err(unauthorized());
    }
    if !status.is_success() || json.get("error").is_some() {
        let detail = json
            .get("error_description")
            .or_else(|| json.get("error"))
            .and_then(|value| value.as_str())
            .unwrap_or("unexpected response");
        return Err(failure(format!(
            "GitHub could not refresh the connection (HTTP {status}): {detail}"
        )));
    }
    credential_from_response(&json, now)
}

fn credential_from_response(
    json: &serde_json::Value,
    now: u64,
) -> Result<StoredCredential, CommandError> {
    let access_token = json_str(json, "access_token")?;
    let refresh_token = json
        .get("refresh_token")
        .and_then(|value| value.as_str())
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let expires_at = json
        .get("expires_in")
        .and_then(|value| value.as_u64())
        .map(|seconds| now.saturating_add(seconds));
    let refresh_token_expires_at = json
        .get("refresh_token_expires_in")
        .and_then(|value| value.as_u64())
        .map(|seconds| now.saturating_add(seconds));

    if expires_at.is_some() && refresh_token.is_none() {
        return Err(failure(
            "GitHub returned an expiring access token without a refresh token.",
        ));
    }

    Ok(StoredCredential {
        version: CREDENTIAL_VERSION,
        access_token,
        refresh_token,
        expires_at,
        refresh_token_expires_at,
    })
}

// --- keychain ----------------------------------------------------------------

fn keychain_entry(service: &str) -> Result<keyring::Entry, CommandError> {
    keyring::Entry::new(service, KEYCHAIN_USER)
        .map_err(|error| keychain_failure("The OS keychain is unavailable.", error))
}

fn load_credential(service: &str) -> Result<StoredCredential, CommandError> {
    match keychain_entry(service)?.get_password() {
        Ok(encoded) => decode_credential(&encoded),
        Err(keyring::Error::NoEntry) => Err(CommandError::new(
            "github_not_signed_in",
            "Not signed in to GitHub. Connect it on the GitHub backup page.",
        )),
        Err(error) => Err(keychain_failure(
            "Could not read the saved GitHub token.",
            error,
        )),
    }
}

/// Wraps a keychain error. On Linux the usual cause is that no Secret Service
/// provider is running or its keyring is locked, which the raw D-Bus error does
/// not say in plain words.
fn keychain_failure(context: &str, error: keyring::Error) -> CommandError {
    #[cfg(target_os = "linux")]
    if matches!(
        error,
        keyring::Error::PlatformFailure(_) | keyring::Error::NoStorageAccess(_)
    ) {
        return failure(format!(
            "{context} Scribe keeps it in the desktop keyring (Secret Service), so make sure \
             one such as GNOME Keyring or KWallet is running and unlocked. {error}"
        ));
    }
    failure(format!("{context} {error}"))
}

fn decode_credential(encoded: &str) -> Result<StoredCredential, CommandError> {
    if !encoded.trim_start().starts_with('{') {
        return Ok(StoredCredential::legacy(encoded.to_string()));
    }
    let credential: StoredCredential = serde_json::from_str(encoded).map_err(|error| {
        failure(format!(
            "The saved GitHub credential is invalid: {}.",
            CommandError::json_problem(&error)
        ))
    })?;
    if credential.version != CREDENTIAL_VERSION || credential.access_token.is_empty() {
        return Err(failure("The saved GitHub credential is invalid."));
    }
    Ok(credential)
}

// --- helpers -----------------------------------------------------------------

fn http_client() -> Result<reqwest::blocking::Client, CommandError> {
    reqwest::blocking::Client::builder()
        .user_agent(concat!("Scribe/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| failure(error.to_string()))
}

fn client_id() -> Result<&'static str, CommandError> {
    validate_client_id(CLIENT_ID).ok_or_else(not_configured)
}

fn validate_client_id(value: Option<&str>) -> Option<&str> {
    value.filter(|client_id| {
        client_id.starts_with("Iv")
            && client_id.len() > 2
            && client_id.bytes().all(|byte| byte.is_ascii_alphanumeric())
    })
}

fn unix_timestamp() -> Result<u64, CommandError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .map_err(|error| failure(format!("The system clock is invalid. {error}")))
}

fn json_str(json: &serde_json::Value, key: &str) -> Result<String, CommandError> {
    json.get(key)
        .and_then(|v| v.as_str())
        .filter(|v| !v.is_empty())
        .map(ToOwned::to_owned)
        .ok_or_else(|| failure(format!("GitHub's response had no `{key}`.")))
}

/// Percent-encodes a value for an x-www-form-urlencoded body, leaving only the
/// RFC 3986 unreserved set. Hand-rolled to avoid pulling in a URL crate.
fn form_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn not_configured() -> CommandError {
    CommandError::new(
        "github_not_configured",
        "This build has no valid GitHub App client configured, so new GitHub connections are unavailable.",
    )
}

/// The stored token was revoked or expired (HTTP 401). Distinct code so the UI
/// can prompt a reconnect rather than showing a raw HTTP error.
fn unauthorized() -> CommandError {
    CommandError::new(
        "github_unauthorized",
        "Your GitHub connection expired or was revoked. Reconnect it on the GitHub backup page.",
    )
}

fn failure(message: impl Into<String>) -> CommandError {
    CommandError::new("github_auth_failed", message)
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let truncated: String = text.chars().take(max_chars).collect();
        format!("{truncated}…")
    }
}

/// Connection / configuration status for the GitHub backup page.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubStatus {
    /// This build ships a valid GitHub App client id (device flow available).
    pub configured: bool,
    /// An access token is present in the keyring.
    pub connected: bool,
    /// The connected GitHub login (empty when not connected).
    pub username: String,
    /// The configured target repo ("owner/name", empty when unset).
    pub repo: String,
}

/// The device-flow payload the UI shows the user to authorize. The frontend
/// passes `deviceCode` + `intervalSecs` back into `github_device_poll`.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GithubDeviceStart {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in_secs: u64,
    pub interval_secs: u64,
}

/// The codes are hidden from `{:?}` (what is sent to the page is unchanged).
impl std::fmt::Debug for GithubDeviceStart {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GithubDeviceStart")
            .field("device_code", &"[redacted]")
            .field("user_code", &"[redacted]")
            .field("verification_uri", &self.verification_uri)
            .field("expires_in_secs", &self.expires_in_secs)
            .field("interval_secs", &self.interval_secs)
            .finish()
    }
}

/// Best-effort: opens the device flow's verification page in the browser so
/// the user only types the code. A failure is ignored (the UI shows the URL).
pub fn open_verification_page(host: &dyn Host, verification_uri: &str) {
    let _ = host.open_url(verification_uri);
}

/// Records the signed-in login in the settings and announces them. Holds the
/// settings write lock from the read to the announcement, so events go out in
/// the order the writes happened (the lock must not be taken on the main
/// thread).
pub fn save_connected_login(
    state: &BackendState,
    host: &dyn Host,
    login: String,
) -> Result<AppSettings, CommandError> {
    let _writes = settings_store::lock(state.settings_writes());
    let mut settings = state.db()?.get_settings()?;
    settings.github_account_login = login;
    state.db()?.save_settings(&settings)?;
    settings_store::emit_changed(host, &settings);
    Ok(settings)
}

/// Resets the GitHub backup settings after the stored token is cleared (both
/// backup toggles off, login and repo cleared, backup activity dropped) and
/// announces them. Same lock rule as [`save_connected_login`].
pub fn reset_backup_settings(
    state: &BackendState,
    host: &dyn Host,
) -> Result<AppSettings, CommandError> {
    reset_after(state, host, || Ok(()))
}

/// [`reset_backup_settings`] once `clear_token` has cleared the token, both
/// under the settings write lock: a backup that ends in between waits for the
/// lock and finds itself disconnected.
fn reset_after(
    state: &BackendState,
    host: &dyn Host,
    clear_token: impl FnOnce() -> Result<(), CommandError>,
) -> Result<AppSettings, CommandError> {
    let _writes = settings_store::lock(state.settings_writes());
    clear_token()?;
    let mut settings = state.db()?.get_settings()?;
    settings.github_account_login = String::new();
    settings.github_sync_enabled = false;
    settings.github_sync_all_transcripts = false;
    settings.github_repo = String::new();
    state
        .db()?
        .save_settings_and_clear_github_activity(&settings)?;
    settings_store::emit_changed(host, &settings);
    Ok(settings)
}

// --- the GitHub backup page's actions ------------------------------------------
//
// What the page's buttons do, shared by the Tauri commands
// (`app/src-tauri/src/commands/sync.rs`) and the native page
// native shell's GitHub backup page. Each call blocks (keychain, database or
// network); callers run it off their interface thread. The token is looked up
// under the Core's flavor, the app's identifier, as everywhere else.

/// Whether this build can connect, whether a token is stored, and the login
/// and repository from the settings (`github_status`).
pub fn status(core: &Core) -> Result<GithubStatus, CommandError> {
    let settings = core.backend().db()?.get_settings()?;
    Ok(GithubStatus {
        configured: is_configured(),
        // A stored access token is the source of truth for "connected"; the
        // login is just for display.
        connected: has_stored_token(&core.credential_service()),
        username: settings.github_account_login,
        repo: settings.github_repo,
    })
}

/// Step 1 of the device flow (`github_device_start`): asks GitHub for a
/// device and user code, opens the verification page in the browser
/// (best-effort, through the host's checked opener), and registers the
/// attempt so it can be cancelled. Does not wait for the user.
pub fn start_device_flow(core: &Core) -> Result<GithubDeviceStart, CommandError> {
    let device = request_device_code()?;
    open_verification_page(core.host().as_ref(), &device.verification_uri);
    core.backend()
        .github_device_flows()
        .start(&device.device_code);
    Ok(GithubDeviceStart {
        device_code: device.device_code,
        user_code: device.user_code,
        verification_uri: device.verification_uri,
        expires_in_secs: device.expires_in,
        interval_secs: device.interval,
    })
}

/// Step 2 of the device flow (`github_device_poll`): polls until the user
/// authorizes (or the code expires, is denied or the attempt is cancelled),
/// stores the credential in the keychain, records the connected login
/// (best-effort) in the settings and returns them. Long-running.
pub fn finish_device_flow(
    core: &Core,
    device_code: &str,
    interval: u64,
) -> Result<AppSettings, CommandError> {
    let flows = core.backend().github_device_flows();
    let cancelled = flows.get(device_code).ok_or_else(|| {
        CommandError::new(
            "github_auth_cancelled",
            "This GitHub sign-in attempt is no longer active.",
        )
    })?;
    let service = core.credential_service();
    let polled = poll_then_store(
        cancelled.as_ref(),
        |flag| poll_for_token(device_code, interval, flag),
        |credential| store_credential(&service, credential),
    );
    flows.finish(device_code);
    polled?;

    // The login is for display only: an empty one is fine.
    let login = fetch_login(&service).unwrap_or_default();
    let settings = save_connected_login(core.backend(), core.host().as_ref(), login)?;
    core.note_sync().switched();
    Ok(settings)
}

/// The poll, then the check that the attempt is still active, then the
/// store: a cancel that lands while the poll runs stores nothing, even if
/// GitHub answers with a token afterwards. `poll` and `store` are the
/// network and the credential store, passed in so a test can stand in.
fn poll_then_store(
    cancelled: &AtomicBool,
    poll: impl FnOnce(&AtomicBool) -> Result<StoredCredential, CommandError>,
    store: impl FnOnce(&StoredCredential) -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    let credential = poll(cancelled)?;
    ensure_attempt_active(cancelled)?;
    store(&credential)
}

/// Cancels an active device flow (`github_device_cancel`), so its token is
/// never stored even if the user authorizes afterwards.
pub fn cancel_device_flow(core: &Core, device_code: &str) {
    core.backend().github_device_flows().cancel(device_code);
}

/// Clears the stored token and resets the backup settings
/// (`github_disconnect`): both backup toggles off, the login and repository
/// cleared, so a later reconnect starts clean. A backup that is running stops
/// before its next file. Returns the settings.
pub fn disconnect(core: &Core) -> Result<AppSettings, CommandError> {
    let settings = reset_after(core.backend(), core.host().as_ref(), || {
        sign_out(&core.credential_service())
    })?;
    core.note_sync().switched();
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use crate::data_hygiene::DataDirs;
    use crate::db::Database;
    use crate::events::CoreEvent;
    use crate::host::{Failing, Flavor, HostCall, RecordingHost};
    use crate::paths::Paths;

    fn host_in(root: &std::path::Path) -> RecordingHost {
        RecordingHost::new(
            Paths::from_parts(
                root.join("data"),
                root.join("cache"),
                root.join("logs"),
                None,
                None,
            ),
            Flavor::Stable,
        )
    }

    fn state_in(root: &std::path::Path) -> BackendState {
        BackendState::new(
            Database::in_memory().unwrap(),
            root.join("cache").join("recordings"),
            DataDirs {
                data_dir: root.join("data"),
                cache_dir: root.join("cache"),
            },
        )
    }

    /// The `scribe:settings-changed` payloads a host was sent, and nothing
    /// else (any other event fails the test).
    fn announced(host: &RecordingHost) -> Vec<AppSettings> {
        host.events()
            .into_iter()
            .map(|event| match event {
                CoreEvent::SettingsChanged(settings) => settings,
                other => panic!("unexpected event {}", other.name()),
            })
            .collect()
    }

    #[test]
    fn the_verification_page_opens_through_the_host() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        open_verification_page(&host, "https://github.com/login/device");
        assert_eq!(
            host.calls(),
            [HostCall::OpenUrl("https://github.com/login/device".into())]
        );
        assert!(host.events().is_empty());
    }

    #[test]
    fn a_browser_that_will_not_open_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        host.fail(Failing::OpenUrl);
        open_verification_page(&host, "https://github.com/login/device");
        assert_eq!(
            host.calls(),
            [HostCall::OpenUrl("https://github.com/login/device".into())]
        );
        assert!(host.events().is_empty());
    }

    #[test]
    fn connecting_saves_the_login_then_announces_once() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let state = state_in(root.path());

        let settings = save_connected_login(&state, &host, "alice".into()).unwrap();

        assert_eq!(settings.github_account_login, "alice");
        let stored = state.db().unwrap().get_settings().unwrap();
        assert_eq!(stored.github_account_login, "alice");
        // One announcement, carrying exactly what was stored.
        assert_eq!(announced(&host), vec![stored.clone()]);
        // The tray menu is synced with the same settings, and nothing else
        // is asked of the host.
        assert_eq!(host.calls(), [HostCall::SyncSettings(stored)]);
    }

    #[test]
    fn disconnecting_resets_the_backup_settings_then_announces_once() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let state = state_in(root.path());
        let mut before = state.db().unwrap().get_settings().unwrap();
        before.github_account_login = "alice".into();
        before.github_sync_enabled = true;
        before.github_sync_all_transcripts = true;
        before.github_repo = "alice/notes".into();
        state.db().unwrap().save_settings(&before).unwrap();
        let activity = crate::sync_history::GitHubSyncActivity::from_attempt(
            crate::sync_history::SyncSource::Manual,
            "alice/notes".into(),
            &crate::github_backup::SyncReport {
                synced_notes: 2,
                files_written: 1,
                ..Default::default()
            },
            None,
        );
        state
            .db()
            .unwrap()
            .save_github_sync_activity(&activity)
            .unwrap();
        assert!(state
            .db()
            .unwrap()
            .get_github_sync_activity()
            .unwrap()
            .is_some());

        let settings = reset_backup_settings(&state, &host).unwrap();
        // The recorded backup activity goes with the reset.
        assert!(state
            .db()
            .unwrap()
            .get_github_sync_activity()
            .unwrap()
            .is_none());

        assert_eq!(settings.github_account_login, "");
        assert!(!settings.github_sync_enabled);
        assert!(!settings.github_sync_all_transcripts);
        assert_eq!(settings.github_repo, "");
        assert_eq!(state.db().unwrap().get_settings().unwrap(), settings);
        assert_eq!(announced(&host), vec![settings.clone()]);
        assert_eq!(host.calls(), [HostCall::SyncSettings(settings)]);
    }

    /// A token that cannot be cleared leaves the settings, and the settings
    /// lock is held from before it, so a backup that ends meanwhile is told
    /// apart only once both are done.
    #[test]
    fn the_settings_are_reset_only_once_the_token_is_cleared() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let state = state_in(root.path());
        let mut before = state.db().unwrap().get_settings().unwrap();
        before.github_repo = "alice/notes".into();
        state.db().unwrap().save_settings(&before).unwrap();

        let error = reset_after(&state, &host, || {
            assert!(state.settings_writes().try_lock().is_err());
            Err(failure("the keychain is locked"))
        })
        .unwrap_err();

        assert_eq!(error.message, "the keychain is locked");
        assert_eq!(state.db().unwrap().get_settings().unwrap(), before);
        assert!(host.events().is_empty());
    }

    #[test]
    fn nothing_is_announced_when_the_settings_cannot_be_read() {
        let root = tempfile::tempdir().unwrap();
        let host = host_in(root.path());
        let state = state_in(root.path());
        // Poison the database lock, as a panic in another thread would.
        std::thread::scope(|scope| {
            let poisoner = scope.spawn(|| {
                let _db = state.db().unwrap();
                panic!("poison the database lock");
            });
            assert!(poisoner.join().is_err());
        });

        let connect = save_connected_login(&state, &host, "alice".into()).unwrap_err();
        assert_eq!(connect.code, "database_lock_poisoned");
        let reset = reset_backup_settings(&state, &host).unwrap_err();
        assert_eq!(reset.code, "database_lock_poisoned");
        assert!(host.events().is_empty());
        assert!(host.calls().is_empty());
    }

    #[test]
    fn device_flow_registry_cancels_and_reaps_an_attempt() {
        let registry = DeviceFlowRegistry::default();
        let cancelled = registry.start("device-1");
        assert!(!cancelled.load(Ordering::SeqCst));

        assert!(registry.cancel("device-1"));
        assert!(cancelled.load(Ordering::SeqCst));
        assert!(registry.get("device-1").is_none());
        assert!(!registry.cancel("device-1"));
    }

    #[test]
    fn cancelled_poll_stops_before_contacting_github() {
        let cancelled = AtomicBool::new(true);
        let error = poll_for_token("unused", 1, &cancelled).unwrap_err();
        assert_eq!(error.code, "github_auth_cancelled");
    }

    /// Sequential HTTP mock: serves `responses` (status, body) in order,
    /// capturing each request. Mirrors the sequential-mock harness used in the
    /// other network modules' tests.
    fn mock_server(
        responses: Vec<(u16, String)>,
    ) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0_u8; 65536];
                let mut request = Vec::new();
                loop {
                    let read = stream.read(&mut buffer).unwrap();
                    request.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&request);
                    if let Some(headers_end) = text.find("\r\n\r\n") {
                        let content_length = text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if request.len() >= headers_end + 4 + content_length {
                            break;
                        }
                    }
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let payload = format!(
                    "HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    status,
                    body.len(),
                    body
                );
                stream.write_all(payload.as_bytes()).unwrap();
            }
            requests
        });
        (base, handle)
    }

    const PENDING: &str = r#"{"error":"authorization_pending"}"#;

    /// Runs the real poll against a stand-in for GitHub that gives `answers`
    /// in order (all HTTP 200, as GitHub's are): what it returned, the waits
    /// it asked for in seconds (none is really waited), and the requests.
    fn poll(
        answers: &[&str],
    ) -> (
        Result<StoredCredential, CommandError>,
        Vec<u64>,
        Vec<String>,
    ) {
        let bodies = answers.iter().map(|body| (200, body.to_string())).collect();
        let (base, handle) = mock_server(bodies);
        let mut waits = Vec::new();
        let result = poll_token_endpoint(
            &base,
            "Iv123",
            "dev/123",
            5,
            &AtomicBool::new(false),
            |wait| waits.push(wait.as_secs()),
        );
        // Checked before the join: with an answer left, the server would wait
        // for a request that never comes.
        assert_eq!(
            waits.len(),
            answers.len(),
            "one poll for each answer; it ended with {:?}",
            result.as_ref().err()
        );
        (result, waits, handle.join().unwrap())
    }

    #[test]
    fn a_pending_poll_goes_on_until_the_token() {
        let token = r#"{"access_token":"made-up","token_type":"bearer"}"#;
        let (result, waits, requests) = poll(&[PENDING, PENDING, token]);

        assert!(result.is_ok_and(|credential| credential.access_token == "made-up"));
        assert_eq!(waits, [5, 5, 5], "GitHub's interval before each poll");
        for request in requests {
            let (head, body) = request.split_once("\r\n\r\n").unwrap();
            assert!(head
                .to_ascii_lowercase()
                .contains("accept: application/json"));
            assert_eq!(
                body,
                "client_id=Iv123&device_code=dev%2F123\
                 &grant_type=urn:ietf:params:oauth:grant-type:device_code"
            );
        }
    }

    /// Each `slow_down` adds five seconds, kept for the polls after it.
    #[test]
    fn slow_down_adds_five_seconds_for_good() {
        let slow_down = r#"{"error":"slow_down"}"#;
        let token = r#"{"access_token":"made-up"}"#;
        let (result, waits, _) = poll(&[slow_down, PENDING, slow_down, token]);

        assert!(result.is_ok());
        assert_eq!(waits, [5, 10, 10, 15]);
    }

    /// Any other error ends the poll at once and says why, without the
    /// device code.
    #[test]
    fn a_final_error_ends_the_poll_and_says_why() {
        for (answer, said) in [
            (r#"{"error":"expired_token"}"#, "code expired"),
            (r#"{"error":"access_denied"}"#, "was denied"),
            (
                r#"{"error":"incorrect_device_code"}"#,
                "incorrect_device_code",
            ),
            (
                r#"{"error":"device_flow_disabled","error_description":"Turned off for this app."}"#,
                "Turned off for this app.",
            ),
            (r#"{"unexpected":true}"#, "unexpected response"),
        ] {
            let (result, waits, _) = poll(&[PENDING, answer]);
            let Err(error) = result else {
                panic!("{answer} gave a token");
            };
            assert_eq!(error.code, "github_auth_failed", "{answer}");
            assert!(error.message.contains(said), "{answer}: {}", error.message);
            assert!(!error.message.contains("dev/123"), "{}", error.message);
            assert_eq!(waits, [5, 5], "{answer}");
        }
    }

    /// A cancel during the wait stops before the next request: the server
    /// answers one poll only, and a second would fail to connect.
    #[test]
    fn a_cancel_while_waiting_sends_no_further_poll() {
        let (base, handle) = mock_server(vec![(200, PENDING.to_string())]);
        let cancelled = AtomicBool::new(false);
        let mut waits = 0;
        let result = poll_token_endpoint(&base, "Iv123", "dev123", 5, &cancelled, |_| {
            waits += 1;
            cancelled.store(waits == 2, Ordering::SeqCst);
        });

        assert!(result.is_err_and(|error| error.code == "github_auth_cancelled"));
        assert_eq!(waits, 2);
        assert_eq!(handle.join().unwrap().len(), 1);
    }

    #[test]
    fn form_encode_escapes_reserved_chars() {
        assert_eq!(form_encode("a/b=c&d"), "a%2Fb%3Dc%26d");
        assert_eq!(form_encode("Aa0-_.~"), "Aa0-_.~");
    }

    #[test]
    fn only_github_app_client_ids_are_accepted() {
        assert_eq!(validate_client_id(Some("Iv123abcXYZ")), Some("Iv123abcXYZ"));
        assert_eq!(validate_client_id(Some("Ov123abcXYZ")), None);
        assert_eq!(validate_client_id(Some("Iv")), None);
        assert_eq!(validate_client_id(Some("Iv123 abc")), None);
        assert_eq!(validate_client_id(None), None);
    }

    #[test]
    fn parses_expiring_and_non_expiring_credentials() {
        let expiring = credential_from_response(
            &serde_json::json!({
                "access_token": "ghu_access",
                "expires_in": 28_800,
                "refresh_token": "ghr_refresh",
                "refresh_token_expires_in": 15_897_600,
                "token_type": "bearer",
                "scope": ""
            }),
            1_000,
        )
        .unwrap();
        assert_eq!(expiring.access_token, "ghu_access");
        assert_eq!(expiring.refresh_token.as_deref(), Some("ghr_refresh"));
        assert_eq!(expiring.expires_at, Some(29_800));
        assert_eq!(expiring.refresh_token_expires_at, Some(15_898_600));

        let permanent = credential_from_response(
            &serde_json::json!({ "access_token": "ghu_access", "token_type": "bearer" }),
            1_000,
        )
        .unwrap();
        assert_eq!(permanent.expires_at, None);
        assert_eq!(permanent.refresh_token, None);
    }

    #[test]
    fn rejects_expiring_access_token_without_refresh_token() {
        let error = credential_from_response(
            &serde_json::json!({ "access_token": "ghu_access", "expires_in": 28_800 }),
            1_000,
        )
        .unwrap_err();
        assert_eq!(error.code, "github_auth_failed");
    }

    #[test]
    fn legacy_raw_token_remains_readable() {
        let credential = decode_credential("gho_existing_oauth_token").unwrap();
        assert_eq!(credential.access_token, "gho_existing_oauth_token");
        assert_eq!(credential.refresh_token, None);
        assert_eq!(credential.expires_at, None);
    }

    #[test]
    fn serialized_credential_round_trips_without_losing_rotation_data() {
        let original = StoredCredential {
            version: CREDENTIAL_VERSION,
            access_token: "ghu_new".to_string(),
            refresh_token: Some("ghr_new".to_string()),
            expires_at: Some(10_000),
            refresh_token_expires_at: Some(20_000),
        };
        let encoded = serde_json::to_string(&original).unwrap();
        let decoded = decode_credential(&encoded).unwrap();
        assert_eq!(decoded.access_token, "ghu_new");
        assert_eq!(decoded.refresh_token.as_deref(), Some("ghr_new"));
        assert_eq!(decoded.expires_at, Some(10_000));
        assert_eq!(decoded.refresh_token_expires_at, Some(20_000));
    }

    #[test]
    fn refresh_window_is_applied_without_underflow() {
        let mut credential = StoredCredential::legacy("ghu_access".to_string());
        assert!(!credential.needs_refresh(100));
        credential.expires_at = Some(1_000);
        assert!(!credential.needs_refresh(699));
        assert!(credential.needs_refresh(700));
        assert!(credential.needs_refresh(u64::MAX));
    }

    #[test]
    fn refresh_rotates_both_tokens_and_sends_no_secret() {
        let (base, handle) = mock_server(vec![(
            200,
            serde_json::json!({
                "access_token": "ghu_rotated",
                "expires_in": 28_800,
                "refresh_token": "ghr_rotated",
                "refresh_token_expires_in": 15_897_600,
                "token_type": "bearer"
            })
            .to_string(),
        )]);
        let credential = refresh_credential_at(&base, "Iv123", "ghr_old/value", 5_000).unwrap();
        assert_eq!(credential.access_token, "ghu_rotated");
        assert_eq!(credential.refresh_token.as_deref(), Some("ghr_rotated"));

        let requests = handle.join().unwrap();
        let request = &requests[0];
        assert!(request.contains("client_id=Iv123"));
        assert!(request.contains("grant_type=refresh_token"));
        assert!(request.contains("refresh_token=ghr_old%2Fvalue"));
        assert!(!request.contains("client_secret"));
        assert!(!request.contains("scope=repo"));
    }

    #[test]
    fn bad_refresh_token_requires_reauthorization() {
        let (base, handle) = mock_server(vec![(
            200,
            serde_json::json!({
                "error": "bad_refresh_token",
                "error_description": "The refresh token is invalid."
            })
            .to_string(),
        )]);
        let error = refresh_credential_at(&base, "Iv123", "ghr_bad", 5_000).unwrap_err();
        assert_eq!(error.code, "github_unauthorized");
        handle.join().unwrap();
    }

    /// A sign-in that was never started, or was cancelled, ends before any
    /// network call or keychain access, in the words the page shows.
    #[test]
    fn finishing_a_cancelled_or_unknown_sign_in_stores_nothing() {
        let test = crate::core::test_core::TestCore::new();
        let core = &test.core;
        let unknown = finish_device_flow(core, "never-started", 1).unwrap_err();
        assert_eq!(unknown.code, "github_auth_cancelled");
        assert_eq!(
            unknown.message,
            "This GitHub sign-in attempt is no longer active."
        );

        let cancelled = core.backend().github_device_flows().start("invented-code");
        cancel_device_flow(core, "invented-code");
        assert!(cancelled.load(Ordering::SeqCst), "the poll is told to stop");
        // A poll that ends after the cancel says so in today's words (the
        // native page words it by the code, not by this text).
        let late = ensure_attempt_active(cancelled.as_ref()).unwrap_err();
        assert_eq!(late.message, "GitHub sign-in was cancelled.");
        let error = finish_device_flow(core, "invented-code", 1).unwrap_err();
        assert_eq!(error.code, "github_auth_cancelled");
        assert!(core
            .backend()
            .github_device_flows()
            .get("invented-code")
            .is_none());
        test.core.shutdown();
    }

    /// A cancel that lands while the poll runs: GitHub still answers with a
    /// token (the user authorized just as Cancel was pressed), the attempt
    /// ends as cancelled, nothing is stored and the flow is gone from the
    /// registry. The poll and the store are stand-ins: no network, no
    /// credential store.
    #[test]
    fn a_cancel_landing_while_the_poll_runs_stores_nothing() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::mpsc;

        let test = crate::core::test_core::TestCore::new();
        let core = test.core.clone();
        let flows = core.backend().github_device_flows();
        let flag = flows.start("invented-code");
        let stored = Arc::new(AtomicUsize::new(0));
        let (polling_tx, polling_rx) = mpsc::channel::<()>();
        let (answer_tx, answer_rx) = mpsc::channel::<()>();

        let worker = {
            let core = core.clone();
            let flag = flag.clone();
            let stored = stored.clone();
            std::thread::spawn(move || {
                let result = poll_then_store(
                    flag.as_ref(),
                    |_| {
                        polling_tx.send(()).unwrap();
                        answer_rx.recv().unwrap();
                        Ok(StoredCredential {
                            version: CREDENTIAL_VERSION,
                            access_token: "invented-token".into(),
                            refresh_token: None,
                            expires_at: None,
                            refresh_token_expires_at: None,
                        })
                    },
                    |_| {
                        stored.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    },
                );
                core.backend().github_device_flows().finish("invented-code");
                result
            })
        };

        polling_rx.recv().unwrap();
        cancel_device_flow(&core, "invented-code");
        answer_tx.send(()).unwrap();
        let error = worker.join().unwrap().unwrap_err();
        assert_eq!(error.code, "github_auth_cancelled");
        assert_eq!(stored.load(Ordering::SeqCst), 0, "no credential is stored");
        assert!(flows.get("invented-code").is_none(), "the flow is gone");
        test.core.shutdown();
    }

    /// A shell that does not override it keeps the GitHub sign-in where
    /// the Tauri app always has: under the flavor's identifier.
    #[test]
    fn the_credential_service_is_the_identifier_unless_the_host_says_otherwise() {
        let test = crate::core::test_core::TestCore::new();
        let core = &test.core;
        assert_eq!(
            core.credential_service(),
            crate::host::Flavor::identifier(core.flavor())
        );
        test.core.shutdown();
    }

    /// Every GitHub credential read, write and delete in the engine goes
    /// through `Core::credential_service`, so a shell's own entry
    /// (`Host::credential_service`) is never bypassed. Reading the flavor's
    /// identifier as a credential service again would share one entry
    /// between the native shell and the installed app, and GitHub's
    /// single-use refresh tokens would sign each out.
    ///
    /// This is a text tripwire, not a proof: it finds the one spelling of
    /// the mistake in these two files, so a lookup written another way (or
    /// in another file) passes it. It guards against a slip, nothing more.
    #[test]
    fn no_credential_is_looked_up_by_the_flavor_identifier() {
        let needle = concat!("flavor()", ".identifier()");
        for (file, source) in [
            ("github_oauth.rs", include_str!("github_oauth.rs")),
            ("note_sync.rs", include_str!("note_sync.rs")),
        ] {
            let hits: Vec<usize> = source
                .lines()
                .enumerate()
                .filter(|(_, line)| line.contains(needle))
                .map(|(n, _)| n + 1)
                .collect();
            assert!(
                hits.is_empty(),
                "{file} reads the flavor's identifier on lines {hits:?}: use core.credential_service()"
            );
        }
    }

    /// A renewal is stored over the credential that was renewed only: never
    /// after a disconnect, and never over a sign-in made meanwhile, which is
    /// the one to use then.
    #[test]
    fn a_renewal_replaces_only_the_credential_it_renewed() {
        let credential = |name: &str| StoredCredential {
            refresh_token: Some(format!("ghr_{name}")),
            ..StoredCredential::legacy(format!("ghu_{name}"))
        };
        let gone = || CommandError::new("github_not_signed_in", "gone");
        let cases = [
            ("renewed", Ok(credential("old")), Some("ghu_fresh"), true),
            (
                "signed in again",
                Ok(credential("new")),
                Some("ghu_new"),
                false,
            ),
            ("disconnected", Err(gone()), None, false),
            (
                "unreadable",
                Err(failure("locked")),
                Some("ghu_fresh"),
                true,
            ),
        ];
        for (name, stored, token, stores) in cases {
            let mut kept = None;
            let used = keep_renewed(&credential("old"), &credential("fresh"), stored, |fresh| {
                kept = Some(fresh.access_token.clone());
                Ok(())
            });
            assert_eq!(kept.is_some(), stores, "{name}");
            assert_eq!(used.ok().as_deref(), token, "{name}");
        }
    }

    #[test]
    fn unconfigured_build_reports_clearly() {
        if !is_configured() {
            let error = request_device_code().unwrap_err();
            assert_eq!(error.code, "github_not_configured");
        }
    }

    /// Needs a running Secret Service, which CI starts for this test alone
    /// (see linux.yml); a developer machine without one would fail it.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs a Secret Service provider on the session bus"]
    fn secret_service_round_trips_a_credential() {
        let service = format!("com.scribe.keyring-test.{}", uuid::Uuid::new_v4());
        let credential = StoredCredential {
            version: CREDENTIAL_VERSION,
            access_token: "ghu_test".to_string(),
            expires_at: Some(2_000_000_000),
            refresh_token: Some("ghr_test".to_string()),
            refresh_token_expires_at: Some(2_100_000_000),
        };

        store_credential(&service, &credential).unwrap();
        assert!(has_stored_token(&service));
        let loaded = load_credential(&service).unwrap();
        assert_eq!(loaded.access_token, "ghu_test");
        assert_eq!(loaded.refresh_token.as_deref(), Some("ghr_test"));

        sign_out(&service).unwrap();
        assert!(!has_stored_token(&service));
        assert_eq!(
            load_credential(&service).unwrap_err().code,
            "github_not_signed_in"
        );
    }

    /// The token must reach the real Keychain: keyring's fallback mock store
    /// keeps nothing between `Entry` values, so a fresh read would miss it.
    #[cfg(target_os = "macos")]
    #[test]
    fn credential_round_trips_through_the_keychain() {
        let service = format!("com.natkins.scribe.test.{}", uuid::Uuid::new_v4());
        let credential = StoredCredential::legacy("gho_keychain_test".to_string());
        store_credential(&service, &credential).unwrap();
        let stored = load_credential(&service);
        let present = has_stored_token(&service);
        sign_out(&service).unwrap();
        assert_eq!(stored.unwrap().access_token, "gho_keychain_test");
        assert!(present);
        assert!(!has_stored_token(&service));
    }
}
