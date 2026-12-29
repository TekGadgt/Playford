//! Claude, through Anthropic's official Rust SDK.
//!
//! The SDK is async; this adapter runs it on a small runtime of its own so the
//! [`Provider`] trait stays blocking. The request is built as the Messages API's JSON
//! (which the SDK's parameter types read), sent on the beta endpoint with server-side
//! refusal fallbacks, and the reply is streamed (the API requires it for long
//! answers) and read back from its JSON once complete. Blocks Playford does
//! not use (thinking, fallback markers) come back as [`Part::Opaque`] and are sent
//! back unchanged, so conversations stay append-only as the API requires.

use anthropic::types::beta::messages::MessageCreateParams;
use std::ops::ControlFlow;

use anthropic::{CallError, Client, ClientBuilder, StreamError};
use serde_json::{Value, json};

use crate::provider::{
    AiError, Delta, Message, OnDelta, Part, Provider, Request, Response, Role, Stop, Usage,
};
use anthropic::types::beta::messages::{BetaContentBlockDelta, BetaMessageStreamEvent};

/// Whether the model takes adaptive thinking (older ones take a token budget, or
/// nothing).
fn adaptive(model: &str) -> bool {
    const OLD: &[&str] = &[
        "claude-3",
        "claude-haiku-4-5",
        "claude-sonnet-4-5",
        "claude-opus-4-5",
        "claude-opus-4-1",
        "claude-opus-4-0",
        "claude-sonnet-4-0",
        "claude-opus-4-2",
        "claude-sonnet-4-2",
    ];
    !OLD.iter().any(|o| model.starts_with(o))
}

/// The default model: Claude Opus 5.6.
pub const DEFAULT_MODEL: &str = "claude-opus-5-6";

/// Anthropic's own API.
pub const OFFICIAL_URL: &str = "https://api.anthropic.com";

const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

pub struct Anthropic {
    client: Client,
    model: String,
    runtime: tokio::runtime::Runtime,
}

impl Anthropic {
    /// A client for Anthropic's API, with the key given or else the credentials the
    /// SDK finds (`ANTHROPIC_API_KEY`, an `ant auth login` profile, ...); or for
    /// another endpoint, with only the key given, so Anthropic credentials never go
    /// anywhere else.
    pub fn new(model: &str, key: Option<String>, base_url: Option<&str>) -> Result<Self, AiError> {
        let mut b = match base_url {
            Some(u) => Client::builder().base_url(u),
            // Pinned, so Anthropic credentials go only to Anthropic even when the
            // environment or a profile names another base URL.
            None => ClientBuilder::from_env().base_url(OFFICIAL_URL),
        };
        if let Some(k) = key {
            b = b.api_key(k);
        }
        let client = b.build().map_err(|e| AiError::NoCredentials {
            provider: "anthropic".into(),
            hint: format!("{e} (set ANTHROPIC_API_KEY, run `ant auth login`, or `playford ai login anthropic`)"),
        })?;
        Self::with_client(client, model)
    }

    /// An adapter over a client built elsewhere (a test's mock transport, say).
    pub fn with_client(client: Client, model: &str) -> Result<Self, AiError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| AiError::Transport(e.to_string()))?;
        Ok(Anthropic {
            client,
            model: model.to_string(),
            runtime,
        })
    }
}

fn block(part: &Part) -> Option<Value> {
    Some(match part {
        Part::Text { text } if text.is_empty() => return None,
        Part::Text { text } => json!({"type": "text", "text": text}),
        Part::Image { media_type, data } => json!({
            "type": "image",
            "source": {"type": "base64", "media_type": media_type, "data": data},
        }),
        Part::Pdf { data } => json!({
            "type": "document",
            "source": {"type": "base64", "media_type": "application/pdf", "data": data},
        }),
        Part::ToolCall { id, name, input } => {
            json!({"type": "tool_use", "id": id, "name": name, "input": input})
        }
        Part::ToolResult {
            id,
            content,
            is_error,
        } => json!({
            "type": "tool_result", "tool_use_id": id, "content": content, "is_error": is_error,
        }),
        Part::Opaque { provider, block } if provider == "anthropic" => block.clone(),
        Part::Opaque { .. } => return None,
    })
}

fn message(m: &Message) -> Value {
    let role = match m.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let content: Vec<Value> = m.content.iter().filter_map(block).collect();
    json!({"role": role, "content": content})
}

/// The Messages API request body for a request.
pub fn body(model: &str, r: &Request) -> Value {
    let mut b = json!({
        "model": model,
        "max_tokens": r.max_tokens,
        "messages": r.messages.iter().map(message).collect::<Vec<_>>(),
        "fallbacks": "default",
    });
    if !r.system.is_empty() {
        b["system"] = json!(r.system);
    }
    if !r.tools.is_empty() {
        b["tools"] = r
            .tools
            .iter()
            .map(|t| {
                json!({"name": t.name, "description": t.description, "input_schema": t.input_schema})
            })
            .collect();
    }
    let mut output = serde_json::Map::new();
    if let Some(e) = r.effort {
        output.insert("effort".into(), json!(e.name()));
    }
    if let Some(s) = &r.output_schema {
        output.insert("format".into(), json!({"type": "json_schema", "schema": s}));
    }
    if !output.is_empty() {
        b["output_config"] = Value::Object(output);
    }
    b
}

/// A reply, read from the Messages API's JSON. Only what comes after the last
/// fallback marker is the answer; what comes before is from a model that declined.
pub fn parse(v: &Value) -> Result<Response, AiError> {
    let blocks = v["content"]
        .as_array()
        .ok_or_else(|| AiError::Transport(format!("a reply without content: {v}")))?;
    let start = blocks
        .iter()
        .rposition(|b| b["type"] == "fallback")
        .unwrap_or(0);
    let mut content = Vec::new();
    for (i, b) in blocks.iter().enumerate() {
        let part = match b["type"].as_str() {
            _ if i < start => continue,
            Some("text") => Part::text(b["text"].as_str().unwrap_or_default()),
            Some("tool_use") => Part::ToolCall {
                id: b["id"].as_str().unwrap_or_default().to_string(),
                name: b["name"].as_str().unwrap_or_default().to_string(),
                input: b["input"].clone(),
            },
            _ => Part::Opaque {
                provider: "anthropic".into(),
                block: b.clone(),
            },
        };
        content.push(part);
    }
    let stop = match v["stop_reason"].as_str() {
        Some("end_turn") | Some("stop_sequence") => Stop::EndTurn,
        Some("tool_use") => Stop::ToolUse,
        Some("max_tokens") => Stop::MaxTokens,
        Some("refusal") => Stop::Refusal {
            explanation: v["stop_details"]["explanation"].as_str().map(String::from),
        },
        Some("schema_enforcement_failed") => Stop::SchemaFailed,
        Some(other) => Stop::Other {
            reason: other.to_string(),
        },
        None => Stop::Other {
            reason: "none given".into(),
        },
    };
    Ok(Response {
        model: v["model"].as_str().unwrap_or_default().to_string(),
        content,
        stop,
        usage: Usage {
            input_tokens: v["usage"]["input_tokens"].as_u64().unwrap_or(0),
            output_tokens: v["usage"]["output_tokens"].as_u64().unwrap_or(0),
        },
    })
}

fn call_error(e: CallError) -> AiError {
    match e {
        CallError::Api(e) => AiError::Api {
            status: Some(e.status().as_u16()),
            message: e.message().map_or_else(|| e.to_string(), String::from),
        },
        other => AiError::Transport(other.to_string()),
    }
}

fn stream_error(e: StreamError) -> AiError {
    match e {
        StreamError::Event(e) => AiError::Api {
            status: None,
            message: e.message().map_or_else(|| e.to_string(), String::from),
        },
        other => AiError::Transport(other.to_string()),
    }
}

impl Provider for Anthropic {
    fn id(&self) -> &str {
        "anthropic"
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn complete(&self, r: &Request) -> Result<Response, AiError> {
        self.send(r, None)
    }

    fn complete_watched(
        &self,
        r: &Request,
        watch: &mut dyn FnMut(Delta) -> ControlFlow<()>,
    ) -> Result<Response, AiError> {
        self.send(r, Some(watch))
    }
}

impl Anthropic {
    /// One call, its reply streamed: to `watch` as it arrives, if given.
    fn send(&self, r: &Request, mut watch: Option<&mut OnDelta<'_>>) -> Result<Response, AiError> {
        let mut b = body(&self.model, r);
        // Thinking is shown only to someone watching: summarized rather than the
        // default omitted. It changes what is shown, not what is billed.
        if watch.is_some() && adaptive(&self.model) {
            b["thinking"] = json!({"type": "adaptive", "display": "summarized"});
        }
        let params: MessageCreateParams = serde_json::from_value(b)
            .map_err(|e| AiError::Transport(format!("could not build the request: {e}")))?;
        let params = params.add_beta(FALLBACK_BETA);
        // Streamed even though only the whole message is wanted: the API refuses
        // unstreamed requests that may run past ten minutes, and the stream's
        // timeouts cover each wait for data rather than the whole reply.
        let reply = self.runtime.block_on(async {
            let mut stream = self
                .client
                .beta()
                .messages()
                .create_stream(params)
                .accumulate()
                .await
                .map_err(call_error)?;
            if let Some(watch) = watch.as_mut() {
                while let Some(event) = stream.try_next().await.map_err(stream_error)? {
                    if let BetaMessageStreamEvent::ContentBlockDelta(e) = &event {
                        // Output a fallback model replays was shown already.
                        if e.replayed == Some(true) {
                            continue;
                        }
                        let flow = match &e.delta {
                            BetaContentBlockDelta::Text(d) => watch(Delta::Text(&d.text)),
                            BetaContentBlockDelta::Thinking(d) if !d.thinking.is_empty() => {
                                watch(Delta::Thinking(&d.thinking))
                            }
                            _ => ControlFlow::Continue(()),
                        };
                        // Dropping the stream closes the connection.
                        if flow.is_break() {
                            return Err(AiError::Cancelled);
                        }
                    }
                }
            }
            stream.final_message().await.map_err(stream_error)
        })?;
        let v = serde_json::to_value(&reply)
            .map_err(|e| AiError::Transport(format!("could not read the reply: {e}")))?;
        parse(&v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Effort, ToolSpec};
    use anthropic::transport::mock::MockHttpClient;

    fn request() -> Request {
        let mut r = Request::new(
            "Be brief.",
            vec![
                Message::user("Hi"),
                Message::assistant(vec![
                    Part::Opaque {
                        provider: "anthropic".into(),
                        block: json!({"type": "thinking", "thinking": "", "signature": "s"}),
                    },
                    Part::Opaque {
                        provider: "openai".into(),
                        block: json!({"x": 1}),
                    },
                    Part::text("Hello"),
                ]),
                Message::user("Again"),
            ],
        );
        r.effort = Some(Effort::High);
        r.output_schema = Some(json!({"type": "object"}));
        r.tools.push(ToolSpec {
            name: "t".into(),
            description: "d".into(),
            input_schema: json!({"type": "object"}),
        });
        r
    }

    #[test]
    fn requests_are_built_for_the_messages_api() {
        let b = body(DEFAULT_MODEL, &request());
        assert_eq!(b["model"], DEFAULT_MODEL);
        assert_eq!(b["system"], "Be brief.");
        assert_eq!(b["fallbacks"], "default");
        assert_eq!(b["output_config"]["effort"], "high");
        assert_eq!(b["output_config"]["format"]["type"], "json_schema");
        assert_eq!(b["tools"][0]["name"], "t");
        // Its own thinking goes back unchanged; another provider's blocks do not.
        let assistant = &b["messages"][1]["content"];
        assert_eq!(assistant.as_array().unwrap().len(), 2);
        assert_eq!(assistant[0]["type"], "thinking");
        // The SDK accepts it.
        let _: MessageCreateParams = serde_json::from_value(b).unwrap();
    }

    #[test]
    fn replies_after_a_fallback_are_the_answer() {
        let v = json!({
            "model": "claude-opus-4-8",
            "content": [
                {"type": "text", "text": "declined"},
                {"type": "fallback", "model": "claude-opus-4-8"},
                {"type": "text", "text": "Sure."},
                {"type": "tool_use", "id": "c1", "name": "t", "input": {"a": 1}},
            ],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 10, "output_tokens": 5},
        });
        let r = parse(&v).unwrap();
        assert_eq!(r.text(), "Sure.");
        assert_eq!(r.tool_calls().count(), 1);
        assert_eq!(r.stop, Stop::ToolUse);
        assert_eq!(r.usage.total(), 15);
        assert!(matches!(r.content[0], Part::Opaque { .. }));
    }

    /// The events of a streamed reply with one text block.
    fn reply_events(text: &str) -> Vec<(&'static str, Value)> {
        vec![
            (
                "message_start",
                json!({"type": "message_start", "message": {
                "id": "m1", "type": "message", "role": "assistant", "model": DEFAULT_MODEL,
                "content": [], "stop_reason": null, "stop_sequence": null,
                "usage": {"input_tokens": 3, "output_tokens": 0}}}),
            ),
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 0,
                "content_block": {"type": "text", "text": ""}}),
            ),
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "text_delta", "text": text}}),
            ),
            (
                "content_block_stop",
                json!({"type": "content_block_stop", "index": 0}),
            ),
            (
                "message_delta",
                json!({"type": "message_delta",
                "delta": {"stop_reason": "end_turn", "stop_sequence": null},
                "usage": {"output_tokens": 4}}),
            ),
            ("message_stop", json!({"type": "message_stop"})),
        ]
    }

    #[test]
    fn a_call_goes_through_the_sdk() {
        let mock = MockHttpClient::new();
        mock.push_events(reply_events(r#"{"ok":true}"#));
        let client = Client::builder()
            .api_key("test")
            .max_retries(0)
            .http_client(mock.clone())
            .build()
            .unwrap();
        let p = Anthropic::with_client(client, DEFAULT_MODEL).unwrap();
        let r = p.complete(&request()).unwrap();
        assert_eq!(r.text(), r#"{"ok":true}"#);
        assert_eq!(r.stop, Stop::EndTurn);
        assert_eq!(r.usage.total(), 7);
        let sent = mock.requests();
        assert_eq!(sent.len(), 1);
        let seen = format!("{:?}", sent[0]);
        assert!(seen.contains(FALLBACK_BETA), "{seen}");
    }

    #[test]
    fn a_watched_reply_arrives_in_pieces_with_its_thinking_summarized() {
        let mock = MockHttpClient::new();
        let mut events = reply_events("done");
        events.insert(
            1,
            (
                "content_block_start",
                json!({"type": "content_block_start", "index": 0,
                "content_block": {"type": "thinking", "thinking": "", "signature": ""}}),
            ),
        );
        events.insert(
            2,
            (
                "content_block_delta",
                json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "thinking_delta", "thinking": "Hmm."}}),
            ),
        );
        events.insert(
            3,
            (
                "content_block_stop",
                json!({"type": "content_block_stop", "index": 0}),
            ),
        );
        // The text block is now the second.
        for e in &mut events[4..7] {
            e.1["index"] = json!(1);
        }
        mock.push_events(events);
        let client = Client::builder()
            .api_key("test")
            .max_retries(0)
            .http_client(mock.clone())
            .build()
            .unwrap();
        let p = Anthropic::with_client(client, DEFAULT_MODEL).unwrap();
        let mut seen = Vec::new();
        let r = p
            .complete_watched(&request(), &mut |d| {
                seen.push(format!("{d:?}"));
                ControlFlow::Continue(())
            })
            .unwrap();
        assert_eq!(r.text(), "done");
        assert_eq!(seen, ["Thinking(\"Hmm.\")", "Text(\"done\")"]);
        assert_eq!(
            mock.last_request().json()["thinking"],
            json!({"type": "adaptive", "display": "summarized"})
        );
        assert!(!adaptive("claude-haiku-4-5") && adaptive(DEFAULT_MODEL));
    }

    #[test]
    fn long_requests_are_streamed() {
        let mock = MockHttpClient::new();
        mock.push_events(reply_events("done"));
        let client = Client::builder()
            .api_key("test")
            .max_retries(0)
            .http_client(mock.clone())
            .build()
            .unwrap();
        let p = Anthropic::with_client(client, DEFAULT_MODEL).unwrap();
        let mut r = request();
        r.max_tokens = 64_000;
        assert_eq!(p.complete(&r).unwrap().text(), "done");
    }

    #[test]
    fn an_error_in_the_stream_says_what_happened() {
        let mock = MockHttpClient::new();
        let mut events = reply_events("partial");
        events.truncate(3);
        events.push((
            "error",
            json!({"type": "error",
            "error": {"type": "overloaded_error", "message": "Overloaded"}}),
        ));
        mock.push_events(events);
        let client = Client::builder()
            .api_key("test")
            .max_retries(0)
            .http_client(mock)
            .build()
            .unwrap();
        let p = Anthropic::with_client(client, DEFAULT_MODEL).unwrap();
        let e = p.complete(&request()).unwrap_err();
        assert_eq!(
            e,
            AiError::Api {
                status: None,
                message: "Overloaded".into()
            }
        );
    }

    #[test]
    fn api_errors_say_what_happened() {
        let mock = MockHttpClient::new();
        mock.push_json(
            400,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"bad thing"}}"#,
        );
        let client = Client::builder()
            .api_key("test")
            .max_retries(0)
            .http_client(mock)
            .build()
            .unwrap();
        let p = Anthropic::with_client(client, DEFAULT_MODEL).unwrap();
        let e = p.complete(&request()).unwrap_err();
        assert_eq!(
            e,
            AiError::Api {
                status: Some(400),
                message: "bad thing".into()
            }
        );
    }
}
