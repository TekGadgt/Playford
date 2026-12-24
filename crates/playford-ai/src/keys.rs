//! Where API keys come from: the environment first, then Playford's settings file
//! ([`crate::settings`]), then the system keychain
//! (macOS Keychain, Windows Credential Manager, the Secret Service on Linux).
//! Keys are never written to Playford's own files or logs.

use crate::provider::AiError;

const SERVICE: &str = "playford";

/// Where a key was found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Env(&'static str),
    /// The settings file (see [`crate::settings`]), by variable.
    File(&'static str),
    Keychain,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Env(v) => write!(f, "the {v} environment variable"),
            Source::File(v) => match crate::settings::file().path.as_deref() {
                Some(p) => write!(f, "{v} in {}", p.display()),
                None => write!(f, "{v} in the settings file"),
            },
            Source::Keychain => write!(f, "the system keychain"),
        }
    }
}

/// The providers that take keys, with their environment variables, Playford's first.
pub fn env_vars(provider: &str) -> &'static [&'static str] {
    match provider {
        "anthropic" => &["PLAYFORD_ANTHROPIC_API_KEY", "ANTHROPIC_API_KEY"],
        "openai" => &["PLAYFORD_OPENAI_API_KEY", "OPENAI_API_KEY"],
        _ => &[],
    }
}

fn known(provider: &str) -> Result<(), AiError> {
    if env_vars(provider).is_empty() {
        Err(AiError::Invalid(format!(
            "\"{provider}\" is not a provider that takes a key (anthropic, openai)"
        )))
    } else {
        Ok(())
    }
}

/// Whether the keychain may be used. `PLAYFORD_NO_KEYCHAIN` turns it off (for tests,
/// and machines without one).
pub fn keychain_enabled() -> bool {
    crate::settings::var("PLAYFORD_NO_KEYCHAIN").is_none()
}

fn entry(provider: &str) -> Result<keyring::Entry, AiError> {
    keyring::Entry::new(SERVICE, provider)
        .map_err(|e| AiError::Invalid(format!("the keychain could not be opened: {e}")))
}

/// The key for a provider, and where it came from.
pub fn find(provider: &str) -> Option<(String, Source)> {
    for v in env_vars(provider) {
        if let Some((k, from_file)) = crate::settings::lookup(v) {
            let k = k.trim().to_string();
            return Some((
                k,
                if from_file {
                    Source::File(v)
                } else {
                    Source::Env(v)
                },
            ));
        }
    }
    if keychain_enabled()
        && let Ok(k) = entry(provider).ok()?.get_password()
    {
        return Some((k, Source::Keychain));
    }
    None
}

/// Keeps a key in the keychain.
pub fn store(provider: &str, key: &str) -> Result<(), AiError> {
    known(provider)?;
    if !keychain_enabled() {
        return Err(AiError::Invalid(
            "the keychain is turned off (PLAYFORD_NO_KEYCHAIN); set the key in the environment instead".into(),
        ));
    }
    let key = key.trim();
    if key.is_empty() {
        return Err(AiError::Invalid("the key is empty".into()));
    }
    entry(provider)?
        .set_password(key)
        .map_err(|e| AiError::Invalid(format!("the keychain refused the key: {e}")))
}

/// Removes a key from the keychain. Whether there was one.
pub fn forget(provider: &str) -> Result<bool, AiError> {
    known(provider)?;
    if !keychain_enabled() {
        return Ok(false);
    }
    match entry(provider)?.delete_credential() {
        Ok(()) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(e) => Err(AiError::Invalid(format!("the keychain refused: {e}"))),
    }
}
