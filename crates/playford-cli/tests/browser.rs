//! The browser demo (`playford-wasm`) must say what the CLI says, word for word.
//! This test runs the real CLI on the demo's fixtures and checks its output against
//! the expected files that `playford-wasm`'s own tests check the WebAssembly API
//! against, so the two cannot drift apart.
//!
//! After a deliberate change to what the CLI prints, write the files again with
//! `PLAYFORD_BLESS=1 cargo test -p playford-cli --test browser`, and review the diff.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../playford-wasm/tests/fixtures")
}

/// The shell script the wasm test replays through the API, one command a line.
const SCRIPT: &str = "\
where
next
next bar
prev bar
prev
down
up
voice Piano
analyze
next
undo
redo
";

/// Runs the CLI in the fixtures folder, so files are named as the API names them.
/// Returns standard output, or standard error when the command fails.
fn cli(args: &[&str], stdin: Option<&str>) -> Vec<u8> {
    let mut c = Command::new(env!("CARGO_BIN_EXE_playford"));
    c.current_dir(fixtures())
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(stdin.unwrap_or("").as_bytes()).unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    if out.status.success() {
        // Notes on standard error (the shell's "unsaved changes") are not part of it.
        out.stdout
    } else {
        out.stderr
    }
}

#[test]
fn the_cli_says_what_the_browser_demo_is_checked_against() {
    let cases: &[(&str, &[&str], Option<&str>)] = &[
        ("check.txt", &["check", "starter.ptf"], None),
        ("show.txt", &["show", "starter.ptf"], None),
        ("describe.txt", &["describe", "starter.ptf"], None),
        (
            "describe-full.txt",
            &["describe", "starter.ptf", "--full"],
            None,
        ),
        (
            "describe-bars.txt",
            &[
                "describe",
                "starter.ptf",
                "--bars",
                "2-3",
                "--part",
                "piano",
                "--full",
            ],
            None,
        ),
        ("analyze.txt", &["analyze", "starter.ptf"], None),
        ("shell.txt", &["shell", "starter.ptf"], Some(SCRIPT)),
        (
            "starter.musicxml",
            &["export", "starter.ptf", "-o", "-"],
            None,
        ),
        (
            "starter.mid",
            &["export", "starter.ptf", "-o", "-", "--format", "midi"],
            None,
        ),
        ("broken.txt", &["check", "broken.ptf"], None),
        (
            "bad-bars.txt",
            &["describe", "starter.ptf", "--bars", "9"],
            None,
        ),
    ];
    let expected = fixtures().join("expected");
    let bless = std::env::var_os("PLAYFORD_BLESS").is_some();
    if bless {
        std::fs::create_dir_all(&expected).unwrap();
    }
    for (file, args, stdin) in cases {
        let got = cli(args, *stdin);
        let path = expected.join(file);
        if bless {
            std::fs::write(&path, &got).unwrap();
            continue;
        }
        let want = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert!(
            got == want,
            "`playford {}` no longer prints {file}; if that is meant, run with PLAYFORD_BLESS=1\n--- got\n{}",
            args.join(" "),
            String::from_utf8_lossy(&got)
        );
    }
}
