//! A feature's run: every call goes through a [`Session`], which keeps to the token
//! budget, logs, and turns "ask for JSON" into generate → validate → repair.

use std::cell::{Cell, RefCell};
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::log::Log;
use crate::provider::{AiError, Delta, Message, Provider, Request, Response, Stop, Usage};

/// What a watched session reports as it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'e> {
    /// A call to the model starts (the first is 1).
    Call { number: u32, model: &'e str },
    /// A piece of its reply.
    Delta(Delta<'e>),
    /// The call is done.
    Done(Usage),
    /// Its answer could not be used and goes back, for this reason.
    Repair(&'e str),
}

/// Something that watches a session.
type Watch = RefCell<Box<dyn FnMut(Event)>>;

/// A way to stop a run from another thread. Clones share one flag. A run told to
/// stop makes no more calls, and drops the reply streaming in, which closes its
/// connection: what the model had not yet written is neither made nor billed.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Cancel {
        Cancel::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

pub struct Session<'a> {
    provider: &'a dyn Provider,
    log: &'a Log,
    feature: String,
    run_id: String,
    budget: Option<u64>,
    used: Cell<Usage>,
    calls: Cell<u32>,
    watch: Option<Watch>,
    cancel: Option<Cancel>,
}

/// How many times a bad answer is sent back for correction.
pub const REPAIRS: usize = 2;

/// Schema keywords the providers' structured outputs refuse (Anthropic answers 400;
/// limits like these are checked after parsing instead). Empty when a schema is
/// fine to send.
pub fn schema_problems(schema: &Value) -> Vec<String> {
    const REFUSED: &[&str] = &[
        "minimum",
        "maximum",
        "exclusiveMinimum",
        "exclusiveMaximum",
        "multipleOf",
        "minLength",
        "maxLength",
        "maxItems",
        "uniqueItems",
        "minProperties",
        "maxProperties",
        "patternProperties",
        "if",
        "then",
        "else",
        "not",
    ];
    let mut out = Vec::new();
    fn walk(v: &Value, path: &str, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    // A property named like a keyword is not one.
                    let in_properties = path.ends_with("/properties");
                    if !in_properties && REFUSED.contains(&k.as_str()) {
                        out.push(format!("{path}/{k}"));
                    }
                    if !in_properties && k == "minItems" && x.as_u64().is_some_and(|n| n > 1) {
                        out.push(format!("{path}/minItems above 1"));
                    }
                    walk(x, &format!("{path}/{k}"), out);
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    walk(x, &format!("{path}/{i}"), out);
                }
            }
            _ => {}
        }
    }
    walk(schema, "", &mut out);
    out
}

impl<'a> Session<'a> {
    pub fn new(
        provider: &'a dyn Provider,
        log: &'a Log,
        feature: &str,
        budget: Option<u64>,
    ) -> Self {
        Session {
            provider,
            log,
            feature: feature.to_string(),
            run_id: crate::log::run_id(),
            budget,
            used: Cell::new(Usage::default()),
            calls: Cell::new(0),
            watch: None,
            cancel: None,
        }
    }

    /// The session, telling `watch` what happens as it happens: each call, its reply
    /// as it streams in, and answers sent back for repair.
    pub fn watched(mut self, watch: impl FnMut(Event) + 'static) -> Self {
        self.watch = Some(RefCell::new(Box::new(watch)));
        self
    }

    /// The session, stopping when `cancel` is cancelled.
    pub fn cancellable(mut self, cancel: Cancel) -> Self {
        self.cancel = Some(cancel);
        self
    }

    fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(Cancel::is_cancelled)
    }

    fn tell(&self, e: Event) {
        if let Some(w) = &self.watch {
            (w.borrow_mut())(e);
        }
    }

    pub fn provider(&self) -> &dyn Provider {
        self.provider
    }

    pub fn run_id(&self) -> &str {
        &self.run_id
    }

    pub fn used(&self) -> Usage {
        self.used.get()
    }

    pub fn calls(&self) -> u32 {
        self.calls.get()
    }

    fn entry(&self, kind: &str) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        m.insert("kind".into(), json!(kind));
        m.insert("run".into(), json!(self.run_id));
        m.insert("feature".into(), json!(self.feature));
        m.insert("provider".into(), json!(self.provider.id()));
        m.insert("model".into(), json!(self.provider.model()));
        m
    }

    /// One call, within the budget, logged. The request's input is estimated (a
    /// token per four bytes) and its `max_tokens` cut to what the budget has left,
    /// so even a first call cannot run far past it.
    pub fn call(&self, r: &Request) -> Result<Response, AiError> {
        if self.cancelled() {
            return Err(AiError::Cancelled);
        }
        let used = self.used.get().total();
        let mut clamped;
        let mut r = r;
        if let Some(limit) = self.budget {
            let input = serde_json::to_string(r).map_or(0, |s| s.len() as u64 / 4);
            let need = used.saturating_add(input);
            if need >= limit {
                return Err(AiError::Budget { used: need, limit });
            }
            let room = u32::try_from(limit - need).unwrap_or(u32::MAX);
            if room < r.max_tokens {
                clamped = r.clone();
                clamped.max_tokens = room;
                r = &clamped;
            }
        }
        let result = if self.watch.is_some() || self.cancel.is_some() {
            self.tell(Event::Call {
                number: self.calls.get() + 1,
                model: self.provider.model(),
            });
            let result = self.provider.complete_watched(r, &mut |d| {
                if let Some(w) = &self.watch {
                    (w.borrow_mut())(Event::Delta(d));
                }
                if self.cancelled() {
                    ControlFlow::Break(())
                } else {
                    ControlFlow::Continue(())
                }
            });
            if let Ok(resp) = &result {
                self.tell(Event::Done(resp.usage));
            }
            result
        } else {
            self.provider.complete(r)
        };
        self.calls.set(self.calls.get() + 1);
        let mut e = self.entry("call");
        e.insert("request".into(), json!(r));
        match &result {
            Ok(resp) => {
                let u = self.used.get();
                self.used.set(Usage {
                    input_tokens: u.input_tokens.saturating_add(resp.usage.input_tokens),
                    output_tokens: u.output_tokens.saturating_add(resp.usage.output_tokens),
                });
                e.insert("response".into(), json!(resp));
            }
            Err(err) => {
                e.insert("error".into(), json!(err.to_string()));
            }
        }
        self.log.write(Value::Object(e));
        result
    }

    /// A prose answer.
    pub fn text(&self, r: &Request) -> Result<String, AiError> {
        let resp = self.call(r)?;
        match resp.stop {
            Stop::Refusal { explanation } => Err(AiError::Refused(
                explanation.unwrap_or_else(|| "no reason was given".into()),
            )),
            Stop::MaxTokens if resp.text().trim().is_empty() => Err(AiError::Unusable(
                "the answer ran out of room before it began".into(),
            )),
            _ => Ok(resp.text()),
        }
    }

    /// An answer as data: the request is sent with `schema` as its output schema,
    /// the reply is parsed and passed to `check`, and a reply that fails either is
    /// sent back with what was wrong, up to [`REPAIRS`] times. The conversation only
    /// ever grows, as providers that check their history require.
    pub fn structured<T: DeserializeOwned>(
        &self,
        mut r: Request,
        schema: Value,
        check: impl Fn(&T) -> Result<(), String>,
    ) -> Result<T, AiError> {
        debug_assert_eq!(schema_problems(&schema), Vec::<String>::new());
        r.output_schema = Some(schema);
        let mut why = String::new();
        let mut tries = 0;
        while tries <= REPAIRS {
            tries += 1;
            let resp = self.call(&r)?;
            match &resp.stop {
                Stop::Refusal { explanation } => {
                    return Err(AiError::Refused(
                        explanation
                            .clone()
                            .unwrap_or_else(|| "no reason was given".into()),
                    ));
                }
                // The provider threw its answer away; asking again may work.
                Stop::SchemaFailed => {
                    why = "the answer did not fit the schema".into();
                    self.tell(Event::Repair(&why));
                    continue;
                }
                _ => {}
            }
            let text = resp.text();
            let parsed = serde_json::from_str::<T>(strip_fences(&text))
                .map_err(|e| format!("it is not valid JSON for the schema ({e})"))
                .and_then(|t| check(&t).map(|()| t));
            match parsed {
                Ok(t) => return Ok(t),
                Err(w) => {
                    why = if resp.stop == Stop::MaxTokens {
                        format!("{w}; it ran out of room (max_tokens)")
                    } else {
                        w
                    };
                    if tries <= REPAIRS {
                        self.tell(Event::Repair(&why));
                    }
                    r.messages.push(Message::assistant(resp.content));
                    r.messages.push(Message::user(format!(
                        "That answer could not be used: {why}. Reply again with the whole answer, corrected, as JSON only."
                    )));
                }
            }
        }
        Err(AiError::Unusable(why))
    }

    /// Logs how the run ended.
    pub fn finish(&self, outcome: Result<&Value, &AiError>) {
        let mut e = self.entry("outcome");
        e.insert("usage".into(), json!(self.used.get()));
        e.insert("calls".into(), json!(self.calls.get()));
        match outcome {
            Ok(v) => e.insert("outcome".into(), v.clone()),
            Err(err) => e.insert("error".into(), json!(err.to_string())),
        };
        self.log.write(Value::Object(e));
    }
}

/// The JSON inside a reply that wrapped it in a Markdown code fence anyway.
pub fn strip_fences(s: &str) -> &str {
    let t = s.trim();
    let Some(rest) = t.strip_prefix("```") else {
        return t;
    };
    let rest = rest.split_once('\n').map_or("", |(_, body)| body);
    rest.trim_end().strip_suffix("```").unwrap_or(rest).trim()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::Scripted;
    use crate::provider::{Part, Role};
    use serde::Deserialize;

    #[derive(Deserialize, Debug, PartialEq)]
    struct Answer {
        n: u32,
    }

    fn even(a: &Answer) -> Result<(), String> {
        if a.n.is_multiple_of(2) {
            Ok(())
        } else {
            Err(format!("{} is odd", a.n))
        }
    }

    #[test]
    fn bad_answers_are_sent_back_and_the_history_only_grows() {
        let p = Scripted::texts(&["not json", "```json\n{\"n\": 3}\n```", "{\"n\": 4}"]);
        let log = Log::off();
        let s = Session::new(&p, &log, "test", None);
        let r = Request::new("sys", vec![Message::user("give n")]);
        let a: Answer = s.structured(r, json!({"type": "object"}), even).unwrap();
        assert_eq!(a, Answer { n: 4 });
        let seen = p.requests();
        assert_eq!(seen.len(), 3);
        for w in seen.windows(2) {
            assert!(
                w[1].messages.starts_with(&w[0].messages),
                "history was edited"
            );
        }
        let last = seen[2].messages.last().unwrap();
        assert_eq!(last.role, Role::User);
        assert!(matches!(&last.content[0], Part::Text { text } if text.contains("3 is odd")));
        assert!(seen[0].output_schema.is_some());
    }

    #[test]
    fn a_cancelled_run_drops_the_reply_and_makes_no_more_calls() {
        let p = Scripted::texts(&["first", "never asked"]);
        let log = Log::off();
        let cancel = Cancel::new();
        let stop = cancel.clone();
        // Stopped while the first reply comes in: that reply is dropped.
        let s = Session::new(&p, &log, "test", None)
            .watched(move |e| {
                if matches!(e, Event::Delta(_)) {
                    stop.cancel();
                }
            })
            .cancellable(cancel);
        let r = Request::new("", vec![Message::user("n")]);
        assert!(matches!(s.text(&r), Err(AiError::Cancelled)));
        assert!(matches!(s.text(&r), Err(AiError::Cancelled)));
        assert_eq!(p.requests().len(), 1, "a second call was made");
    }

    #[test]
    fn repairs_give_up_and_refusals_stop_at_once() {
        let p = Scripted::texts(&["x", "y", "z", "never asked"]);
        let log = Log::off();
        let s = Session::new(&p, &log, "test", None);
        let r = Request::new("", vec![Message::user("n")]);
        let e = s
            .structured::<Answer>(r.clone(), json!({}), even)
            .unwrap_err();
        assert!(matches!(e, AiError::Unusable(_)));
        assert_eq!(s.calls(), 3);

        let refusing = Scripted::new(vec![Ok(Response {
            stop: Stop::Refusal {
                explanation: Some("nope".into()),
            },
            ..Response::text_answer("m", "")
        })]);
        let s = Session::new(&refusing, &log, "test", None);
        assert_eq!(
            s.structured::<Answer>(r, json!({}), even).unwrap_err(),
            AiError::Refused("nope".into())
        );
    }

    #[test]
    fn the_budget_stops_further_calls_and_calls_are_logged() {
        let mut reply = Response::text_answer("m", "{\"n\": 1}");
        reply.usage = Usage {
            input_tokens: 80,
            output_tokens: 40,
        };
        let p = Scripted::new(vec![Ok(reply.clone()), Ok(reply)]);
        let dir = std::env::temp_dir().join(format!("playford-log-{}", crate::log::run_id()));
        let log = Log::at(&dir);
        let s = Session::new(&p, &log, "test", Some(100));
        let r = Request::new("", vec![Message::user("n")]);
        let e = s.structured::<Answer>(r, json!({}), even).unwrap_err();
        assert!(
            matches!(e, AiError::Budget { used, limit: 100 } if used >= 120),
            "{e:?}"
        );
        assert_eq!(s.calls(), 1);
        // Even the first call was asked for no more than the budget had room for.
        assert!(p.requests()[0].max_tokens < 100);

        let file = std::fs::read_dir(&dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let text = std::fs::read_to_string(&file).unwrap();
        let line: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
        assert_eq!(line["feature"], "test");
        assert_eq!(line["response"]["usage"]["input_tokens"], 80);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fences_are_stripped() {
        assert_eq!(strip_fences("```json\n{}\n```"), "{}");
        assert_eq!(strip_fences(" {} "), "{}");
        assert_eq!(strip_fences("```\n[1]\n```\n"), "[1]");
    }
}

#[cfg(test)]
mod watch_tests {
    use super::*;
    use crate::mock::Scripted;
    use std::rc::Rc;

    #[test]
    fn a_watched_session_tells_each_call_its_reply_and_each_repair() {
        let p = Scripted::texts(&["not json", "{\"a\": 1}"]);
        let log = Log::off();
        let seen: Rc<RefCell<Vec<String>>> = Rc::default();
        let s = seen.clone();
        let session = Session::new(&p, &log, "test", None).watched(move |e| {
            s.borrow_mut().push(match e {
                Event::Call { number, .. } => format!("call {number}"),
                Event::Delta(Delta::Text(t)) => format!("text {t}"),
                Event::Delta(Delta::Thinking(t)) => format!("thinking {t}"),
                Event::Done(_) => "done".into(),
                Event::Repair(why) => format!("repair {}", &why[..14]),
            })
        });
        let v: Value = session
            .structured(
                Request::new("s", vec![Message::user("u")]),
                json!({"type": "object"}),
                |_: &Value| Ok(()),
            )
            .unwrap();
        assert_eq!(v["a"], 1);
        assert_eq!(
            *seen.borrow(),
            [
                "call 1",
                "text not json",
                "done",
                "repair it is not vali",
                "call 2",
                "text {\"a\": 1}",
                "done"
            ]
        );
    }
}
