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
fn new_parts_named_for_instruments_get_their_staves() {
    let d = dir();
    ok(
        &[
            "new",
            "band.ptf",
            "--part",
            "Clarinet in Bb",
            "--part",
            "Piano",
            "--part",
            "Horn 2:bass",
        ],
        &d,
    );
    let shown = ok(&["show", "band.ptf"], &d);
    assert!(
        shown.contains(r#"part clarinet_in_bb "Clarinet in Bb" instrument "clarinet-bb" clefs treble transpose 1/2"#),
        "{shown}"
    );
    assert!(
        shown.contains(r#"instrument "piano" clefs treble bass"#),
        "{shown}"
    );
    assert!(
        shown.contains(r#"instrument "horn" clefs bass transpose 4/7"#),
        "{shown}"
    );
    let listed = ok(&["instruments"], &d);
    assert!(
        listed.contains("clarinet-bb      Clarinet in B♭       D3-Bb6"),
        "{listed}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&ok(&["instruments", "--json"], &d)).unwrap();
    assert_eq!(json[0]["id"], "piccolo");
}

#[test]
fn export_draws_svg_by_extension_or_format() {
    let d = dir();
    new_song(&d);
    ok(&["export", "song.ptf", "-o", "song.svg"], &d);
    ok(
        &[
            "export",
            "song.ptf",
            "--format",
            "svg",
            "-o",
            "other.picture",
        ],
        &d,
    );
    for f in ["song.svg", "other.picture"] {
        let svg = std::fs::read_to_string(d.join(f)).unwrap();
        assert!(svg.starts_with("<svg"), "{f}");
        assert!(svg.contains("gClef"), "{f}");
    }
}

#[test]
fn export_writes_midi_by_extension_or_format() {
    let d = dir();
    new_song(&d);
    ok(&["export", "song.ptf", "-o", "song.MID"], &d);
    ok(&["export", "song.ptf", "--format", "midi"], &d);
    for f in ["song.MID", "song.mid"] {
        let bytes = std::fs::read(d.join(f)).unwrap();
        assert_eq!(&bytes[..4], b"MThd", "{f}");
    }
    ok(&["export", "song.ptf"], &d);
    assert!(
        std::fs::read_to_string(d.join("song.musicxml"))
            .unwrap()
            .contains("<score-partwise")
    );
}

#[test]
fn analyze_names_keys_and_chords_and_runs_checks() {
    let d = dir();
    std::fs::write(
        d.join("duet.ptf"),
        "ptf 1\npart v \"Violin\" clefs treble\npart c \"Cello\" clefs bass\n\
         global 1-2: | key G major | |\n\
         v 1-2: | B4:2 D5:2 | G5:1 |\n\
         c 1-2: | G2:2 D3:2 | G2:1 |\n",
    )
    .unwrap();
    let out = ok(&["analyze", "duet.ptf"], &d);
    assert!(out.contains("Key: G major"), "{out}");
    assert!(out.contains("bar 1 beat 1     G          I"), "{out}");
    assert!(out.contains("[parallel_octaves]"), "{out}");
    assert!(out.contains("into an octave"), "{out}");
    let quiet = ok(
        &[
            "analyze",
            "duet.ptf",
            "--off",
            "parallel_octaves",
            "--off",
            "direct_fifths_octaves",
        ],
        &d,
    );
    assert!(quiet.contains("Checks: nothing found."), "{quiet}");
    let json: serde_json::Value =
        serde_json::from_str(&ok(&["analyze", "duet.ptf", "--json", "--bars", "2"], &d)).unwrap();
    assert_eq!(json["bars"], serde_json::json!([2, 2]));
    assert_eq!(json["slices"][0]["notes"][0]["pitch"], "G2");
    let rules = ok(&["analyze", "--rules"], &d);
    assert!(rules.contains("voice_crossing"), "{rules}");
    let err = fails(&["analyze", "duet.ptf", "--off", "fifths"], &d);
    assert!(err.contains("\"fifths\" is not a check"), "{err}");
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

#[cfg(unix)]
#[test]
fn saving_keeps_permissions_and_leaves_no_temporary_files() {
    use std::os::unix::fs::PermissionsExt;
    let d = dir();
    new_song(&d);
    let song = d.join("song.ptf");
    std::fs::set_permissions(&song, std::fs::Permissions::from_mode(0o640)).unwrap();
    std::fs::write(
        d.join("c.json"),
        r#"{"command":"set_metadata","title":"T"}"#,
    )
    .unwrap();
    ok(&["run", "song.ptf", "c.json"], &d);
    let mode = std::fs::metadata(&song).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
    let names: Vec<_> = std::fs::read_dir(&*d)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
}

fn shell(script: &str, d: &PathBuf) -> (bool, String, String) {
    use std::io::Write;
    let mut child = Command::new(env!("CARGO_BIN_EXE_playford"))
        .args(["shell", "song.ptf"])
        .current_dir(d)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn shell_runs_undoes_and_saves() {
    let d = dir();
    new_song(&d);
    let script = r#"
run {"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1}},"value":{"base":"half"},"pitches":["D5"]}
show 1 Flute
undo
redo
history
save
"#;
    let (ok, out, err) = shell(script, &d);
    assert!(ok, "{err}");
    assert!(out.contains("Flute, bar 1, beat 1: added D5 half"), "{out}");
    assert!(out.contains("flute 1:  | D5:2 r:4 |"), "{out}");
    assert!(
        out.contains("undo: write event\nFlute, bar 1, beat 1: removed D5 half"),
        "{out}"
    );
    assert!(out.contains("1. write event"), "{out}");
    assert!(out.contains("saved song.ptf"));
    assert!(ok_show(&d).contains("| D5:2 r:4 |"));
}

fn ok_show(d: &PathBuf) -> String {
    ok(&["show", "song.ptf", "--part", "Flute"], d)
}

#[test]
fn shell_previews_chunks_until_accepted() {
    let d = dir();
    new_song(&d);
    let script = "apply\npart flute \"Flute\"\nflute 2: | G5:4 A5:8 B5:8 C6:4 |\n.\npreviews\naccept\nundo\napply\npart flute \"Flute\"\nflute 1: | C5:2. |\n.\nreject\npreviews\n";
    let (ok, out, err) = shell(script, &d);
    assert!(ok, "{err}");
    assert!(
        out.contains("preview 1: replace bar 2\n  Flute, bar 2, beat 1: added G5 quarter"),
        "{out}"
    );
    assert!(out.contains("1: replace bar 2"), "{out}");
    assert!(out.contains("accepted: replace bar 2"), "{out}");
    assert!(out.contains("rejected preview 2"), "{out}");
    assert!(out.ends_with("no previews open\n"), "{out}");
    // Nothing was saved.
    assert!(
        ok_show(&d).contains("flute 1-2:  | R | R |"),
        "{}",
        ok_show(&d)
    );
    assert!(err.contains("unsaved changes"), "{err}");
}

#[test]
fn changes_are_said_in_words() {
    let d = dir();
    new_song(&d);
    std::fs::write(
        d.join("cmd.json"),
        r#"{"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1}},"value":{"base":"half"},"pitches":["D5"]}"#,
    )
    .unwrap();
    let out = ok(&["run", "song.ptf", "cmd.json", "--dry-run", "--words"], &d);
    assert_eq!(out, "This adds 1 note in bar 1 of Flute.\n");
    let out = ok(
        &[
            "run",
            "song.ptf",
            "cmd.json",
            "--dry-run",
            "--words",
            "full",
        ],
        &d,
    );
    assert_eq!(
        out,
        "This adds 1 note in bar 1 of Flute. Bar 1, beat 1, Flute: adds D 5, half.\n"
    );
    let script = "apply\npart flute \"Flute\"\nflute 2: | G5:2. |\n.\nchanges full\n";
    let (good, out, err) = shell(script, &d);
    assert!(good, "{err}");
    assert!(
        out.contains(
            "This adds 1 note in bar 2 of Flute. Bar 2, beat 1, Flute: adds G 5, dotted half."
        ),
        "{out}"
    );
}

#[test]
fn shell_reports_errors_and_keeps_going() {
    let d = dir();
    new_song(&d);
    let (ok, out, err) = shell("frobnicate\nrun {\"command\":\"undo\"}\nundo\ncheck\n", &d);
    assert!(!ok);
    assert!(err.contains("unknown command \"frobnicate\""), "{err}");
    assert!(err.contains("run:"), "{err}");
    assert!(
        err.contains("nothing to undo") || err.contains("Nothing"),
        "{err}"
    );
    assert!(out.contains("ok: 2 part(s), 3 staff(s), 2 bar(s)"), "{out}");
}

#[test]
fn shell_escapes_control_characters_in_errors() {
    let d = dir();
    new_song(&d);
    // The JSON escape decodes to a real ESC, which the error quotes.
    let script =
        "run {\"command\":\"no_such\\u001b[2J\"}\nrun {\"label\":\"x\\u001by\",\"commands\":[]}\n";
    let (ok, out, err) = shell(script, &d);
    assert!(!ok);
    assert!(
        !out.contains('\u{1b}') && !err.contains('\u{1b}'),
        "{err:?}"
    );
    assert!(err.contains("\\u{1b}"), "{err}");
    assert!(err.contains("control character"), "{err}");
}

#[test]
fn export_writes_musicxml_next_to_the_score() {
    let d = dir();
    new_song(&d);
    let out = ok(&["export", "song.ptf"], &d);
    assert!(out.contains("wrote song.musicxml"), "{out}");
    let xml = std::fs::read_to_string(d.join("song.musicxml")).unwrap();
    assert!(xml.contains("<part-name>Flute</part-name>"), "{xml}");
    // Never over the score itself.
    let err = Command::new(env!("CARGO_BIN_EXE_playford"))
        .args(["export", "song.ptf", "-o", "./song.ptf"])
        .current_dir(&*d)
        .output()
        .unwrap();
    assert!(!err.status.success());
    assert!(
        std::fs::read_to_string(d.join("song.ptf"))
            .unwrap()
            .starts_with("ptf 1")
    );
    let (ok, out, err) = shell("export other.xml\n", &d);
    assert!(ok, "{err}");
    assert!(out.contains("wrote other.xml"), "{out}");
    assert!(d.join("other.xml").exists());
}

#[test]
fn import_reads_musicxml_and_lists_what_it_cannot_keep() {
    let d = dir();
    new_song(&d);
    ok(&["export", "song.ptf", "-o", "song.musicxml"], &d);
    // A clean round trip: nothing lost, and --strict is happy.
    let out = ok(
        &["import", "song.musicxml", "-o", "back.ptf", "--strict"],
        &d,
    );
    assert!(out.contains("imported song.musicxml: 2 part(s)"), "{out}");
    assert!(!out.contains("not kept"), "{out}");
    ok(&["check", "back.ptf"], &d);
    // It will not replace a file without --force.
    let err = fails(&["import", "song.musicxml", "-o", "back.ptf"], &d);
    assert!(err.contains("already exists"), "{err}");

    // Add a dynamic: listed, with where it is; --strict refuses.
    let xml = std::fs::read_to_string(d.join("song.musicxml")).unwrap();
    let damaged = xml.replacen(
        "<note>",
        "<direction><direction-type><dynamics><ff/></dynamics></direction-type></direction>\n<note>",
        1,
    );
    std::fs::write(d.join("loud.musicxml"), damaged).unwrap();
    let out = ok(&["import", "loud.musicxml"], &d);
    assert!(
        out.contains("not kept (1):\n  1 dynamics (ff): Flute, bar 1 (line"),
        "{out}"
    );
    assert!(d.join("loud.ptf").exists());
    let err = fails(
        &["import", "loud.musicxml", "-o", "strict.ptf", "--strict"],
        &d,
    );
    assert!(
        err.contains("not imported (--strict)") && err.contains("dynamics"),
        "{err}"
    );
    assert!(!d.join("strict.ptf").exists());

    // Compressed files are refused clearly.
    std::fs::write(d.join("x.mxl"), b"PK\x03\x04rest").unwrap();
    let err = fails(&["import", "x.mxl"], &d);
    assert!(err.contains("compressed MusicXML"), "{err}");
}

#[test]
fn describe_says_the_score_bars_and_events_in_words() {
    let d = dir();
    new_song(&d);
    let run = r#"{"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1}},"value":{"base":"half"},"pitches":["F#5"]}"#;
    std::fs::write(d.join("cmd.json"), run).unwrap();
    ok(&["run", "song.ptf", "cmd.json"], &d);
    let score = ok(&["describe", "song.ptf"], &d);
    assert_eq!(
        score.trim(),
        "Untitled score. 2 parts: Flute; Piano, 2 staves. 2 bars. 3 4 time, key G major."
    );
    let bar = ok(
        &["describe", "song.ptf", "--bars", "1", "--part", "Flute"],
        &d,
    );
    assert_eq!(
        bar.trim(),
        "Bar 1, 3 4 time, key G major. Flute: F sharp 5, half; quarter rest."
    );
    let ids = ok(
        &["show", "song.ptf", "--ids", "full", "--part", "Flute"],
        &d,
    );
    let event = ids.split("@e").nth(1).unwrap();
    let event: String = event.chars().take_while(char::is_ascii_digit).collect();
    let said = ok(
        &[
            "describe",
            "song.ptf",
            "--event",
            &format!("e{event}"),
            "--full",
        ],
        &d,
    );
    assert_eq!(
        said.trim(),
        "Bar 1, beat 1, Flute: 3 4 time, key G major, F sharp 5, half"
    );
    let json = ok(&["describe", "song.ptf", "--event", &event, "--json"], &d);
    assert!(json.contains("\"words\": \"F sharp 5\""), "{json}");
    let err = fails(&["describe", "song.ptf", "--event", "e9999"], &d);
    assert!(err.contains("event e9999 does not exist"), "{err}");
}

#[test]
fn described_bars_as_json_say_where_each_bar_falls() {
    let d = dir();
    new_song(&d);
    let json = ok(&["describe", "song.ptf", "--bars", "1-2", "--json"], &d);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    let bars = json["bars"].as_array().unwrap();
    assert_eq!(bars.len(), 2, "{json}");
    // 3/4 at quarter = 120: the second bar starts 1.5 seconds in.
    assert_eq!(bars[1]["bar"], 2);
    assert_eq!(bars[1]["seconds"], 1.5);
    assert!(
        bars[1]["text"].as_str().unwrap().starts_with("Bar 2"),
        "{json}"
    );
    assert!(json["text"].as_str().unwrap().starts_with("Bar"), "{json}");
}

#[test]
fn shell_moves_through_the_score_and_follows_edits() {
    let d = dir();
    new_song(&d);
    let script = r#"
run {"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1}},"value":{"base":"quarter"},"pitches":["D5"]}
where
next
next
down
down
up
up
up
next bar
go 2 3
run {"command":"delete_event","event":{"position":{"part":{"name":"Flute"},"measure":1}}}
first
where
run {"command":"write_event","at":{"position":{"part":{"name":"Flute"},"measure":1}},"value":{"base":"half"},"pitches":["G5"]}
where
next sideways
"#;
    let (ok, out, err) = shell(script, &d);
    assert!(!ok, "the last line is a mistake");
    let said: Vec<&str> = out.lines().skip(1).collect();
    assert_eq!(
        said,
        [
            "Bar 1, beat 1, Flute: 3 4 time, key G major, D 5, quarter",
            "quarter rest",
            // The very next event: no beat.
            "quarter rest",
            // Its start is not where the flute was: the beat is said.
            "dotted half rest, Piano, staff 1, beat 1",
            "dotted half rest, staff 2",
            "dotted half rest, staff 1",
            // Up from the piano's top staff is the flute, at the same moment.
            "D 5, quarter, Flute",
            "this is the top staff",
            "dotted half rest, bar 2",
            // Beat 3 of bar 2 is inside the same rest.
            "dotted half rest",
            "Flute, bar 1, beat 1: removed D5 quarter",
            "dotted half rest, bar 1, 3 4 time, key G major",
            "Bar 1, beat 1, Flute: 3 4 time, key G major, dotted half rest",
            // The rest the focus was on is gone; it finds what is there now.
            "Flute, bar 1, beat 1: added G5 half",
            "Bar 1, beat 1, Flute: 3 4 time, key G major, G 5, half",
        ],
        "{out}"
    );
    assert!(
        err.contains("next takes nothing, bar, part or voice"),
        "{err}"
    );
}

#[test]
fn a_reader_that_stops_early_gets_no_panic() {
    use std::io::Read;
    use std::process::Stdio;
    let d = dir();
    let n = 1500;
    let mut ptf = format!(
        "ptf 1\npart p \"Piano\" clefs treble\nglobal 1-{n}: | time 4/4 |{}\np 1-{n}: |",
        " |".repeat(n - 1)
    );
    ptf.push_str(&" C5:4 E5:4 G5:4 C6:4 |".repeat(n));
    ptf.push('\n');
    std::fs::write(d.join("big.ptf"), ptf).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_playford"))
        .args(["analyze", "big.ptf", "--slices"])
        .current_dir(&*d)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Read a little, then close the pipe, as `| head -1` does.
    let mut first = [0u8; 16];
    child.stdout.take().unwrap().read_exact(&mut first).unwrap();
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn new_score_options_cannot_add_lines_of_their_own() {
    let d = dir();
    for args in [
        vec!["--time", "4/4 key C major |\nglobal 2: | time 3/4"],
        vec!["--key", "C major |\ntitle \"x\""],
        vec!["--part", "Violin:treble\npart q \"Q\""],
    ] {
        let mut all = vec!["new", "s.ptf"];
        all.extend(args.iter().copied());
        let out = playford(&all, &d);
        assert!(!out.status.success(), "{args:?} was accepted");
        assert!(!d.join("s.ptf").exists());
    }
    ok(
        &[
            "new",
            "s.ptf",
            "--time",
            "6/8",
            "--key",
            "F# minor",
            "--part",
            "Piano:treble,bass",
        ],
        &d,
    );
}

#[test]
fn output_does_not_replace_another_score_unless_forced() {
    let d = dir();
    ok(&["new", "a.ptf"], &d);
    ok(&["new", "b.ptf", "--title", "Keep me"], &d);
    let chunk = "part p1 \"Part 1\"\np1 1: | C5:1 |\n";
    std::fs::write(d.join("c.ptfc"), chunk).unwrap();
    let out = playford(&["apply", "a.ptf", "c.ptfc", "-o", "b.ptf"], &d);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--force"));
    assert!(
        std::fs::read_to_string(d.join("b.ptf"))
            .unwrap()
            .contains("Keep me")
    );
    ok(&["apply", "a.ptf", "c.ptfc", "-o", "b.ptf", "--force"], &d);
    assert!(
        std::fs::read_to_string(d.join("b.ptf"))
            .unwrap()
            .contains("C5")
    );
    // A new file, or the score itself, needs nothing.
    ok(&["apply", "a.ptf", "c.ptfc", "-o", "new.ptf"], &d);
    ok(&["apply", "a.ptf", "c.ptfc", "-o", "a.ptf"], &d);
}

#[test]
fn voice_leaves_resting_parts_out() {
    let d = dir();
    std::fs::write(
        d.join("trio.ptf"),
        "ptf 1\npart vln \"Violin\"\npart vla \"Viola\"\npart vc \"Cello\"\n\
         global 1-2: | time 4/4 key C major | |\n\
         harmony 1-2: | C:1 | G7:2 C:2 |\n\
         vln 1-2: | E5:1 | D5:2 C5:2 |\n",
    )
    .unwrap();
    let args = ["voice", "trio.ptf", "--part", "Viola", "--part", "Cello"];
    let mut with_rest = args.to_vec();
    with_rest.extend(["--rest", "Cello: 2", "-o", "-"]);
    let out = ok(&with_rest, &d);
    let cello = out.lines().find(|l| l.starts_with("cello")).unwrap();
    assert!(
        cello.split('|').nth(2).unwrap().trim().starts_with('R'),
        "{out}"
    );
    let mut wrong = args.to_vec();
    wrong.extend(["--rest", "Violin: 1"]);
    let err = fails(&wrong, &d);
    assert!(
        err.contains("Violin rests, but it is not one of the parts"),
        "{err}"
    );
}

#[test]
fn voice_plays_parts_in_patterns() {
    let d = dir();
    std::fs::write(
        d.join("tune.ptf"),
        "ptf 1\npart vln \"Violin\"\npart pno \"Piano\" clefs treble bass\n\
         global 1-2: | time 4/4 key C major | |\n\
         harmony 1-2: | C:2 Am:2 | G7:2 C:2 |\n\
         vln 1-2: | E5:2 C5:2 | D5:2 C5:2 |\n",
    )
    .unwrap();
    let out = playford(
        &[
            "voice",
            "tune.ptf",
            "--part",
            "Piano",
            "--pattern",
            "Piano: alberti 8",
            "-o",
            "-",
        ],
        &d,
    );
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let rh = text.lines().find(|l| l.starts_with("piano.1")).unwrap();
    assert_eq!(
        rh.split('|').nth(1).unwrap().matches(':').count(),
        8,
        "{text}"
    );
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains("as the chords under them, held"), "{err}");
    let err = fails(
        &["voice", "tune.ptf", "--part", "Piano", "--pattern", "waltz"],
        &d,
    );
    assert!(err.contains("a pattern is held, repeated, broken"), "{err}");
}

#[test]
fn the_version_alone_when_it_goes_to_a_program() {
    // The logo is for a terminal; a program reading the version gets one line.
    let d = dir();
    assert_eq!(
        ok(&["--version"], &d.0),
        format!("playford {}\n", env!("CARGO_PKG_VERSION"))
    );
}
