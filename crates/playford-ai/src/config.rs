//! Choosing a provider: flags first, then `PLAYFORD_PROVIDER`, `PLAYFORD_MODEL`,
//! `PLAYFORD_BASE_URL`, `PLAYFORD_RECORD` and `PLAYFORD_REPLAY`, then defaults (Claude,
//! unless only an OpenAI key is set).

use std::path::PathBuf;

use crate::provider::{AiError, Provider};
use crate::{anthropic, keys, mock, openai};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Anthropic,
    OpenAi,
}

impl Kind {
    pub fn parse(s: &str) -> Result<Kind, AiError> {
        match s.to_ascii_lowercase().as_str() {
            "anthropic" | "claude" => Ok(Kind::Anthropic),
            "openai" | "gpt" | "local" => Ok(Kind::OpenAi),
            _ => Err(AiError::Invalid(format!(
                "\"{s}\" is not a provider (anthropic, openai)"
            ))),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Kind::Anthropic => "anthropic",
            Kind::OpenAi => "openai",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Kind::Anthropic => anthropic::DEFAULT_MODEL,
            Kind::OpenAi => openai::DEFAULT_MODEL,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ProviderConfig {
    pub kind: Option<Kind>,
    pub model: Option<String>,
    /// Another endpoint: a proxy, or a local OpenAI-compatible server.
    pub base_url: Option<String>,
    /// Record every call to this cassette.
    pub record: Option<PathBuf>,
    /// Answer from this cassette instead of a provider.
    pub replay: Option<PathBuf>,
}

fn env(name: &str) -> Option<String> {
    crate::settings::var(name)
}

impl ProviderConfig {
    /// Fills what the flags left out from the environment.
    pub fn with_env(mut self) -> Result<Self, AiError> {
        if self.kind.is_none() {
            self.kind = env("PLAYFORD_PROVIDER")
                .map(|k| Kind::parse(&k))
                .transpose()?;
        }
        self.model = self.model.or_else(|| env("PLAYFORD_MODEL"));
        self.base_url = self.base_url.or_else(|| env("PLAYFORD_BASE_URL"));
        self.record = self
            .record
            .or_else(|| env("PLAYFORD_RECORD").map(PathBuf::from));
        self.replay = self
            .replay
            .or_else(|| env("PLAYFORD_REPLAY").map(PathBuf::from));
        Ok(self)
    }

    /// The provider to use when none was named.
    pub fn kind(&self) -> Kind {
        self.kind.unwrap_or_else(|| {
            if keys::find("anthropic").is_none() && keys::find("openai").is_some() {
                Kind::OpenAi
            } else {
                Kind::Anthropic
            }
        })
    }

    pub fn model(&self) -> String {
        self.model
            .clone()
            .unwrap_or_else(|| self.kind().default_model().to_string())
    }

    pub fn build(&self) -> Result<Box<dyn Provider>, AiError> {
        if let Some(path) = &self.replay {
            return Ok(Box::new(mock::Replayer::open(path)?));
        }
        let kind = self.kind();
        let model = self.model();
        let (base, key) = endpoint(
            kind,
            self.kind.is_some(),
            self.base_url.as_deref(),
            env(ENDPOINT_KEY),
            || keys::find(kind.id()).map(|(k, _)| k),
        )?;
        let p: Box<dyn Provider> = match kind {
            Kind::Anthropic => Box::new(anthropic::Anthropic::new(&model, key, base)?),
            Kind::OpenAi => Box::new(openai::OpenAi::new(&model, key, base)?),
        };
        Ok(match &self.record {
            Some(path) => Box::new(mock::Recorder::new(p, path)),
            None => p,
        })
    }
}

/// The key for an endpoint other than the provider's own. Provider keys (from the
/// environment or the keychain) only ever go to the provider itself.
pub const ENDPOINT_KEY: &str = "PLAYFORD_BASE_URL_API_KEY";

fn official(kind: Kind, url: &str) -> bool {
    match kind {
        Kind::Anthropic => url == anthropic::OFFICIAL_URL,
        Kind::OpenAi => url == openai::OPENAI_URL,
    }
}

/// Whether a URL's host is this machine. A URL with a user name (`user@host`) or a
/// backslash is never taken to be: URL parsers disagree on where such a host
/// ends (the WHATWG rules read `\\` as `/`, so `http://a.example\\@127.0.0.1/`
/// goes to `a.example`), and a base URL has no need of either.
pub fn loopback(url: &str) -> bool {
    if url.contains('\\') {
        return false;
    }
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return false;
    }
    let host = if let Some(v6) = authority.strip_prefix('[') {
        v6.split(']').next().unwrap_or_default()
    } else {
        authority.split(':').next().unwrap_or_default()
    };
    let host = host.to_ascii_lowercase();
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// The base URL to use (none for the provider's own) and the key to send there.
/// A provider's key goes only to that provider; another endpoint gets the key in
/// [`ENDPOINT_KEY`], if any, and never over plain HTTP to another machine.
pub fn endpoint(
    kind: Kind,
    named: bool,
    base_url: Option<&str>,
    endpoint_key: Option<String>,
    provider_key: impl FnOnce() -> Option<String>,
) -> Result<(Option<&str>, Option<String>), AiError> {
    let base = base_url
        .map(|u| u.trim().trim_end_matches('/'))
        .filter(|u| !official(kind, u));
    let Some(url) = base else {
        return Ok((None, provider_key()));
    };
    if !named {
        return Err(AiError::Invalid(format!(
            "a base URL ({url}) needs a provider named with it (--provider anthropic or openai, or PLAYFORD_PROVIDER), to say which API it speaks"
        )));
    }
    let lower = url.to_ascii_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return Err(AiError::Invalid(format!(
            "{url} is not an http:// or https:// URL"
        )));
    }
    let authority = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = authority.split(['/', '?', '#']).next().unwrap_or_default();
    if url.contains('\\') || authority.contains('@') || url.chars().any(char::is_control) {
        return Err(AiError::Invalid(format!(
            "{url:?} is not a base URL Playford will use: it may not hold a backslash, a user name (user@host) or control characters"
        )));
    }
    if endpoint_key.is_some() && lower.starts_with("http://") && !loopback(url) {
        return Err(AiError::Invalid(format!(
            "will not send {ENDPOINT_KEY} to {url} over plain HTTP; use https://"
        )));
    }
    Ok((Some(url), endpoint_key))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider_key() -> Option<String> {
        Some("sk-provider".into())
    }

    #[test]
    fn provider_keys_go_only_to_the_provider() {
        let k = Kind::OpenAi;
        assert_eq!(
            endpoint(k, false, None, None, provider_key).unwrap(),
            (None, provider_key())
        );
        // The official URL, written another way, is still the provider.
        assert_eq!(
            endpoint(
                k,
                true,
                Some("https://api.openai.com/v1/"),
                None,
                provider_key
            )
            .unwrap(),
            (None, provider_key())
        );
        // Anywhere else gets only the endpoint's own key, or none.
        assert_eq!(
            endpoint(
                k,
                true,
                Some("http://localhost:11434/v1"),
                None,
                provider_key
            )
            .unwrap(),
            (Some("http://localhost:11434/v1"), None)
        );
        assert_eq!(
            endpoint(
                Kind::Anthropic,
                true,
                Some("https://gateway.example/anthropic"),
                Some("gw".into()),
                provider_key
            )
            .unwrap(),
            (Some("https://gateway.example/anthropic"), Some("gw".into()))
        );
    }

    #[test]
    fn unclear_or_unsafe_endpoints_are_refused() {
        let k = Kind::OpenAi;
        assert!(endpoint(k, false, Some("http://localhost:1/v1"), None, provider_key).is_err());
        assert!(endpoint(k, true, Some("file:///etc/passwd"), None, provider_key).is_err());
        assert!(
            endpoint(
                k,
                true,
                Some("http://10.0.0.5/v1"),
                Some("x".into()),
                provider_key
            )
            .is_err()
        );
        assert!(
            endpoint(
                k,
                true,
                Some("http://127.0.0.1:8080/v1"),
                Some("x".into()),
                provider_key
            )
            .is_ok()
        );
        assert!(
            endpoint(
                k,
                true,
                Some("http://localhost.evil.example/v1"),
                Some("x".into()),
                provider_key
            )
            .is_err()
        );
        assert!(loopback("http://[::1]:8080/v1"));
        assert!(!loopback("http://127.0.0.1.evil.example/"));
        // Parsers disagree on where these hosts end, so neither counts.
        assert!(!loopback("http://attacker.example\\@127.0.0.1/v1"));
        assert!(!loopback("http://user@127.0.0.1/v1"));
        for url in [
            "http://attacker.example\\@127.0.0.1/v1",
            "https://user:pass@example.com/v1",
            "https://exa\tmple.com/v1",
        ] {
            let e = endpoint(k, true, Some(url), None, provider_key).unwrap_err();
            assert!(e.to_string().contains("not a base URL"), "{url}: {e}");
        }
    }
}
