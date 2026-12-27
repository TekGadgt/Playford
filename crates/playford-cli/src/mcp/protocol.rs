//! The Model Context Protocol over standard input and output: JSON-RPC 2.0, one
//! message a line. Only what a tool server needs: `initialize`, `ping`,
//! `tools/list` and `tools/call`. It knows nothing about scores; a [`Server`] supplies
//! the tools, so this module can be replaced by the `rmcp` crate without touching
//! them.

use std::io::{self, BufRead, Read, Write};

use serde_json::{Value, json};

/// Protocol versions this server speaks, newest first.
pub const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// A tool, as `tools/list` gives it.
#[derive(Clone, Debug)]
pub struct ToolInfo {
    pub name: &'static str,
    pub title: &'static str,
    pub description: String,
    /// JSON Schema for the arguments; an object schema.
    pub input_schema: Value,
    /// Only reads.
    pub read_only: bool,
    /// May overwrite or lose what was there (beyond what undo restores).
    pub destructive: bool,
    /// Reaches outside the machine (an AI provider, say).
    pub open_world: bool,
}

/// What a tool call returns: text for the model, and whether it is an error the model
/// should see and correct (bad arguments, a command the score refuses).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolResult {
    pub text: String,
    pub is_error: bool,
}

impl ToolResult {
    pub fn ok(text: impl Into<String>) -> Self {
        ToolResult {
            text: text.into(),
            is_error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        ToolResult {
            text: text.into(),
            is_error: true,
        }
    }
}

/// What a tool server provides.
pub trait Server {
    fn name(&self) -> &str;
    fn version(&self) -> &str;
    /// Told to the client at `initialize`, for the model.
    fn instructions(&self) -> String;
    fn tools(&self) -> Vec<ToolInfo>;
    /// Runs a tool; `None` if there is no tool of that name.
    fn call(&mut self, name: &str, arguments: Value) -> Option<ToolResult>;
}

/// The longest message read, in bytes: room for a score as large as an import.
const MAX_LINE: usize = 64 << 20;

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// Serves requests from `input` until it ends, writing responses to `output`.
pub fn serve(server: &mut dyn Server, input: impl BufRead, output: impl Write) -> io::Result<()> {
    serve_with(server, input, output, MAX_LINE)
}

/// [`serve`], reading messages of at most `max` bytes.
fn serve_with(
    server: &mut dyn Server,
    mut input: impl BufRead,
    mut output: impl Write,
    max: usize,
) -> io::Result<()> {
    let mut buf = Vec::new();
    loop {
        buf.clear();
        // At most MAX_LINE bytes, then the rest of an overlong line is skipped.
        let n = (&mut input)
            .take(max as u64 + 1)
            .read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        let complete = buf.last() == Some(&b'\n');
        let too_long = buf.len() > max && !complete;
        if too_long {
            // Drain the rest, in bounded chunks.
            loop {
                let mut rest = Vec::new();
                let m = (&mut input).take(1 << 16).read_until(b'\n', &mut rest)?;
                if m == 0 || rest.last() == Some(&b'\n') {
                    break;
                }
            }
        }
        let line = match (too_long, std::str::from_utf8(&buf)) {
            (true, _) => Err(format!("the message is longer than {max} bytes")),
            (false, Err(_)) => Err("the message is not UTF-8".to_string()),
            (false, Ok(text)) => Ok(text),
        };
        let line = match line {
            Ok(text) if text.trim().is_empty() => continue,
            Ok(text) => text,
            Err(msg) => {
                writeln!(output, "{}", error(Value::Null, PARSE_ERROR, &msg))?;
                output.flush()?;
                continue;
            }
        };
        let replies = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) if !batch.is_empty() => {
                let out: Vec<Value> = batch.iter().filter_map(|m| handle(server, m)).collect();
                (!out.is_empty()).then_some(Value::Array(out))
            }
            Ok(message) => handle(server, &message),
            Err(e) => Some(error(Value::Null, PARSE_ERROR, &format!("not JSON: {e}"))),
        };
        if let Some(reply) = replies {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}

fn error(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The reply to one message; `None` for notifications and responses.
fn handle(server: &mut dyn Server, message: &Value) -> Option<Value> {
    let Some(obj) = message.as_object() else {
        return Some(error(
            Value::Null,
            INVALID_REQUEST,
            "not a JSON-RPC message",
        ));
    };
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        // A response to something we never send, or nonsense: no reply either way,
        // unless it has an ID we can answer.
        return obj
            .get("id")
            .filter(|_| obj.get("result").is_none() && obj.get("error").is_none())
            .map(|id| error(id.clone(), INVALID_REQUEST, "no method"));
    };
    // Notifications (no ID) are never answered.
    let id = obj.get("id")?.clone();
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str);
            let version = asked
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": {"tools": {"listChanged": false}},
                "serverInfo": {"name": server.name(), "version": server.version()},
                "instructions": server.instructions(),
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let tools: Vec<Value> = server
                .tools()
                .into_iter()
                .map(|t| {
                    json!({
                        "name": t.name,
                        "title": t.title,
                        "description": t.description,
                        "inputSchema": t.input_schema,
                        "annotations": {
                            "title": t.title,
                            "readOnlyHint": t.read_only,
                            "destructiveHint": t.destructive,
                            "openWorldHint": t.open_world,
                        },
                    })
                })
                .collect();
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => match params.get("name").and_then(Value::as_str) {
            None => Err((INVALID_PARAMS, "tools/call needs a tool name".to_string())),
            Some(name) => {
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                // A bug in a tool becomes that call's error, not the end of the session.
                let called = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    server.call(name, args)
                }))
                .unwrap_or_else(|_| {
                    Some(ToolResult::error(format!(
                        "internal error in {name}: Playford hit a bug and did not finish this call; use check_score or show_score to see where the score stands"
                    )))
                });
                match called {
                    Some(r) => Ok(json!({
                        "content": [{"type": "text", "text": r.text}],
                        "isError": r.is_error,
                    })),
                    None => Err((INVALID_PARAMS, format!("there is no tool named {name:?}"))),
                }
            }
        },
        other => Err((
            METHOD_NOT_FOUND,
            format!("method {other:?} is not supported"),
        )),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err((code, message)) => error(id, code, &message),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;

    impl Server for Echo {
        fn name(&self) -> &str {
            "echo"
        }
        fn version(&self) -> &str {
            "1"
        }
        fn instructions(&self) -> String {
            "Echoes.".into()
        }
        fn tools(&self) -> Vec<ToolInfo> {
            vec![ToolInfo {
                name: "echo",
                title: "Echo",
                description: "Says it back.".into(),
                input_schema: json!({"type": "object"}),
                read_only: true,
                destructive: false,
                open_world: false,
            }]
        }
        fn call(&mut self, name: &str, arguments: Value) -> Option<ToolResult> {
            (name == "echo").then(|| ToolResult::ok(arguments.to_string()))
        }
    }

    fn exchange(lines: &[&str]) -> Vec<Value> {
        let mut out = Vec::new();
        serve(&mut Echo, lines.join("\n").as_bytes(), &mut out).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn bad_bytes_and_long_lines_are_refused_without_ending_the_session() {
        let ping = |id: i64| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"ping"}}"#);
        let mut input = Vec::new();
        input.extend_from_slice(b"\xff\xfe not text\n");
        input.extend_from_slice(ping(1).as_bytes());
        input.push(b'\n');
        input.extend_from_slice(&[b'x'; 300]);
        input.push(b'\n');
        input.extend_from_slice(ping(2).as_bytes());
        input.push(b'\n');
        let mut out = Vec::new();
        serve_with(&mut Echo, &input[..], &mut out, 100).unwrap();
        let r: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(r.len(), 4, "{r:?}");
        assert_eq!(r[0]["error"]["message"], "the message is not UTF-8");
        assert_eq!(r[1]["id"], 1);
        assert_eq!(
            r[2]["error"]["message"],
            "the message is longer than 100 bytes"
        );
        assert_eq!(r[3]["id"], 2);
    }

    #[test]
    fn a_session_is_answered() {
        let r = exchange(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":"x","method":"tools/call","params":{"name":"echo","arguments":{"a":1}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"nope"}}"#,
            r#"{"jsonrpc":"2.0","id":5,"method":"resources/list"}"#,
            "not json",
        ]);
        assert_eq!(r.len(), 6, "{r:?}");
        assert_eq!(r[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(r[1]["result"]["tools"][0]["name"], "echo");
        assert_eq!(r[2]["id"], "x");
        assert_eq!(r[2]["result"]["content"][0]["text"], r#"{"a":1}"#);
        assert_eq!(r[2]["result"]["isError"], false);
        assert_eq!(r[3]["error"]["code"], INVALID_PARAMS);
        assert_eq!(r[4]["error"]["code"], METHOD_NOT_FOUND);
        assert_eq!(r[5]["error"]["code"], PARSE_ERROR);
    }

    #[test]
    fn an_unknown_version_gets_the_newest() {
        let r = exchange(&[
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}"#,
        ]);
        assert_eq!(r[0]["result"]["protocolVersion"], VERSIONS[0]);
    }
}
