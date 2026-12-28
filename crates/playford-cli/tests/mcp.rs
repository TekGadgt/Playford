//! `playford mcp`, driven as an MCP client drives it: JSON-RPC lines over stdio.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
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
        "playford-mcp-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d.canonicalize().unwrap())
}

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next: u64,
}

impl Client {
    fn start(root: &PathBuf) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_playford"))
            .args(["mcp", "--root"])
            .arg(root)
            // Backups stay in the test's folder (removed with it), never the user's data.
            .env("PLAYFORD_BACKUP_DIR", root.join(".backups"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut c = Client {
            child,
            input,
            output,
            next: 1,
        };
        let init = c.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "test", "version": "0"}}),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "playford", "{init}");
        writeln!(
            c.input,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        c
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.input, "{msg}").unwrap();
        self.input.flush().unwrap();
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"));
        assert_eq!(reply["id"], id);
        reply
    }

    /// Calls a tool; returns its text and whether it was an error.
    fn call(&mut self, name: &str, args: Value) -> (String, bool) {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}));
        let result = &r["result"];
        assert!(result.is_object(), "{r}");
        (
            result["content"][0]["text"].as_str().unwrap().to_string(),
            result["isError"].as_bool().unwrap(),
        )
    }

    fn ok(&mut self, name: &str, args: Value) -> String {
        let (text, err) = self.call(name, args);
        assert!(!err, "{name} failed: {text}");
        text
    }

    fn err(&mut self, name: &str, args: Value) -> String {
        let (text, err) = self.call(name, args);
        assert!(err, "{name} should fail: {text}");
        text
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn tools_are_listed_with_object_schemas() {
    let d = dir();
    let mut c = Client::start(&d.0);
    let r = c.request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    assert!(tools.len() >= 14);
    // The AI tools spend money, so they are offered only with --allow-ai.
    assert!(
        tools
            .iter()
            .all(|t| !t["name"].as_str().unwrap().starts_with("ai_"))
    );
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert!(t["description"].as_str().unwrap().len() > 20);
    }
    let guide = c.ok("guide", json!({"topic": "workflow"}));
    assert!(guide.contains("apply_chunk"));
    assert!(!guide.contains("ai_run"), "{guide}");
    assert!(c.ok("guide", json!({"topic": "ptf"})).contains("harmony"));
    assert!(
        c.ok("guide", json!({"topic": "commands"}))
            .contains("replace_bars")
    );
}

#[test]
fn a_session_keeps_each_file_as_it_was_before_its_first_save() {
    let d = dir();
    std::fs::write(
        d.0.join("song.ptf"),
        "ptf 1\npart flute \"Flute\"\nglobal 1: | time 4/4 |\nflute 1: | R |\n",
    )
    .unwrap();
    let mut c = Client::start(&d.0);
    let chunk = |n: &str| json!({"path": "song.ptf", "chunk": format!("part flute \"Flute\"\nflute 1: | {n}:1 |\n")});
    let out = c.ok("apply_chunk", chunk("C5"));
    assert!(out.contains("is kept at"), "{out}");
    let out = c.ok("apply_chunk", chunk("D5"));
    assert!(!out.contains("is kept at"), "{out}");
    let kept: Vec<std::path::PathBuf> = std::fs::read_dir(d.0.join(".backups"))
        .unwrap()
        .flat_map(|day| std::fs::read_dir(day.unwrap().path()).unwrap())
        .map(|f| f.unwrap().path())
        .collect();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let old = std::fs::read_to_string(&kept[0]).unwrap();
    assert!(old.contains("| R |") && !old.contains("C5"), "{old}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&kept[0]).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_score_is_written_previewed_undone_and_voiced() {
    let d = dir();
    let mut c = Client::start(&d.0);
    let made = c.ok(
        "new_score",
        json!({"path": "song.ptf", "parts": ["Flute", "Piano"], "bars": 2, "title": "Song"}),
    );
    assert!(made.contains("part flute \"Flute\""), "{made}");
    assert!(d.0.join("song.ptf").exists());

    // Write music with a chunk; it is saved at once.
    let out = c.ok(
        "apply_chunk",
        json!({"path": "song.ptf", "chunk": "part flute \"Flute\"\nflute 1-2: | C5:4 D5:4 E5:2 | G5:1 |\n"}),
    );
    assert!(out.contains("saved song.ptf"), "{out}");
    let saved = std::fs::read_to_string(d.0.join("song.ptf")).unwrap();
    assert!(saved.contains("E5:2"), "{saved}");
    // A file made this session had nothing before it to keep.
    assert!(!out.contains("is kept at"), "{out}");

    // A preview changes nothing until accepted.
    let shown = c.ok("show_score", json!({"path": "song.ptf", "ids": "full"}));
    let measure = shown
        .split("@m")
        .nth(1)
        .unwrap()
        .split(|ch: char| !ch.is_ascii_digit())
        .next()
        .unwrap()
        .to_string();
    let p = c.ok(
        "edit",
        json!({"path": "song.ptf", "preview": true, "commands":
            {"command": "set_tempo", "measure": {"id": measure.parse::<u64>().unwrap()},
             "tempo": {"beat": {"base": "quarter"}, "per_minute": 96}}}),
    );
    assert!(p.contains("preview 1"), "{p}");
    assert!(
        !std::fs::read_to_string(d.0.join("song.ptf"))
            .unwrap()
            .contains("96")
    );
    let a = c.ok("previews", json!({"path": "song.ptf", "action": "accept"}));
    assert!(a.contains("saved"), "{a}");
    assert!(
        std::fs::read_to_string(d.0.join("song.ptf"))
            .unwrap()
            .contains("96")
    );

    // Undo takes it away again, and saves that too.
    let u = c.ok("undo", json!({"path": "song.ptf"}));
    assert!(u.contains("undo:"), "{u}");
    assert!(
        !std::fs::read_to_string(d.0.join("song.ptf"))
            .unwrap()
            .contains("96")
    );

    // A refused edit says why and changes nothing.
    let e = c.err(
        "apply_chunk",
        json!({"path": "song.ptf", "chunk": "part flute \"Flute\"\nflute 1: | C5:4 |\n"}),
    );
    assert!(e.contains("chunk"), "{e}");

    // Harmony: write it, describe it, voice it into the piano.
    c.ok(
        "apply_chunk",
        json!({"path": "song.ptf", "chunk": "harmony 1-2: | C:2 G7:2 | C:1 |\n"}),
    );
    let words = c.ok("describe", json!({"path": "song.ptf", "bars": "1"}));
    assert!(
        words.contains("Harmony: C from beat 1, G 7 from beat 3."),
        "{words}"
    );
    let v = c.ok("voice", json!({"path": "song.ptf", "parts": ["Piano"]}));
    assert!(v.contains("added chord"), "{v}");
    let a = c.ok("analyze", json!({"path": "song.ptf"}));
    assert!(a.contains("G7"), "{a}");

    let nav = c.ok(
        "navigate",
        json!({"path": "song.ptf", "moves": ["next", "next"]}),
    );
    assert!(nav.contains("E 5"), "{nav}");

    let x = c.ok("export", json!({"path": "song.ptf"}));
    assert!(x.contains("song.musicxml"), "{x}");
    c.err("export", json!({"path": "song.ptf"}));
    c.ok("export", json!({"path": "song.ptf", "overwrite": true}));
    let x = c.ok("export", json!({"path": "song.ptf", "format": "svg"}));
    assert!(x.contains("song.svg"), "{x}");
    let back = c.ok(
        "import_musicxml",
        json!({"path": "song.musicxml", "output": "again.ptf"}),
    );
    assert!(back.contains("wrote again.ptf"), "{back}");
    assert!(
        c.ok("check_score", json!({"path": "again.ptf"}))
            .contains("ok")
    );
}

#[test]
fn files_outside_the_folder_are_refused() {
    let d = dir();
    let mut c = Client::start(&d.0);
    for path in [
        "../x.ptf",
        "/etc/x.ptf",
        "sub/../../x.ptf",
        "song.txt",
        "-",
        "",
    ] {
        let e = c.err("new_score", json!({"path": path, "parts": ["Flute"]}));
        assert!(!e.is_empty());
    }
    #[cfg(unix)]
    {
        let outside = dir();
        std::os::unix::fs::symlink(&outside.0, d.0.join("link")).unwrap();
        let e = c.err(
            "new_score",
            json!({"path": "link/x.ptf", "parts": ["Flute"]}),
        );
        assert!(e.contains("outside"), "{e}");
        assert!(!outside.0.join("x.ptf").exists());
        std::os::unix::fs::symlink(outside.0.join("gone.ptf"), d.0.join("dangling.ptf")).unwrap();
        let e = c.err(
            "new_score",
            json!({"path": "dangling.ptf", "parts": ["Flute"]}),
        );
        assert!(e.contains("outside") || e.contains("link"), "{e}");
        assert!(!outside.0.join("gone.ptf").exists());
        // A score name that links to another kind of file inside the folder.
        std::fs::write(d.0.join("notes.txt"), "SECRET=1\n").unwrap();
        std::os::unix::fs::symlink(d.0.join("notes.txt"), d.0.join("n.ptf")).unwrap();
        let e = c.err("show_score", json!({"path": "n.ptf"}));
        assert!(
            e.contains("not a .ptf file") && !e.contains("SECRET"),
            "{e}"
        );
    }
    c.ok("new_score", json!({"path": "a.ptf", "parts": ["Flute"]}));
    let e = c.err("new_score", json!({"path": "a.ptf", "parts": ["Oboe"]}));
    assert!(e.contains("already exists"), "{e}");
    let e = c.err("export", json!({"path": "a.ptf", "output": "a.ptf"}));
    assert!(e.contains("expected"), "{e}");
    // Exports do not replace a file unless asked.
    std::fs::write(d.0.join("pom.xml"), "<project/>").unwrap();
    let e = c.err("export", json!({"path": "a.ptf", "output": "pom.xml"}));
    assert!(e.contains("already exists"), "{e}");
    assert_eq!(
        std::fs::read_to_string(d.0.join("pom.xml")).unwrap(),
        "<project/>"
    );
    c.ok(
        "export",
        json!({"path": "a.ptf", "output": "pom.xml", "overwrite": true}),
    );
    let e = c.err("show_score", json!({"path": "a.ptf", "bogus": 1}));
    assert!(e.contains("bad arguments"), "{e}");
}

#[test]
fn a_file_changed_on_disk_is_read_again() {
    let d = dir();
    let mut c = Client::start(&d.0);
    c.ok(
        "new_score",
        json!({"path": "a.ptf", "parts": ["Flute"], "bars": 1}),
    );
    c.ok(
        "apply_chunk",
        json!({"path": "a.ptf", "chunk": "part flute \"Flute\"\nflute 1: | C5:1 |\n"}),
    );
    let text = std::fs::read_to_string(d.0.join("a.ptf")).unwrap();
    std::fs::write(d.0.join("a.ptf"), text.replace("C5:1", "D5:1")).unwrap();
    let shown = c.ok("show_score", json!({"path": "a.ptf", "ids": "none"}));
    assert!(
        shown.contains("changed on disk") && shown.contains("D5:1"),
        "{shown}"
    );
    // The history went with the old file.
    let e = c.err("undo", json!({"path": "a.ptf"}));
    assert!(!e.is_empty());
}
