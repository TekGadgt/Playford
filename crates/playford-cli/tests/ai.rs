//! `playford ai` and the MCP AI tools, answered from cassettes: no test calls a real
//! model, and none reads the keychain or the user's own keys.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "playford-ai-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d.canonicalize().unwrap())
}

/// The binary, with the environment of a machine that has no keys, logging into `d`.
fn command(d: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_playford"));
    c.current_dir(d);
    for v in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "ANTHROPIC_PROFILE",
        "OPENAI_API_KEY",
        "PLAYFORD_ANTHROPIC_API_KEY",
        "PLAYFORD_OPENAI_API_KEY",
        "PLAYFORD_PROVIDER",
        "PLAYFORD_MODEL",
        "PLAYFORD_BASE_URL",
        "PLAYFORD_RECORD",
        "PLAYFORD_REPLAY",
        "PLAYFORD_LOG",
    ] {
        c.env_remove(v);
    }
    c.env("PLAYFORD_NO_KEYCHAIN", "1")
        .env("PLAYFORD_LOG_DIR", d.join("logs"))
        .env("PLAYFORD_BACKUP_DIR", d.join("backups"))
        .env("PLAYFORD_ENV_FILE", d.join("env"));
    c
}

fn run(d: &Path, args: &[&str]) -> Output {
    command(d).args(args).output().unwrap()
}

fn ok(d: &Path, args: &[&str]) -> (String, String) {
    let o = run(d, args);
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    );
    assert!(o.status.success(), "{args:?} failed:\n{out}\n{err}");
    (out, err)
}

fn song(d: &Path) {
    ok(
        d,
        &[
            "new",
            "song.ptf",
            "--part",
            "Piano:treble,bass",
            "--bars",
            "2",
            "--key",
            "G major",
        ],
    );
}

fn cassette(d: &Path, texts: &[&str]) -> PathBuf {
    let path = d.join("answers.jsonl");
    let lines: Vec<String> = texts
        .iter()
        .map(|t| {
            json!({"response": {
                "model": "claude-opus-5-6",
                "content": [{"type": "text", "text": t}],
                "stop": "end_turn",
                "usage": {"input_tokens": 1200, "output_tokens": 30},
            }})
            .to_string()
        })
        .collect();
    std::fs::write(&path, lines.join("\n")).unwrap();
    path
}

fn log_lines(d: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    for f in std::fs::read_dir(d.join("logs")).unwrap() {
        let text = std::fs::read_to_string(f.unwrap().path()).unwrap();
        out.extend(
            text.lines()
                .map(|l| serde_json::from_str::<Value>(l).unwrap()),
        );
    }
    out
}

#[test]
fn features_are_listed() {
    let d = dir();
    let (out, _) = ok(&d.0, &["ai", "list"]);
    assert!(out.contains("ask"), "{out}");
    assert!(out.contains("question"), "{out}");
    let (json, _) = ok(&d.0, &["ai", "list", "--json"]);
    let v: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v[0]["id"], "ask");
    assert_eq!(v[0]["changes_score"], false);
}

#[test]
fn questions_are_answered_with_the_score_as_context_and_logged() {
    let d = dir();
    song(&d.0);
    let c = cassette(&d.0, &["It is in G major.\u{1b}[31m"]);
    let (out, err) = ok(
        &d.0,
        &[
            "ai",
            "ask",
            "song.ptf",
            "What",
            "key?",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(out.starts_with("It is in G major."), "{out}");
    // A model's text cannot drive the terminal.
    assert!(!out.contains('\u{1b}'), "{out:?}");
    assert!(err.contains("1 call, 1200 tokens in, 30 out"), "{err}");

    let log = log_lines(&d.0);
    let call = log.iter().find(|l| l["kind"] == "call").unwrap();
    assert_eq!(call["feature"], "ask");
    let sent = call["request"]["messages"][0]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(sent.contains("<score ptf>"), "{sent}");
    assert!(sent.contains("What key?"), "{sent}");
    assert!(
        call["request"]["system"]
            .as_str()
            .unwrap()
            .contains("4.=60")
    );
    let outcome = log.iter().find(|l| l["kind"] == "outcome").unwrap();
    assert_eq!(outcome["usage"]["output_tokens"], 30);
    assert!(outcome["time"].as_str().unwrap().ends_with('Z'));
}

#[test]
fn the_budget_and_bad_arguments_are_refused() {
    let d = dir();
    song(&d.0);
    let c = cassette(&d.0, &["one"]);
    let o = run(
        &d.0,
        &[
            "ai",
            "run",
            "ask",
            "song.ptf",
            "-a",
            "question=hi",
            "--replay",
            c.to_str().unwrap(),
            "--max-tokens",
            "0",
        ],
    );
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("token budget"));

    let o = run(
        &d.0,
        &[
            "ai",
            "run",
            "nope",
            "song.ptf",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(String::from_utf8_lossy(&o.stderr).contains("\"nope\" is not a feature"));

    let o = run(
        &d.0,
        &[
            "ai",
            "run",
            "ask",
            "song.ptf",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(String::from_utf8_lossy(&o.stderr).contains("ask needs a question"));

    // Logging off writes nothing.
    let before = log_lines(&d.0).len();
    let o = command(&d.0)
        .env("PLAYFORD_LOG", "off")
        .args([
            "ai",
            "run",
            "ask",
            "song.ptf",
            "-a",
            "question=hi",
            "--replay",
        ])
        .arg(&c)
        .output()
        .unwrap();
    assert!(o.status.success());
    assert_eq!(log_lines(&d.0).len(), before);
}

#[test]
fn status_says_where_keys_are_without_showing_them() {
    let d = dir();
    let (out, _) = ok(&d.0, &["ai", "status"]);
    assert!(out.contains("anthropic: no key"), "{out}");
    assert!(
        out.contains("default: anthropic, model claude-opus-5-6"),
        "{out}"
    );
    assert!(out.contains("keychain: off"), "{out}");

    let o = command(&d.0)
        .env("OPENAI_API_KEY", "sk-secret-value")
        .args(["ai", "status"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("openai: a key, from the OPENAI_API_KEY environment variable"),
        "{out}"
    );
    assert!(out.contains("default: openai, model gpt-6.2-sol"), "{out}");
    assert!(!out.contains("sk-secret"), "{out}");

    // With the keychain off, login refuses rather than writing the key anywhere.
    let mut child = command(&d.0)
        .args(["ai", "login", "openai"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "sk-test").unwrap();
    let o = child.wait_with_output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("keychain is turned off"));
}

#[test]
fn mcp_runs_features_from_its_own_environment() {
    let d = dir();
    song(&d.0);
    let c = cassette(&d.0, &["Two bars of rests."]);
    let mut child = command(&d.0)
        .args(["mcp", "--root", ".", "--allow-ai", "--ai-budget", "1500"])
        .env("PLAYFORD_REPLAY", &c)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(input, "{msg}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    ask(
        1,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": "test", "version": "0"}}),
    );
    let guide = ask(
        20,
        "tools/call",
        json!({"name": "guide", "arguments": {"topic": "workflow"}}),
    );
    assert!(
        guide["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("ai_run")
    );
    let list = ask(
        2,
        "tools/call",
        json!({"name": "ai_features", "arguments": {}}),
    );
    assert!(
        list["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("ask")
    );
    let r = ask(
        3,
        "tools/call",
        json!({"name": "ai_run", "arguments": {
            "path": "song.ptf", "feature": "ask", "args": {"question": "What is here?"}, "bars": "1"}}),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert!(text.starts_with("Two bars of rests."), "{text}");
    assert!(text.contains("replay claude-opus-5-6: 1 call"), "{text}");
    let r = ask(
        4,
        "tools/call",
        json!({"name": "ai_run", "arguments": {"path": "../x.ptf", "feature": "ask"}}),
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    // ai_run is marked as reaching outside the machine.
    let list = ask(5, "tools/list", json!({}));
    let run = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "ai_run")
        .unwrap()
        .clone();
    assert_eq!(run["annotations"]["openWorldHint"], true);
    // The session budget (1500) is nearly spent: the next run is refused.
    let r = ask(
        6,
        "tools/call",
        json!({"name": "ai_run", "arguments": {
            "path": "song.ptf", "feature": "ask", "args": {"question": "Again?"}}}),
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    assert!(
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("budget"),
        "{r}"
    );
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn keys_and_settings_can_come_from_the_settings_file() {
    let d = dir();
    let file = d.0.join("env");
    std::fs::write(
        &file,
        "# Playford settings\nexport OPENAI_API_KEY=\"sk-file-secret\"\nPLAYFORD_MODEL=gpt-file\nHOME=/nope\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let o = run(&d.0, &["ai", "status"]);
    let out = String::from_utf8_lossy(&o.stdout);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        out.contains("openai: a key, from OPENAI_API_KEY in "),
        "{out}"
    );
    assert!(out.contains("default: openai, model gpt-file"), "{out}");
    assert!(out.contains("(read)"), "{out}");
    assert!(err.contains("HOME is not a Playford setting"), "{err}");
    assert!(!err.contains("chmod"), "{err}");
    assert!(!format!("{out}{err}").contains("sk-file"), "{out}{err}");

    // The environment wins over the file.
    let o = command(&d.0)
        .env("PLAYFORD_MODEL", "gpt-env")
        .args(["ai", "status"])
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("model gpt-env"), "{out}");

    // A file others can read is still used, with a warning.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let o = run(&d.0, &["ai", "status"]);
        assert!(String::from_utf8_lossy(&o.stderr).contains("chmod 600"));
    }
}

#[test]
fn harmony_is_analyzed_into_a_preview_and_applied_on_request() {
    let d = dir();
    std::fs::write(
        d.0.join("prog.ptf"),
        "ptf 1\npart p \"Piano\" clefs treble bass\nglobal 1-2: | time 4/4 key C major | |\n\
         p.1 1-2: | <C4 E4 G4>:2 <C#4 E4 G4>:2 | <A3 D4 F4>:1 |\np.2 1-2: | C3:2 A2:2 | D3:1 |\n",
    )
    .unwrap();
    let answer = json!({"summary": "C major, tonicizing ii.", "spans": [
        {"bar": 1, "beat": "1", "symbol": "C", "roman": "I", "key": "C major", "function": "tonic",
         "confidence": 95, "rationale": "The tonic triad."},
        {"bar": 1, "beat": "3", "symbol": "A7", "roman": "V7/ii", "key": "C major", "function": "dominant",
         "confidence": 85, "rationale": "Its C sharp leads to D."},
        {"bar": 2, "beat": "1", "symbol": "Dm", "roman": "ii", "key": "C major", "function": "predominant",
         "confidence": 90, "rationale": "The chord A7 points to."},
    ]})
    .to_string();
    let c = cassette(&d.0, &[&answer]);
    let replay = c.to_str().unwrap();
    let before = std::fs::read_to_string(d.0.join("prog.ptf")).unwrap();
    let (out, err) = ok(
        &d.0,
        &["ai", "run", "harmony", "prog.ptf", "--replay", replay],
    );
    assert!(out.contains("A7  V7/ii in C major"), "{out}");
    assert!(err.contains("Nothing was saved"), "{err}");
    assert_eq!(
        std::fs::read_to_string(d.0.join("prog.ptf")).unwrap(),
        before
    );

    ok(
        &d.0,
        &[
            "ai", "run", "harmony", "prog.ptf", "--replay", replay, "--apply",
        ],
    );
    let saved = std::fs::read_to_string(d.0.join("prog.ptf")).unwrap();
    assert!(saved.contains("V7/ii"), "{saved}");
    assert!(saved.contains("Its C sharp leads to D."), "{saved}");
}

#[test]
fn a_melody_is_harmonized_into_a_preview_with_voiced_notes() {
    let d = dir();
    std::fs::write(
        d.0.join("tune.ptf"),
        "ptf 1\npart vln \"Violin\"\npart pno \"Piano\" clefs treble bass\n\
         global 1-2: | time 4/4 key C major | |\n\
         vln 1-2: | E5:2 D5:2 | C5:1 |\npno.1 1-2: | R | R |\npno.2 1-2: | R | R |\n",
    )
    .unwrap();
    let answer = json!({"summary": "A short close in C.", "spans": [
        {"bar": 1, "beat": "1", "symbol": "C", "roman": "I", "key": "C major", "function": "tonic",
         "rationale": "The melody's E sits in the tonic."},
        {"bar": 1, "beat": "3", "symbol": "G7", "roman": "V7", "key": "C major", "function": "dominant",
         "rationale": "D over the dominant leads home."},
        {"bar": 2, "beat": "1", "symbol": "C", "roman": "I", "key": "C major", "function": "tonic",
         "cadence": "authentic", "rationale": "The cadence."},
    ]})
    .to_string();
    let c = cassette(&d.0, &[&answer]);
    let replay = c.to_str().unwrap();
    let (out, err) = ok(
        &d.0,
        &["ai", "run", "harmonize", "tune.ptf", "--replay", replay],
    );
    assert!(out.contains("G7  V7 in C major"), "{out}");
    assert!(out.contains("Voiced into Piano (4 voices"), "{out}");
    assert!(err.contains("Nothing was saved"), "{err}");

    ok(
        &d.0,
        &[
            "ai",
            "run",
            "harmonize",
            "tune.ptf",
            "--replay",
            replay,
            "--apply",
        ],
    );
    let saved = std::fs::read_to_string(d.0.join("tune.ptf")).unwrap();
    assert!(saved.contains("harmony 1-2"), "{saved}");
    assert!(!saved.contains("pno.2 1-2: | R | R |"), "{saved}");
}

/// A duo, and a cassette with two suggestions for a third bar.
fn duo_suggestions(d: &Path) -> PathBuf {
    std::fs::write(
        d.join("duo.ptf"),
        "ptf 1\npart vln \"Violin\"\npart vc \"Cello\" clefs bass\n\
         global 1-2: | time 4/4 key C major | |\n\
         vln 1-2: | E5:2 D5:2 | C5:1 |\nvc 1-2: | C3:2 G2:2 | C3:1 |\n",
    )
    .unwrap();
    let answer = json!({"alternatives": [
        {"title": "Up", "description": "It climbs.", "music": "violin 3: | E5:2 F5:2 |\ncello 3: | C3:2 D3:2 |"},
        {"title": "Down", "description": "It falls.", "music": "violin 3: | B4:2 A4:2 |\ncello 3: | G2:2 F2:2 |"},
    ]})
    .to_string();
    cassette(d, &[&answer])
}

#[test]
fn suggestions_are_shown_kept_and_chosen() {
    let d = dir();
    let c = duo_suggestions(&d.0);
    let replay = c.to_str().unwrap();
    let base = [
        "ai",
        "run",
        "suggest",
        "duo.ptf",
        "-a",
        "count=1",
        "-a",
        "alternatives=2",
        "--replay",
        replay,
    ];
    let before = std::fs::read_to_string(d.0.join("duo.ptf")).unwrap();
    let (out, err) = ok(&d.0, &base);
    assert!(
        out.contains("1. Up: It climbs.") && out.contains("2. Down"),
        "{out}"
    );
    assert!(out.contains("added bar 3"), "{out}");
    assert!(out.contains("added F5"), "{out}");
    assert!(err.contains("Nothing was saved"), "{err}");
    assert_eq!(
        std::fs::read_to_string(d.0.join("duo.ptf")).unwrap(),
        before
    );

    // --apply needs --choose, and says so before anything is spent.
    let o = run(&d.0, &[&base[..], &["--apply"]].concat());
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("--choose N"));

    // Kept, each in its own file, and applied later.
    ok(&d.0, &[&base[..], &["--proposal", "idea.json"]].concat());
    assert!(d.0.join("idea-1.json").exists() && d.0.join("idea-2.json").exists());
    ok(&d.0, &["run", "duo.ptf", "idea-2.json"]);
    let (saved, _) = ok(&d.0, &["show", "duo.ptf"]);
    assert!(saved.contains("| C5:1 | B4:2 A4:2 |"), "{saved}");

    // Or chosen and applied at once.
    std::fs::write(d.0.join("duo.ptf"), &before).unwrap();
    ok(&d.0, &[&base[..], &["--apply", "--choose", "1"]].concat());
    let (saved, _) = ok(&d.0, &["show", "duo.ptf"]);
    assert!(saved.contains("| C5:1 | E5:2 F5:2 |"), "{saved}");
    std::fs::write(d.0.join("duo.ptf"), &before).unwrap();
    let o = run(&d.0, &[&base[..], &["--choose", "3"]].concat());
    assert!(String::from_utf8_lossy(&o.stderr).contains("only 2"));
}

#[test]
fn mcp_opens_each_suggestion_as_a_preview() {
    let d = dir();
    let c = duo_suggestions(&d.0);
    let mut child = command(&d.0)
        .args(["mcp", "--root", ".", "--allow-ai"])
        .env("PLAYFORD_REPLAY", &c)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |id: u64, method: &str, params: Value| -> Value {
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(input, "{msg}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap()
    };
    ask(
        1,
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {},
               "clientInfo": {"name": "test", "version": "0"}}),
    );
    let args = json!({"count": 1, "alternatives": 2});
    let r = ask(
        2,
        "tools/call",
        json!({"name": "ai_run", "arguments": {"path": "duo.ptf", "feature": "suggest", "args": args, "apply": true}}),
    );
    assert_eq!(r["result"]["isError"], true, "{r}");
    let r = ask(
        3,
        "tools/call",
        json!({"name": "ai_run", "arguments": {"path": "duo.ptf", "feature": "suggest", "args": args}}),
    );
    let text = r["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(r["result"]["isError"], false, "{r}");
    assert!(
        text.contains("preview 1:") && text.contains("preview 2:"),
        "{text}"
    );
    assert!(text.contains("reject the others"), "{text}");
    drop(input);
    child.wait().unwrap();
}

#[test]
fn verbose_runs_show_each_call_and_repair_as_they_happen() {
    let d = dir();
    let c = duo_suggestions(&d.0);
    // A first answer with one idea too few, then the cassette's two.
    let good = std::fs::read_to_string(&c).unwrap();
    let short = json!({"response": {
        "model": "claude-opus-5-6",
        "content": [{"type": "text", "text": "{\"alternatives\": []}\u{1b}[31m"}],
        "stop": "end_turn",
        "usage": {"input_tokens": 1200, "output_tokens": 30},
    }})
    .to_string();
    std::fs::write(&c, format!("{short}\n{good}")).unwrap();
    let (_, err) = ok(
        &d.0,
        &[
            "ai",
            "run",
            "suggest",
            "duo.ptf",
            "-a",
            "count=1",
            "-a",
            "alternatives=2",
            "--replay",
            c.to_str().unwrap(),
            "--verbose",
        ],
    );
    assert!(err.contains("--- call 1 to claude-opus-5-6 ---"), "{err}");
    assert!(err.contains("[answer]\n{\"alternatives\": []}"), "{err}");
    assert!(
        !err.contains('\u{1b}'),
        "model text reaches the terminal escaped: {err}"
    );
    assert!(
        err.contains("Sent back for repair: it is not valid JSON"),
        "{err}"
    );
    assert!(err.contains("--- call 2 to"), "{err}");
    assert!(err.contains("--- 1200 tokens in, 30 out ---"), "{err}");
}

#[test]
fn a_piece_is_planned_kept_edited_and_written() {
    let d = dir();
    ok(&d.0, &["new", "duo.ptf"]);
    let plan = json!({
        "title": "Little Duo",
        "summary": "Two short phrases.",
        "parts": [
            {"name": "Violin", "instrument": "violin", "role": "melody"},
            {"name": "Cello", "instrument": "cello", "role": "bass"}
        ],
        "time": "3/4", "key": "D major", "tempo": "4=96",
        "sections": [
            {"name": "A", "bars": 2, "character": "Plain.",
             "chords": [{"bar": 1, "beat": "1", "symbol": "D"}, {"bar": 2, "beat": "1", "symbol": "A7"}]},
            {"name": "B", "bars": 2, "character": "It ends.",
             "chords": [{"bar": 1, "beat": "1", "symbol": "G"}, {"bar": 2, "beat": "1", "symbol": "D"}]}
        ]
    });
    // The plan only, kept in a file.
    let c = cassette(&d.0, &[&plan.to_string()]);
    let (out, err) = ok(
        &d.0,
        &[
            "ai",
            "run",
            "compose",
            "duo.ptf",
            "-a",
            "prompt=a little duo",
            "-a",
            "stage=plan",
            "--data",
            "plan.json",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(out.contains("1. A, bars 1 to 2: Plain."), "{out}");
    assert!(err.contains("wrote the data to plan.json"), "{err}");
    let (shown, _) = ok(&d.0, &["show", "duo.ptf"]);
    assert!(!shown.contains("part "), "{shown}");

    // Edited, and written from: no new plan.
    let kept = std::fs::read_to_string(d.0.join("plan.json")).unwrap();
    std::fs::write(
        d.0.join("plan.json"),
        kept.replace("Little Duo", "Small Duo"),
    )
    .unwrap();
    let a = json!({"description": "Opens.", "music": "violin 1-2: | F#5:2 A5:4 | E5:4 C#5:4 G5:4 |\ncello 1-2: | D3:2. | A2:2. |"});
    let b = json!({"description": "Ends.", "music": "violin 3-4: | B5:2 D5:4 | F#5:2. |\ncello 3-4: | G2:2. | D3:2. |"});
    let c = cassette(&d.0, &[&a.to_string(), &b.to_string()]);
    let (out, _) = ok(
        &d.0,
        &[
            "ai",
            "run",
            "compose",
            "duo.ptf",
            "-a",
            "plan=@plan.json",
            "--apply",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(out.contains("Section 2 (B), bars 3 to 4: Ends."), "{out}");
    let (shown, _) = ok(&d.0, &["show", "duo.ptf"]);
    assert!(shown.contains("title \"Small Duo\""), "{shown}");
    assert!(
        shown.contains("| F#5:2 A5:4 | E5:4 C#5:4 G5:4 | B5:2 D5:4 | F#5:2. |"),
        "{shown}"
    );
    assert!(shown.contains("harmony 1-4:"), "{shown}");

    // Now the score has parts: compose wants the part to write, before anything is spent.
    let o = run(
        &d.0,
        &[
            "ai",
            "run",
            "compose",
            "duo.ptf",
            "-a",
            "prompt=more",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(String::from_utf8_lossy(&o.stderr).contains("say which part"));
}

#[test]
fn a_part_is_added_to_a_score_and_applied() {
    let d = dir();
    std::fs::write(
        d.0.join("duo.ptf"),
        "ptf 1\npart vln \"Violin\"\npart vc \"Cello\" instrument \"cello\" clefs bass\n\
         global 1-2: | time 4/4 key C major | |\n\
         vln 1-2: | E5:1 | F5:1 |\nvc 1-2: | C3:1 | F2:1 |\n",
    )
    .unwrap();
    let viola = json!({"description": "Inner.", "music": "viola 1-2: | G4:1 | A4:1 |"}).to_string();
    let c = cassette(&d.0, &[&viola, &viola]);
    let (out, _) = ok(
        &d.0,
        &[
            "ai",
            "run",
            "compose",
            "duo.ptf",
            "-a",
            "prompt=an inner line",
            "-a",
            "part=Viola",
            "--apply",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(out.contains("Added Viola in bars 1 to 2:"), "{out}");
    let (shown, _) = ok(&d.0, &["show", "duo.ptf"]);
    let parts: Vec<&str> = shown.lines().filter(|l| l.starts_with("part ")).collect();
    assert!(parts[1].contains("\"Viola\""), "{shown}");
    assert!(shown.contains("| G4:1 | A4:1 |"), "{shown}");
}

#[test]
fn a_piece_is_written_and_accepted_a_section_at_a_time() {
    let d = dir();
    ok(&d.0, &["new", "duo.ptf"]);
    let plan = json!({
        "title": "Little Duo", "summary": "Two phrases.",
        "parts": [
            {"name": "Violin", "instrument": "violin", "role": "melody"},
            {"name": "Cello", "instrument": "cello", "role": "bass"}
        ],
        "time": "3/4", "key": "D major", "tempo": "4=96",
        "sections": [
            {"name": "A", "bars": 2, "character": "Plain.",
             "chords": [{"bar": 1, "beat": "1", "symbol": "D"}, {"bar": 2, "beat": "1", "symbol": "A7"}]},
            {"name": "B", "bars": 2, "character": "It ends.",
             "chords": [{"bar": 1, "beat": "1", "symbol": "G"}, {"bar": 2, "beat": "1", "symbol": "D"}]}
        ]
    });
    std::fs::write(d.0.join("plan.json"), plan.to_string()).unwrap();
    let a = json!({"description": "Opens.", "music": "violin 1-2: | F#5:2 A5:4 | E5:4 C#5:4 G5:4 |\ncello 1-2: | D3:2. | A2:2. |"});
    let c = cassette(&d.0, &[&a.to_string()]);
    let (out, _) = ok(
        &d.0,
        &[
            "ai",
            "run",
            "compose",
            "duo.ptf",
            "-a",
            "plan=@plan.json",
            "-a",
            "sections=1",
            "--apply",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(out.contains("Still to write: section 2 (B)."), "{out}");
    let b = json!({"description": "Ends.", "music": "violin 3-4: | B5:2 D5:4 | F#5:2. |\ncello 3-4: | G2:2. | D3:2. |"});
    let c = cassette(&d.0, &[&b.to_string()]);
    let (out, _) = ok(
        &d.0,
        &[
            "ai",
            "run",
            "compose",
            "duo.ptf",
            "-a",
            "plan=@plan.json",
            "--apply",
            "--replay",
            c.to_str().unwrap(),
        ],
    );
    assert!(out.contains("Section 2 (B), bars 3 to 4: Ends."), "{out}");
    let (shown, _) = ok(&d.0, &["show", "duo.ptf"]);
    assert!(
        shown.contains("| F#5:2 A5:4 | E5:4 C#5:4 G5:4 | B5:2 D5:4 | F#5:2. |"),
        "{shown}"
    );
}
