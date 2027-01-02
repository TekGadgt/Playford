//! What every model provider takes and gives back (DESIGN §7.6), independent of any
//! one company's API: a conversation, optional tools and an optional JSON schema for
//! the answer. Adapters translate this to their wire format and back.
//!
//! The trait is blocking for now; a streaming or async form can join it later without
//! changing the features, which only see [`Provider::complete`].

use std::fmt;
use std::ops::ControlFlow;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Who said something.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    User,
    Assistant,
}

/// One piece of a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Part {
    Text {
        text: String,
    },
    /// An image, base64-encoded.
    Image {
        media_type: String,
        data: String,
    },
    /// A PDF, base64-encoded.
    Pdf {
        data: String,
    },
    /// The model asks for a tool to be run.
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    /// What running a tool gave.
    ToolResult {
        id: String,
        content: String,
        #[serde(default)]
        is_error: bool,
    },
    /// A block only its own provider understands (a model's thinking, say), kept so
    /// the conversation can be sent back exactly as it was. Other providers leave it
    /// out.
    Opaque {
        provider: String,
        block: Value,
    },
}

impl Part {
    pub fn text(s: impl Into<String>) -> Part {
        Part::Text { text: s.into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: Vec<Part>,
}

impl Message {
    pub fn user(text: impl Into<String>) -> Message {
        Message {
            role: Role::User,
            content: vec![Part::text(text)],
        }
    }

    pub fn assistant(content: Vec<Part>) -> Message {
        Message {
            role: Role::Assistant,
            content,
        }
    }
}

/// A tool the model may call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    /// JSON Schema for the tool's input (an object schema).
    pub input_schema: Value,
}

/// How hard the model should think. Providers without the setting ignore it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Effort {
    pub fn name(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
        }
    }
}

/// One call to a model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub system: String,
    pub messages: Vec<Message>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolSpec>,
    /// A JSON Schema the answer's text must follow, when it is data rather than prose.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    pub max_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<Effort>,
}

impl Request {
    pub fn new(system: impl Into<String>, messages: Vec<Message>) -> Request {
        Request {
            system: system.into(),
            messages,
            tools: Vec::new(),
            output_schema: None,
            max_tokens: 16_000,
            effort: None,
        }
    }
}

/// Why the model stopped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "stop", rename_all = "snake_case")]
pub enum Stop {
    /// It finished.
    EndTurn,
    /// It wants tools run.
    ToolUse,
    /// It ran out of room (`max_tokens`).
    MaxTokens,
    /// It declined.
    Refusal {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        explanation: Option<String>,
    },
    /// Its answer did not fit the output schema; sending again may succeed.
    SchemaFailed,
    Other {
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

impl Usage {
    pub fn total(self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }
}

/// What the model said.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Response {
    /// The model that answered (which may be a fallback, not the one asked for).
    pub model: String,
    pub content: Vec<Part>,
    #[serde(flatten)]
    pub stop: Stop,
    pub usage: Usage,
}

impl Response {
    /// All its text, joined.
    pub fn text(&self) -> String {
        self.content
            .iter()
            .filter_map(|p| match p {
                Part::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }

    pub fn tool_calls(&self) -> impl Iterator<Item = (&str, &str, &Value)> {
        self.content.iter().filter_map(|p| match p {
            Part::ToolCall { id, name, input } => Some((id.as_str(), name.as_str(), input)),
            _ => None,
        })
    }

    /// A simple text answer, for tests and the mock provider.
    pub fn text_answer(model: &str, text: impl Into<String>) -> Response {
        Response {
            model: model.to_string(),
            content: vec![Part::text(text)],
            stop: Stop::EndTurn,
            usage: Usage::default(),
        }
    }
}

/// What can go wrong talking to a model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiError {
    /// No credentials were found.
    NoCredentials { provider: String, hint: String },
    /// The provider answered with an error.
    Api {
        status: Option<u16>,
        message: String,
    },
    /// The provider could not be reached, or the answer could not be read.
    Transport(String),
    /// The model declined.
    Refused(String),
    /// The model's answer was unusable even after repairs.
    Unusable(String),
    /// The run would go over its token budget.
    Budget { used: u64, limit: u64 },
    /// A replayed run asked for something that was not recorded.
    NotRecorded(String),
    /// The feature was asked for something it cannot do.
    Invalid(String),
    /// The run was stopped before it finished.
    Cancelled,
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::NoCredentials { provider, hint } => {
                write!(f, "no credentials for {provider}: {hint}")
            }
            AiError::Api {
                status: Some(s),
                message,
            } => write!(f, "the provider answered {s}: {message}"),
            AiError::Api {
                status: None,
                message,
            } => write!(f, "the provider answered with an error: {message}"),
            AiError::Transport(m) => write!(f, "could not talk to the provider: {m}"),
            AiError::Refused(m) => write!(f, "the model declined: {m}"),
            AiError::Unusable(m) => write!(f, "the model's answer could not be used: {m}"),
            AiError::Budget { used, limit } => write!(
                f,
                "stopped at the token budget: {used} tokens used or needed of {limit} (raise it with --max-tokens)"
            ),
            AiError::NotRecorded(m) => write!(f, "nothing was recorded for this request: {m}"),
            AiError::Invalid(m) => write!(f, "{m}"),
            AiError::Cancelled => write!(f, "stopped before it finished"),
        }
    }
}

impl std::error::Error for AiError {}

/// A model provider.
pub trait Provider {
    /// The provider's short name: "anthropic", "openai", "mock".
    fn id(&self) -> &str;
    /// The model asked for.
    fn model(&self) -> &str;
    fn complete(&self, request: &Request) -> Result<Response, AiError>;
    /// Like `complete`, giving `watch` each piece of the reply as it arrives, with the
    /// model's thinking summarized where the provider can show it. A provider that
    /// does not stream gives the whole text once it has it. When `watch` answers
    /// `Break`, the reply is dropped (the connection closed, so no more of it is
    /// made or billed) and the call ends in [`AiError::Cancelled`].
    fn complete_watched(
        &self,
        request: &Request,
        watch: &mut dyn FnMut(Delta) -> ControlFlow<()>,
    ) -> Result<Response, AiError> {
        let r = self.complete(request)?;
        let text = r.text();
        if !text.is_empty() && watch(Delta::Text(&text)).is_break() {
            return Err(AiError::Cancelled);
        }
        Ok(r)
    }
}

/// What is given each piece of a reply as it streams in, and answers whether to go
/// on.
pub type OnDelta<'a> = dyn for<'d> FnMut(Delta<'d>) -> ControlFlow<()> + 'a;

/// A piece of a reply as it streams in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delta<'a> {
    Text(&'a str),
    Thinking(&'a str),
}
