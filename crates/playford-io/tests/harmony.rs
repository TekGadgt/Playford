//! Harmony lines in PTF (DESIGN §3.9): loading, writing, errors and chunks.

use playford_core::*;
use playford_io::ptf::{self, IdMode, WriteOptions};

const CADENCE: &str = r#"ptf 1

part piano "Piano" clefs treble bass

global 1-3:  | time 4/4 key G major | | |
harmony 1-3: | {key G major} G=I:2{fn tonic conf 90} C=IV:2 | D7=V7:1{fn dominant why "leads home"} | ~:2 G=I:4{cad authentic} r:4 |
piano.1 1-3: | <G4 B4 D5>:2 <G4 C5 E5>:2 | <F#4 A4 C5>:1 | <F#4 A4 C5>:2 <G4 B4 D5>:2 |
piano.2 1-3: | G2:2 C3:2 | D3:1 | D3:2 G2:2 |
"#;

fn load(text: &str) -> Document {
    ptf::load(text).unwrap_or_else(|e| {
        let lines: Vec<String> = e.iter().map(|e| e.to_string()).collect();
        panic!("load failed:\n{}", lines.join("\n"))
    })
}

fn errors(text: &str) -> Vec<String> {
    match ptf::load(text) {
        Ok(_) => panic!("expected errors loading:\n{text}"),
        Err(e) => e.iter().map(|e| e.to_string()).collect(),
    }
}

fn with(ids: IdMode) -> WriteOptions {
    WriteOptions {
        ids,
        ..WriteOptions::default()
    }
}

#[test]
fn harmony_lines_load_and_write_back() {
    let doc = load(CADENCE);
    let spans = doc.score().harmony_spans();
    assert_eq!(spans.len(), 4);
    let (_, d7) = spans[2];
    assert_eq!(d7.harmony.symbol, "D7");
    assert_eq!(d7.harmony.roman.as_deref(), Some("V7"));
    assert_eq!(d7.harmony.key.unwrap().to_string(), "G major");
    assert_eq!(d7.harmony.function, Some(HarmonicFunction::Dominant));
    assert_eq!(d7.harmony.rationale.as_deref(), Some("leads home"));
    // The D7 lasts from bar 2 into the middle of bar 3.
    assert_eq!(doc.score().measure_index(d7.end.measure), Some(2));
    assert_eq!(d7.end.offset, Fraction::new(1, 2));

    assert_eq!(ptf::write(doc.score(), &WriteOptions::default()), CADENCE);
    let saved = ptf::save(&doc);
    assert_eq!(load(&saved).score(), doc.score());
}

#[test]
fn spans_continue_across_lines_and_take_any_length() {
    let text = "ptf 1\npart p \"Piano\" clefs treble\nglobal 1-3: | time 3/4 | | |\n\
                harmony 1-2: | Cm(maj7):3/8 viiø7:3/8 | Bbmaj7:2. |\n\
                harmony 3: | ~:4 r:2 |\np 1-3: | R | R | R |\n";
    let doc = load(text);
    let spans = doc.score().harmony_spans();
    assert_eq!(spans.len(), 3);
    assert_eq!(spans[1].1.harmony.symbol, "viiø7");
    let (_, last) = spans[2];
    assert_eq!(doc.score().measure_index(last.end.measure), Some(2));
    assert_eq!(last.end.offset, Fraction::new(1, 4));
    let out = ptf::write(
        doc.score(),
        &WriteOptions {
            bars_per_line: 2,
            ..WriteOptions::default()
        },
    );
    assert!(
        out.contains("harmony 1-2: | Cm(maj7):4. viiø7:4. | Bbmaj7:2. |"),
        "{out}"
    );
    assert!(out.contains("harmony 3: | ~:4 r:2 |"), "{out}");
    assert_eq!(load(&out).score().harmony_spans().len(), 3);
}

#[test]
fn harmony_mistakes_are_reported() {
    let base = "ptf 1\npart p \"Piano\" clefs treble\np 1-2: | R | R |\n";
    let cases = [
        (
            "harmony 1-2: | C:2 | G:1 |",
            "lasts 1/2, but the bar is 1 long",
        ),
        ("harmony 1: | ~:1 |", "none ends here"),
        (
            "harmony 1: | C:2 | G:1 |",
            "has 1 bar(s), but the line has 2",
        ),
        ("harmony 3: | C:1 |", "bar 3 does not exist"),
        ("harmony 1: | C:1{tempo fast} |", "not a harmony attribute"),
        ("harmony 1: | C:1{fn happy} |", "not a function"),
        ("harmony 1: | {key H major} C:1 |", "not a key"),
        ("harmony 1: | C:0/1 |", "not a length"),
        ("harmony 1-2: | C:1 | |\nharmony 2: | G:1 |", "also covered"),
    ];
    for (line, want) in cases {
        let text = format!("{base}{line}\n");
        let errs = errors(&text);
        assert!(errs.iter().any(|e| e.contains(want)), "{line}: {errs:?}");
    }
}

#[test]
fn a_chunk_rewrites_the_harmony_of_its_bars() {
    let mut doc = load(CADENCE);
    let before = doc.score().clone();
    // A chunk of bar 3 alone, as Playford writes it, changes nothing: the D7 that
    // starts in bar 2 is written whole from bar 3 with its ID, and keeps bar 2.
    let chunk = ptf::write(
        doc.score(),
        &WriteOptions {
            ids: IdMode::Edit,
            measures: Some(2..3),
            ..WriteOptions::default()
        },
    );
    assert!(chunk.contains("D7=V7:2"), "{chunk}");
    let c = ptf::chunk(doc.score(), &chunk).unwrap();
    doc.apply(&c.transaction).unwrap();
    assert_eq!(diff(&before, doc.score()).changes, Vec::new());

    // New harmony for bar 2 cuts the D7 back to bar 3 and adds an A minor.
    let c = ptf::chunk(doc.score(), "ptf 1\nharmony 2: | Am7=ii7:1 |\n").unwrap();
    doc.apply(&c.transaction).unwrap();
    let symbols: Vec<String> = doc
        .score()
        .harmony_spans()
        .iter()
        .map(|(_, h)| h.harmony.symbol.clone())
        .collect();
    assert_eq!(symbols, ["G", "C", "Am7", "D7", "G"]);
    let out = ptf::write(doc.score(), &with(IdMode::None));
    assert!(
        out.contains("| {key G major} G=I:2{fn tonic conf 90} C=IV:2 | {key none} Am7=ii7:1 | {key G major} D7=V7:2{fn dominant why \"leads home\"} G=I:4{cad authentic} r:4 |"),
        "{out}"
    );
}

#[test]
fn long_spans_are_written_in_pieces_that_load_again() {
    let text = "ptf 1\npart p \"Piano\" clefs treble\nglobal 1: | time 12/1 |\n\
                harmony 1: | C:8/1 ~:4/1 |\np 1: | R |\n";
    let doc = load(text);
    assert_eq!(doc.score().harmony_spans().len(), 1);
    let out = ptf::write(doc.score(), &WriteOptions::default());
    assert!(out.contains("| C:8/1 ~:4/1 |"), "{out}");
    assert_eq!(load(&out).score(), doc.score());
}

#[test]
fn lengths_off_the_grid_and_odd_characters_are_refused() {
    let base = "ptf 1\npart p \"Piano\" clefs treble\np 1: | R |\n";
    for (line, want) in [
        ("harmony 1: | C:1/11 r:10/11 |", "not a length"),
        ("harmony 1: | C,7:1 |", "unexpected character"),
    ] {
        let errs = errors(&format!("{base}{line}\n"));
        assert!(errs.iter().any(|e| e.contains(want)), "{line}: {errs:?}");
    }
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig { cases: 256, ..Default::default() })]

    /// Any symbol and numeral the core accepts survive saving and loading.
    #[test]
    fn accepted_symbols_survive_saving(symbol in "\\PC{1,12}", roman in proptest::option::of("\\PC{1,8}")) {
        let h = Harmony { symbol: symbol.clone(), roman: roman.clone(), ..Harmony::default() };
        if h.problem().is_some() {
            return Ok(());
        }
        let mut doc = load("ptf 1\npart p \"Piano\" clefs treble\np 1: | R |\n");
        let tx: Transaction = serde_json::from_value(serde_json::json!({"commands": [{
            "command": "add_harmony", "from": {"measure": {"number": 1}},
            "to": {"measure": {"number": 2}}, "symbol": symbol, "roman": roman}]})).unwrap();
        doc.apply(&tx).unwrap();
        let saved = ptf::save(&doc);
        let back = ptf::load(&saved).map_err(|e| proptest::test_runner::TestCaseError::fail(format!("{e:?}\n{saved}")))?;
        proptest::prop_assert_eq!(back.score(), doc.score());
    }
}
