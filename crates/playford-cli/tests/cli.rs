//! The playford binary, run as a user would.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A temporary folder, removed when the test ends.
struct Dir(PathBuf);

impl std::ops::Deref for Dir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn dir() -> Dir {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!(
        "playford-cli-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    Dir(d)
}

fn playford(args: &[&str], cwd: &PathBuf) -> Output {
    Command::new(env!("CARGO_BIN_EXE_playford"))
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}

fn ok(args: &[&str], cwd: &PathBuf) -> String {
    let out = playford(args, cwd);
    assert!(
        out.status.success(),
        "{args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn fails(args: &[&str], cwd: &PathBuf) -> String {
    let out = playford(args, cwd);
    assert!(!out.status.success(), "{args:?} should fail");
    String::from_utf8(out.stderr).unwrap()
}

fn new_song(d: &PathBuf) {
    ok(
        &[
            "new",
            "song.ptf",
            "--part",
            "Flute",
            "--part",
            "Piano:treble,bass",
            "--bars",
            "2",
            "--time",
            "3/4",
            "--key",
            "G major",
        ],
        d,
    );
}

#[test]
fn new_show_and_check() {
    let d = dir();
    new_song(&d);
    let shown = ok(&["show", "song.ptf"], &d);
    assert!(
        shown.contains("global 1-2:  | time 3/4 key G major | |"),
        "{shown}"
    );
    assert!(shown.contains("piano.2 1-2: | R | R |"), "{shown}");
    let checked = ok(&["check", "song.ptf"], &d);
    assert!(checked.contains("2 part(s), 3 staff(s), 2 bar(s)"));
    assert!(fails(&["new", "song.ptf"], &d).contains("already exists"));
}

#[test]
fn run_saves_and_reports_changes() {
    let d = dir();
    new_song(&d);
    std::fs::write(
        d.join("cmds.json"),
        r#"{"label": "opening", "commands": [
            {"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1}},"value":{"base":"half"},"pitches":["D5"]},
            {"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1,"beat":"3"}},"value":{"base":"quarter"},"pitches":["E5","G5"]}]}"#,
    )
    .unwrap();
    let out = ok(&["run", "song.ptf", "cmds.json"], &d);
    assert_eq!(
        out,
        "Flute, bar 1, beat 1: added D5 half\nFlute, bar 1, beat 3: added chord E5 G5 quarter\n"
    );
    let shown = ok(&["show", "song.ptf", "--part", "flute", "--bars", "1"], &d);
    assert!(shown.contains("flute 1:  | D5:2 <E5 G5>:4 |"), "{shown}");
}

#[test]
fn failed_commands_change_nothing() {
    let d = dir();
    new_song(&d);
    let before = std::fs::read_to_string(d.join("song.ptf")).unwrap();
    std::fs::write(
        d.join("bad.json"),
        r#"[{"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1}},"value":{"base":"half"},"pitches":["D5"]},
            {"command":"write_event","at":{"position":{"part":{"name":"Oboe"},"measure":1}},"value":{"base":"half"},"pitches":["D5"]}]"#,
    )
    .unwrap();
    let err = fails(&["run", "song.ptf", "bad.json"], &d);
    assert!(err.starts_with("command 2:"), "{err}");
    assert_eq!(std::fs::read_to_string(d.join("song.ptf")).unwrap(), before);
}

#[test]
fn apply_chunks_with_dry_run_and_output() {
    let d = dir();
    new_song(&d);
    let before = std::fs::read_to_string(d.join("song.ptf")).unwrap();
    std::fs::write(
        d.join("c.ptf"),
        "part flute \"Flute\"\nflute 2: | G5:4 A5:8 B5:8 C6:4 |\n",
    )
    .unwrap();
    let out = ok(&["apply", "song.ptf", "c.ptf", "--dry-run"], &d);
    assert_eq!(out.lines().count(), 4);
    assert_eq!(std::fs::read_to_string(d.join("song.ptf")).unwrap(), before);

    let json = ok(
        &["apply", "song.ptf", "c.ptf", "-o", "out.ptf", "--json"],
        &d,
    );
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["changes"].as_array().unwrap().len(), 4);
    assert_eq!(std::fs::read_to_string(d.join("song.ptf")).unwrap(), before);
    assert!(
        ok(&["show", "out.ptf", "--part", "Flute"], &d).contains("| R | G5:4 A5:8 B5:8 C6:4 |")
    );

    std::fs::write(
        d.join("bad.ptf"),
        "part flute \"Flute\"\nflute 2: | G5:4 |\n",
    )
    .unwrap();
    let err = fails(&["apply", "song.ptf", "bad.ptf"], &d);
    assert!(err.starts_with("bad.ptf:2:"), "{err}");
    assert!(err.contains("hint: the bar is short by a half"), "{err}");
}

#[test]
fn load_errors_name_the_file_and_line() {
    let d = dir();
    std::fs::write(d.join("broken.ptf"), "part a \"A\"\na 1: | C4:3 |\n").unwrap();
    let err = fails(&["check", "broken.ptf"], &d);
    assert!(
        err.starts_with("broken.ptf:2:11: bar 1: \"3\" is not a note value"),
        "{err}"
    );
}

#[test]
fn schema_lists_every_command() {
    let d = dir();
    let v: serde_json::Value = serde_json::from_str(&ok(&["schema"], &d)).unwrap();
    assert!(v.to_string().contains("replace_bars"));
    let v: serde_json::Value = serde_json::from_str(&ok(&["schema", "diff"], &d)).unwrap();
    assert!(v.to_string().contains("event_changed"));
}
