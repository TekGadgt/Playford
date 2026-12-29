//! Providers that never touch the network: one scripted in code, and a recorder and
//! replayer of real runs ("cassettes": JSON lines of `{request, response}`).

use std::collections::VecDeque;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::provider::{AiError, Provider, Request, Response};

/// Answers from a list, in order, and keeps what it was asked.
pub struct Scripted {
    model: String,
    replies: Mutex<VecDeque<Result<Response, AiError>>>,
    seen: Mutex<Vec<Request>>,
}

impl Scripted {
    pub fn new(replies: Vec<Result<Response, AiError>>) -> Scripted {
        Scripted {
            model: "mock".into(),
            replies: Mutex::new(replies.into()),
            seen: Mutex::new(Vec::new()),
        }
    }

    /// Answers each call with these texts in turn.
    pub fn texts(texts: &[&str]) -> Scripted {
        Scripted::new(
            texts
                .iter()
                .map(|t| Ok(Response::text_answer("mock", *t)))
                .collect(),
        )
    }

    pub fn requests(&self) -> Vec<Request> {
        self.seen.lock().unwrap().clone()
    }
}

impl Provider for Scripted {
    fn id(&self) -> &str {
        "mock"
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn complete(&self, r: &Request) -> Result<Response, AiError> {
        self.seen.lock().unwrap().push(r.clone());
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Err(AiError::NotRecorded("the script has run out".into())))
    }
}

/// One recorded call. A cassette written by hand may leave `request` out: that entry
/// answers whatever is asked next.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Request>,
    pub response: Response,
}

/// Passes calls to another provider and appends each to a cassette.
pub struct Recorder {
    inner: Box<dyn Provider>,
    path: PathBuf,
}

impl Recorder {
    pub fn new(inner: Box<dyn Provider>, path: impl Into<PathBuf>) -> Recorder {
        Recorder {
            inner,
            path: path.into(),
        }
    }
}

impl Provider for Recorder {
    fn id(&self) -> &str {
        self.inner.id()
    }

    fn model(&self) -> &str {
        self.inner.model()
    }

    fn complete(&self, r: &Request) -> Result<Response, AiError> {
        self.complete_watched(r, &mut |_| std::ops::ControlFlow::Continue(()))
    }

    fn complete_watched(
        &self,
        r: &Request,
        watch: &mut dyn FnMut(crate::provider::Delta) -> std::ops::ControlFlow<()>,
    ) -> Result<Response, AiError> {
        let resp = self.inner.complete_watched(r, watch)?;
        let entry = Entry {
            request: Some(r.clone()),
            response: resp.clone(),
        };
        let line = serde_json::to_string(&entry).expect("entries serialize") + "\n";
        crate::log::open_private_append(&self.path)
            .and_then(|mut f| f.write_all(line.as_bytes()))
            .map_err(|e| {
                AiError::Invalid(format!("could not record to {}: {e}", self.path.display()))
            })?;
        Ok(resp)
    }
}

/// Answers from a cassette: each entry once, the first unused one whose request is
/// exactly the one asked (or that names no request).
pub struct Replayer {
    model: String,
    entries: Mutex<Vec<Option<Entry>>>,
}

impl Replayer {
    pub fn open(path: &Path) -> Result<Replayer, AiError> {
        let text = fs::read_to_string(path)
            .map_err(|e| AiError::Invalid(format!("could not read {}: {e}", path.display())))?;
        Replayer::parse(&text)
            .map_err(|e| AiError::Invalid(format!("{} is not a cassette: {e}", path.display())))
    }

    pub fn parse(text: &str) -> Result<Replayer, String> {
        let mut entries = Vec::new();
        for (i, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let e: Entry =
                serde_json::from_str(line).map_err(|e| format!("line {}: {e}", i + 1))?;
            entries.push(Some(e));
        }
        let model = entries
            .iter()
            .flatten()
            .next()
            .map_or("replay".into(), |e| e.response.model.clone());
        Ok(Replayer {
            model,
            entries: Mutex::new(entries),
        })
    }
}

impl Provider for Replayer {
    fn id(&self) -> &str {
        "replay"
    }

    fn model(&self) -> &str {
        &self.model
    }

    fn complete(&self, r: &Request) -> Result<Response, AiError> {
        let mut entries = self.entries.lock().unwrap();
        let slot = entries.iter_mut().find(|e| {
            e.as_ref()
                .is_some_and(|e| e.request.as_ref().is_none_or(|q| q == r))
        });
        match slot.and_then(Option::take) {
            Some(e) => Ok(e.response),
            None => Err(AiError::NotRecorded(
                "the request differs from every one left in the cassette (record it again)".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Message;

    #[test]
    fn recorded_runs_replay_exactly() {
        let dir = std::env::temp_dir().join(format!("playford-cassette-{}", crate::log::run_id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.jsonl");
        let rec = Recorder::new(Box::new(Scripted::texts(&["one", "two"])), &path);
        let a = Request::new("s", vec![Message::user("a")]);
        let b = Request::new("s", vec![Message::user("b")]);
        rec.complete(&a).unwrap();
        rec.complete(&b).unwrap();

        let play = Replayer::open(&path).unwrap();
        assert_eq!(play.complete(&b).unwrap().text(), "two");
        assert_eq!(play.complete(&a).unwrap().text(), "one");
        assert!(matches!(play.complete(&a), Err(AiError::NotRecorded(_))));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn entries_without_requests_answer_anything() {
        let play = Replayer::parse(
            r#"{"response":{"model":"m","content":[{"type":"text","text":"hi"}],"stop":"end_turn","usage":{"input_tokens":1,"output_tokens":1}}}"#,
        )
        .unwrap();
        let r = Request::new("", vec![Message::user("anything")]);
        assert_eq!(play.complete(&r).unwrap().text(), "hi");
    }
}
