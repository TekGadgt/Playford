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
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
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
        let key = keys::find(kind.id()).map(|(k, _)| k);
        let base = self.base_url.as_deref();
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
