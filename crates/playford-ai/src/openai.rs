//! OpenAI's models, and any server that speaks its Chat Completions API (llama.cpp,
//! Ollama, LM Studio, vLLM, ...), over blocking HTTP.
//!
//! Chat Completions rather than the Responses API because local servers implement it;
//! everything Playford sends (text, images, PDFs, tools, a JSON schema) fits it.

use std::ops::ControlFlow;
use std::time::Duration;

use serde_json::{Value, json};

use crate::provider::{
    AiError, Delta, Message, OnDelta, Part, Provider, Request, Response, Role, Stop, Usage,
};

/// The default model: GPT-6.2 Sol.
pub const DEFAULT_MODEL: &str = "gpt-6.2-sol";
pub const OPENAI_URL: &str = "https://api.openai.com/v1";

const ATTEMPTS: u32 = 3;

pub struct OpenAi {
    agent: ureq::Agent,
    base_url: String,
    model: String,
    key: Option<String>,
}

impl OpenAi {
    /// A client for `base_url` (OpenAI's own when `None`). Local servers usually need
    /// no key; OpenAI's does.
    pub fn new(model: &str, key: Option<String>, base_url: Option<&str>) -> Result<Self, AiError> {
        let base_url = base_url
            .unwrap_or(OPENAI_URL)
            .trim_end_matches('/')
            .to_string();
        if key.is_none() && base_url == OPENAI_URL {
            return Err(AiError::NoCredentials {
                provider: "openai".into(),
                hint: "set OPENAI_API_KEY or run `playford ai login openai`".into(),
            });
        }
        // Replies stream, so a long answer is not cut off by a limit on the whole call:
        // the budgets are for connecting, for the reply to start, and (generously)
        // for the streamed body.
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_send_request(Some(Duration::from_secs(120)))
            .timeout_recv_response(Some(Duration::from_secs(600)))
            .timeout_recv_body(Some(Duration::from_secs(3600)))
            .build()
            .into();
        Ok(OpenAi {
            agent,
            base_url,
            model: model.to_string(),
            key,
        })
    }

    fn official(&self) -> bool {
        self.base_url == OPENAI_URL
    }
}

fn data_url(media_type: &str, data: &str) -> String {
    format!("data:{media_type};base64,{data}")
}

fn messages(r: &Request, out: &mut Vec<Value>) {
    for m in &r.messages {
        match m.role {
            Role::User => user(m, out),
            Role::Assistant => out.push(assistant(m)),
        }
    }
}

fn user(m: &Message, out: &mut Vec<Value>) {
    // Tool results are messages of their own, and must come straight after the call.
    let mut parts = Vec::new();
    let mut only_text = true;
    for p in &m.content {
        match p {
            Part::ToolResult {
                id,
                content,
                is_error,
            } => {
                let content = if *is_error {
                    format!("Error: {content}")
                } else {
                    content.clone()
                };
                out.push(json!({"role": "tool", "tool_call_id": id, "content": content}));
            }
            Part::Text { text } => parts.push(json!({"type": "text", "text": text})),
            Part::Image { media_type, data } => {
                only_text = false;
                parts.push(
                    json!({"type": "image_url", "image_url": {"url": data_url(media_type, data)}}),
                );
            }
            Part::Pdf { data } => {
                only_text = false;
                parts.push(json!({"type": "file", "file": {
                    "filename": "score.pdf", "file_data": data_url("application/pdf", data),
                }}));
            }
            Part::ToolCall { .. } | Part::Opaque { .. } => {}
        }
    }
    if parts.is_empty() {
        return;
    }
    // Plain strings where possible: some local servers take nothing else.
    let content = if only_text {
        json!(
            parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n\n")
        )
    } else {
        Value::Array(parts)
    };
    out.push(json!({"role": "user", "content": content}));
}

fn assistant(m: &Message) -> Value {
    let text: String = m
        .content
        .iter()
        .filter_map(|p| match p {
            Part::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let calls: Vec<Value> = m
        .content
        .iter()
        .filter_map(|p| match p {
            Part::ToolCall { id, name, input } => Some(json!({
                "id": id, "type": "function",
                "function": {"name": name, "arguments": input.to_string()},
            })),
            _ => None,
        })
        .collect();
    let mut v = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
    if !calls.is_empty() {
        v["tool_calls"] = Value::Array(calls);
    }
    v
}

/// The Chat Completions request body. `official` is whether it goes to OpenAI itself,
/// whose newer parameters local servers may not know; `remote` is whether it goes to
/// another machine (OpenAI, or a service such as OpenRouter or Azure), which bills
/// by the token and so is asked for its usage, for the token budget.
pub fn body(model: &str, r: &Request, official: bool, remote: bool) -> Value {
    let mut msgs = Vec::new();
    if !r.system.is_empty() {
        msgs.push(json!({"role": "system", "content": r.system}));
    }
    messages(r, &mut msgs);
    let mut b = json!({"model": model, "messages": msgs, "stream": true});
    if remote {
        // Usage comes in a last chunk only when asked for. Services that speak the
        // API take the option; a server on this machine may not know it, and its
        // usage is free anyway.
        b["stream_options"] = json!({"include_usage": true});
    }
    if official {
        b["max_completion_tokens"] = json!(r.max_tokens);
        if let Some(e) = r.effort {
            b["reasoning_effort"] = json!(e.name());
        }
    } else {
        b["max_tokens"] = json!(r.max_tokens);
    }
    if !r.tools.is_empty() {
        b["tools"] = r
            .tools
            .iter()
            .map(|t| {
                json!({"type": "function", "function": {
                    "name": t.name, "description": t.description, "parameters": t.input_schema,
                }})
            })
            .collect();
    }
    if let Some(s) = &r.output_schema {
        // Not strict: strict mode wants every property required and no extras, which
        // Playford's schemas do not promise. The pipeline validates the answer itself.
        b["response_format"] = json!({"type": "json_schema", "json_schema": {
            "name": "answer", "schema": s, "strict": false,
        }});
    }
    b
}

/// A Chat Completions reply.
pub fn parse(v: &Value) -> Result<Response, AiError> {
    let choice = &v["choices"][0];
    let msg = &choice["message"];
    if !msg.is_object() {
        return Err(AiError::Transport(format!(
            "a reply without a message: {v}"
        )));
    }
    let mut content = Vec::new();
    if let Some(t) = msg["content"].as_str().filter(|t| !t.is_empty()) {
        content.push(Part::text(t));
    }
    for c in msg["tool_calls"].as_array().into_iter().flatten() {
        let args = c["function"]["arguments"].as_str().unwrap_or("{}");
        content.push(Part::ToolCall {
            id: c["id"].as_str().unwrap_or_default().to_string(),
            name: c["function"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_string(),
            input: serde_json::from_str(args).unwrap_or_else(|_| json!(args)),
        });
    }
    let refusal = msg["refusal"].as_str().map(String::from);
    let stop = match (choice["finish_reason"].as_str(), refusal) {
        (_, Some(r)) => Stop::Refusal {
            explanation: Some(r),
        },
        (Some("stop"), None) => Stop::EndTurn,
        (Some("tool_calls") | Some("function_call"), None) => Stop::ToolUse,
        (Some("length"), None) => Stop::MaxTokens,
        (Some("content_filter"), None) => Stop::Refusal { explanation: None },
        (Some(other), None) => Stop::Other {
            reason: other.to_string(),
        },
        (None, None) => Stop::EndTurn,
    };
    Ok(Response {
        model: v["model"].as_str().unwrap_or_default().to_string(),
        content,
        stop,
        usage: Usage {
            input_tokens: v["usage"]["prompt_tokens"].as_u64().unwrap_or(0),
            output_tokens: v["usage"]["completion_tokens"].as_u64().unwrap_or(0),
        },
    })
}

/// A reply that reports no usage is charged four bytes a token: of the request
/// sent (`sent` bytes) and of the reply.
fn charge_estimate(resp: &mut Response, sent: usize) {
    let u = &mut resp.usage;
    if u.input_tokens == 0 && u.output_tokens == 0 {
        let reply: usize = resp
            .content
            .iter()
            .map(|p| serde_json::to_string(p).map_or(0, |t| t.len()))
            .sum();
        u.input_tokens = (sent / 4) as u64;
        u.output_tokens = (reply / 4).max(1) as u64;
    }
}

fn retry_after(resp: &ureq::http::Response<ureq::Body>) -> Option<Duration> {
    let secs: f64 = resp
        .headers()
        .get("retry-after")?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    // "NaN" parses, and would panic in from_secs_f64.
    secs.is_finite()
        .then(|| Duration::from_secs_f64(secs.clamp(0.0, 30.0)))
}

impl Provider for OpenAi {
    fn id(&self) -> &str {
        "openai"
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

impl OpenAi {
    /// Sends a request. A service on another machine that reports no usage (some
    /// proxies leave it out) is charged an estimate instead, four bytes a token of
    /// the request and of the reply, so the token budget still holds.
    fn send(&self, r: &Request, watch: Option<&mut OnDelta<'_>>) -> Result<Response, AiError> {
        let mut resp = self.send_raw(r, watch)?;
        if !crate::config::loopback(&self.base_url) {
            let sent = body(&self.model, r, self.official(), true)
                .to_string()
                .len();
            charge_estimate(&mut resp, sent);
        }
        Ok(resp)
    }

    fn send_raw(
        &self,
        r: &Request,
        mut watch: Option<&mut OnDelta<'_>>,
    ) -> Result<Response, AiError> {
        let url = format!("{}/chat/completions", self.base_url);
        let remote = !crate::config::loopback(&self.base_url);
        let b = body(&self.model, r, self.official(), remote);
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut req = self.agent.post(&url);
            if let Some(k) = &self.key {
                req = req.header("Authorization", &format!("Bearer {k}"));
            }
            let mut resp = match req.send_json(&b) {
                Ok(resp) => resp,
                Err(e) if attempt < ATTEMPTS => {
                    log_retry(&e.to_string());
                    std::thread::sleep(Duration::from_secs(attempt as u64));
                    continue;
                }
                Err(e) => return Err(AiError::Transport(e.to_string())),
            };
            let status = resp.status().as_u16();
            if (status == 429 || status >= 500) && attempt < ATTEMPTS {
                let wait = retry_after(&resp).unwrap_or(Duration::from_secs(attempt as u64));
                log_retry(&format!("status {status}"));
                std::thread::sleep(wait);
                continue;
            }
            let streamed = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.starts_with("text/event-stream"));
            if streamed && (200..300).contains(&status) {
                let reader = resp
                    .body_mut()
                    .with_config()
                    .limit(64 * 1024 * 1024)
                    .reader();
                return parse(&gather_watched(
                    std::io::BufReader::new(reader),
                    watch.take(),
                )?);
            }
            // An error, or a server that does not stream: one JSON body.
            let text = resp
                .body_mut()
                .with_config()
                .limit(64 * 1024 * 1024)
                .read_to_string()
                .map_err(|e| AiError::Transport(e.to_string()))?;
            let v: Value = serde_json::from_str(&text).map_err(|_| {
                AiError::Transport(format!("status {status}, not JSON: {}", snippet(&text)))
            })?;
            if !(200..300).contains(&status) {
                let message = v["error"]["message"]
                    .as_str()
                    .map_or_else(|| snippet(&text), String::from);
                return Err(AiError::Api {
                    status: Some(status),
                    message,
                });
            }
            return parse(&v);
        }
    }
}

/// Reads a streamed reply (server-sent events of Chat Completions chunks) into the
/// shape of an unstreamed one, for [`parse`].
pub fn gather(input: impl std::io::BufRead) -> Result<Value, AiError> {
    gather_watched(input, None)
}

/// [`gather`], giving `watch` the text and any reasoning as they arrive.
fn gather_watched(
    input: impl std::io::BufRead,
    mut watch: Option<&mut OnDelta<'_>>,
) -> Result<Value, AiError> {
    let mut model = String::new();
    let mut text = String::new();
    let mut refusal: Option<String> = None;
    let mut finish: Option<String> = None;
    let mut usage = Value::Null;
    // Tool calls arrive in pieces, by index: id and name once, arguments in parts.
    let mut calls: Vec<(String, String, String)> = Vec::new();
    for line in input.lines() {
        let line = line.map_err(|e| AiError::Transport(e.to_string()))?;
        let Some(data) = line.strip_prefix("data:").map(str::trim) else {
            continue;
        };
        if data == "[DONE]" {
            break;
        }
        let chunk: Value = serde_json::from_str(data).map_err(|_| {
            AiError::Transport(format!(
                "a streamed chunk that is not JSON: {}",
                snippet(data)
            ))
        })?;
        if let Some(e) = chunk.get("error") {
            return Err(AiError::Api {
                status: None,
                message: e["message"]
                    .as_str()
                    .map_or_else(|| snippet(&e.to_string()), String::from),
            });
        }
        if let Some(m) = chunk["model"].as_str() {
            model = m.to_string();
        }
        if chunk["usage"].is_object() {
            usage = chunk["usage"].clone();
        }
        let Some(choice) = chunk["choices"].get(0) else {
            continue;
        };
        let delta = &choice["delta"];
        if let Some(t) = delta["content"].as_str() {
            text.push_str(t);
            if let Some(w) = watch.as_mut()
                && w(Delta::Text(t)).is_break()
            {
                return Err(AiError::Cancelled);
            }
        }
        // Local servers often stream the model's reasoning beside its answer.
        if let (Some(w), Some(t)) = (
            watch.as_mut(),
            delta["reasoning_content"]
                .as_str()
                .or_else(|| delta["reasoning"].as_str()),
        ) && w(Delta::Thinking(t)).is_break()
        {
            return Err(AiError::Cancelled);
        }
        if let Some(r) = delta["refusal"].as_str() {
            refusal.get_or_insert_with(String::new).push_str(r);
        }
        for c in delta["tool_calls"].as_array().into_iter().flatten() {
            let i = c["index"].as_u64().unwrap_or(calls.len() as u64) as usize;
            if i > 256 {
                return Err(AiError::Transport(
                    "too many tool calls in one reply".into(),
                ));
            }
            if calls.len() <= i {
                calls.resize(i + 1, Default::default());
            }
            if let Some(id) = c["id"].as_str() {
                calls[i].0 = id.to_string();
            }
            if let Some(n) = c["function"]["name"].as_str() {
                calls[i].1.push_str(n);
            }
            if let Some(a) = c["function"]["arguments"].as_str() {
                calls[i].2.push_str(a);
            }
        }
        if let Some(f) = choice["finish_reason"].as_str() {
            finish = Some(f.to_string());
        }
    }
    let tool_calls: Vec<Value> = calls
        .into_iter()
        .map(|(id, name, args)| {
            json!({"id": id, "type": "function", "function": {"name": name, "arguments": args}})
        })
        .collect();
    let mut message = json!({"role": "assistant", "content": text});
    if !tool_calls.is_empty() {
        message["tool_calls"] = json!(tool_calls);
    }
    if let Some(r) = refusal {
        message["refusal"] = json!(r);
    }
    Ok(json!({
        "model": model,
        "choices": [{"message": message, "finish_reason": finish}],
        "usage": usage,
    }))
}

fn log_retry(why: &str) {
    eprintln!("playford: retrying the OpenAI request ({why})");
}

fn snippet(s: &str) -> String {
    s.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Effort, ToolSpec};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    fn request() -> Request {
        let mut r = Request::new(
            "Be brief.",
            vec![
                Message::user("Look"),
                Message::assistant(vec![
                    Part::text("Calling."),
                    Part::ToolCall {
                        id: "c1".into(),
                        name: "t".into(),
                        input: json!({"a": 1}),
                    },
                ]),
                Message {
                    role: Role::User,
                    content: vec![
                        Part::ToolResult {
                            id: "c1".into(),
                            content: "done".into(),
                            is_error: false,
                        },
                        Part::Image {
                            media_type: "image/png".into(),
                            data: "AAAA".into(),
                        },
                    ],
                },
            ],
        );
        r.effort = Some(Effort::Low);
        r.output_schema = Some(json!({"type": "object"}));
        r.tools.push(ToolSpec {
            name: "t".into(),
            description: "d".into(),
            input_schema: json!({"type": "object"}),
        });
        r
    }

    #[test]
    fn requests_are_built_for_chat_completions() {
        let b = body(DEFAULT_MODEL, &request(), true, true);
        let m = b["messages"].as_array().unwrap();
        assert_eq!(m[0]["role"], "system");
        assert_eq!(m[1]["content"], "Look");
        assert_eq!(m[2]["tool_calls"][0]["function"]["arguments"], r#"{"a":1}"#);
        assert_eq!(m[3]["role"], "tool");
        assert_eq!(m[3]["tool_call_id"], "c1");
        assert_eq!(m[4]["content"][0]["type"], "image_url");
        assert_eq!(b["reasoning_effort"], "low");
        assert_eq!(b["max_completion_tokens"], 16_000);
        assert_eq!(b["response_format"]["json_schema"]["strict"], false);
        assert_eq!(b["tools"][0]["function"]["name"], "t");

        assert_eq!(b["stream_options"]["include_usage"], true);

        let local = body("llama", &request(), false, false);
        assert_eq!(local["max_tokens"], 16_000);
        assert!(local.get("reasoning_effort").is_none());
        assert!(local.get("stream_options").is_none());
        // A service on another machine (OpenRouter, say) is asked for its usage.
        let proxy = body("some/model", &request(), false, true);
        assert_eq!(proxy["stream_options"]["include_usage"], true);
        assert!(proxy.get("reasoning_effort").is_none());
    }

    #[test]
    fn a_reply_without_usage_is_charged_an_estimate() {
        let mut r = parse(&json!({
            "model": "m",
            "choices": [{"finish_reason": "stop", "message": {"content": "a reply of some length"}}],
        }))
        .unwrap();
        assert_eq!(r.usage.input_tokens + r.usage.output_tokens, 0);
        charge_estimate(&mut r, 4000);
        assert_eq!(r.usage.input_tokens, 1000);
        assert!(r.usage.output_tokens > 0);
        // Usage reported is kept.
        let mut r = parse(&json!({
            "model": "m",
            "choices": [{"finish_reason": "stop", "message": {"content": "x"}}],
            "usage": {"prompt_tokens": 7, "completion_tokens": 3},
        }))
        .unwrap();
        charge_estimate(&mut r, 4000);
        assert_eq!((r.usage.input_tokens, r.usage.output_tokens), (7, 3));
    }

    #[test]
    fn replies_are_read() {
        let r = parse(&json!({
            "model": "gpt-6.2-sol",
            "choices": [{"finish_reason": "tool_calls", "message": {
                "content": null,
                "tool_calls": [{"id": "c", "type": "function",
                    "function": {"name": "t", "arguments": "{\"x\":2}"}}],
            }}],
            "usage": {"prompt_tokens": 7, "completion_tokens": 3},
        }))
        .unwrap();
        assert_eq!(r.stop, Stop::ToolUse);
        assert_eq!(r.tool_calls().next().unwrap().2, &json!({"x": 2}));
        assert_eq!(r.usage.total(), 10);

        let refused = parse(&json!({"choices": [{"finish_reason": "stop",
            "message": {"content": null, "refusal": "no"}}]}))
        .unwrap();
        assert_eq!(
            refused.stop,
            Stop::Refusal {
                explanation: Some("no".into())
            }
        );
    }

    #[test]
    fn streamed_replies_are_gathered() {
        let sse = concat!(
            "data: {\"model\":\"gpt-6.2-sol\",\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"Two \"}}]}\n\n",
            ": a comment line\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"bars.\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c\",\"function\":{\"name\":\"t\",\"arguments\":\"{\\\"x\\\"\"}}]}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\":2}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\n\n",
            "data: [DONE]\n\n",
        );
        let r = parse(&gather(sse.as_bytes()).unwrap()).unwrap();
        assert_eq!(r.model, "gpt-6.2-sol");
        assert_eq!(r.text(), "Two bars.");
        assert_eq!(r.stop, Stop::ToolUse);
        assert_eq!(r.tool_calls().next().unwrap().2, &json!({"x": 2}));
        assert_eq!(r.usage.total(), 10);

        let mut seen = Vec::new();
        gather_watched(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"Let me see.\"}}]}\n\n\
             data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n"
                .as_bytes(),
            Some(&mut |d| {
                seen.push(format!("{d:?}"));
                ControlFlow::Continue(())
            }),
        )
        .unwrap();
        assert_eq!(seen, ["Thinking(\"Let me see.\")", "Text(\"Hi\")"]);
        let failed = gather("data: {\"error\":{\"message\":\"overloaded\"}}\n\n".as_bytes());
        assert!(
            matches!(failed, Err(AiError::Api { status: None, ref message }) if message == "overloaded"),
            "{failed:?}"
        );
    }

    #[test]
    fn a_streaming_server_is_read_as_it_streams() {
        let (url, server) = serve(vec![(
            200,
            "data: {\"model\":\"llama\",\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        )]);
        let p = OpenAi::new("llama", None, Some(&url)).unwrap();
        let r = p
            .complete(&Request::new("", vec![Message::user("hello")]))
            .unwrap();
        assert_eq!(r.text(), "Hi");
        assert_eq!(r.stop, Stop::EndTurn);
        let sent = server.join().unwrap();
        let body: Value = serde_json::from_str(sent[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["stream"], true);
        // A local server is not sent OpenAI's own stream options.
        assert!(body.get("stream_options").is_none(), "{body}");
    }

    /// A one-shot HTTP server: answers each connection with the next reply in turn,
    /// and hands back what it was sent.
    fn serve(replies: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                let mut len = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    head.push_str(&line);
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut buf = vec![0; len];
                reader.read_exact(&mut buf).unwrap();
                seen.push(head + &String::from_utf8(buf).unwrap());
                // Event streams for replies that look like one.
                let kind = if body.starts_with("data:") {
                    "text/event-stream"
                } else {
                    "application/json"
                };
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nRetry-After: 0\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
            seen
        });
        (url, handle)
    }

    #[test]
    fn a_local_server_is_called_and_busy_answers_are_retried() {
        let (url, server) = serve(vec![
            (503, r#"{"error":{"message":"busy"}}"#),
            (
                200,
                r#"{"model":"llama","choices":[{"finish_reason":"stop","message":{"content":"hi"}}]}"#,
            ),
        ]);
        let p = OpenAi::new("llama", None, Some(&url)).unwrap();
        let r = p
            .complete(&Request::new("", vec![Message::user("x")]))
            .unwrap();
        assert_eq!(r.text(), "hi");
        let seen = server.join().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].starts_with("POST /v1/chat/completions"));
        assert!(!seen[1].to_ascii_lowercase().contains("authorization"));
    }

    #[test]
    fn errors_carry_the_providers_message_and_keys_are_sent() {
        let (url, server) = serve(vec![(400, r#"{"error":{"message":"bad model"}}"#)]);
        let p = OpenAi::new("x", Some("sk-test".into()), Some(&url)).unwrap();
        let e = p
            .complete(&Request::new("", vec![Message::user("x")]))
            .unwrap_err();
        assert_eq!(
            e,
            AiError::Api {
                status: Some(400),
                message: "bad model".into()
            }
        );
        assert!(server.join().unwrap()[0].contains("Bearer sk-test"));
    }

    #[test]
    fn openai_itself_needs_a_key() {
        assert!(matches!(
            OpenAi::new(DEFAULT_MODEL, None, None),
            Err(AiError::NoCredentials { .. })
        ));
    }
}
