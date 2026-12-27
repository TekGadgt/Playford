//! The API says what the CLI says: each answer is checked against the CLI's output
//! in `fixtures/expected`, which the CLI's (`playford`'s) `browser` test writes and checks
//! against the real binary.

use std::path::{Path, PathBuf};

use playford_wasm::{MAX_TEXT, Playford};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn expected(name: &str) -> String {
    std::fs::read_to_string(fixture("expected").join(name)).unwrap()
}

fn starter() -> Playford {
    let text = std::fs::read_to_string(fixture("starter.ptf")).unwrap();
    Playford::new(&text, Some("starter.ptf".into())).unwrap()
}

/// What the CLI prints with `println!`: the text and a line break.
fn line(s: String) -> String {
    s + "\n"
}

#[test]
fn reading_the_score_matches_the_cli() {
    let p = starter();
    assert_eq!(line(p.check()), expected("check.txt"));
    assert_eq!(p.show(), expected("show.txt"));
    assert_eq!(
        line(p.describe(None, None, false, false).unwrap()),
        expected("describe.txt")
    );
    assert_eq!(
        line(p.describe(None, None, true, false).unwrap()),
        expected("describe-full.txt")
    );
    assert_eq!(
        line(
            p.describe(Some("2-3".into()), Some("piano".into()), true, false)
                .unwrap()
        ),
        expected("describe-bars.txt")
    );
    assert_eq!(p.analyze(None).unwrap(), expected("analyze.txt"));
}

#[test]
fn a_session_matches_the_shell() {
    // The same steps as the `browser` test's shell script.
    let mut p = starter();
    let mut out = String::new();
    for m in [
        "where", "next", "next bar", "prev bar", "prev", "down", "up",
    ] {
        out += &line(p.move_(m).unwrap());
    }
    out += &line(p.voice(vec!["Piano".into()], false, None).unwrap());
    // The shell prints the analysis without its last line break, then its own.
    out += &line(p.analyze(None).unwrap().trim_end_matches('\n').to_string());
    out += &line(p.move_("next").unwrap());
    assert!(p.can_undo() && !p.can_redo());
    out += &line(p.undo().unwrap());
    assert!(p.can_redo());
    out += &line(p.redo().unwrap());
    assert_eq!(out, expected("shell.txt"));
}

#[test]
fn exports_match_the_cli() {
    let p = starter();
    assert_eq!(p.musicxml().unwrap(), expected("starter.musicxml"));
    assert_eq!(
        p.midi(),
        std::fs::read(fixture("expected/starter.mid")).unwrap()
    );
}

#[test]
fn errors_match_the_cli_and_name_their_lines() {
    let text = std::fs::read_to_string(fixture("broken.ptf")).unwrap();
    let Err(problem) = Playford::new(&text, Some("broken.ptf".into())) else {
        panic!("broken.ptf loaded");
    };
    assert_eq!(line(problem.text()), expected("broken.txt"));
    let errors = problem.errors();
    let places: Vec<_> = errors
        .iter()
        .map(|e| (e.line(), e.column(), e.bar()))
        .collect();
    assert_eq!(
        places,
        [(Some(6), Some(29), Some(1)), (Some(7), Some(21), Some(2))]
    );
    assert_eq!(errors[0].message(), "\"q4\" is not a pitch");
    assert!(errors[0].hint().unwrap().starts_with("pitches are"));
    assert_eq!(
        errors[0].text() + "\n" + &errors[1].text() + "\n",
        expected("broken.txt")
    );

    let p = starter();
    let problem = p
        .describe(Some("9".into()), None, false, false)
        .unwrap_err();
    assert_eq!(line(problem.text()), expected("bad-bars.txt"));
    assert!(problem.errors().is_empty());
}

#[test]
fn too_much_text_is_refused() {
    let text = format!("ptf 1\ntitle \"{}\"\n", "a".repeat(MAX_TEXT));
    let Err(problem) = Playford::new(&text, None) else {
        panic!("loaded");
    };
    assert!(problem.text().starts_with("score.ptf: the score is "));
    assert!(
        problem
            .text()
            .ends_with("this demo takes up to 1048576 (1 MiB)")
    );
}

#[test]
fn moves_that_are_not_moves_are_refused() {
    let mut p = starter();
    for m in [
        "",
        "jump",
        "next bananas",
        "save",
        "go",
        "go 99",
        "go e999999",
    ] {
        assert!(p.move_(m).is_err(), "{m:?} was taken");
    }
    // The edges of the score are said, not refused.
    assert_eq!(p.move_("up").unwrap(), "this is the top staff");
}
