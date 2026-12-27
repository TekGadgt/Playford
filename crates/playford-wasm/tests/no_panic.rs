//! Nothing a page sends may panic: in WebAssembly a panic cannot be caught, and it
//! stops the engine. Random text, damaged scores, and random calls with random
//! arguments must all come back as answers or errors.

use playford_wasm::Playford;
use proptest::prelude::*;

/// A score using most of what PTF can say, for damaging.
const RICH: &str = r#"ptf 1
title "Seed"
composer "Nobody"
part vln "Violin" clefs treble
part cl "Clarinet" instrument "clarinet-bb" clefs treble transpose 1/2
part pno "Piano" clefs treble bass

global 0-4: | pickup 1/4 time 3/4 key G major | | | time 2/4 | |
harmony 1-4: | G:2. | D7:2. | G:2 | C:2 |
vln 0-4:   | D5:4 | G5:4( A5:8 B5:8 C6:4) | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F#5:8] G5:4 | R |
cl 0-4:    | r:4 | B4:2. | <A4 C5>:2. | G4:2 | E5:4 r!:4 |
pno.1 0-4: | r:4 | <G4 B4 D5>:2. | <F#4 A4 C5 D5(>:2. | <G4 B4 D5)>:2 | {clef bass} C4:2 |
pno.2 0-4: | r:4 | G3:2. | D3:2. | G2:4 {clef tenor} B3:4 | C3:2 |
pno.1/v2 1-2: | D4:2. | C4:2. |
"#;

const STARTER: &str = include_str!("fixtures/starter.ptf");

fn seeds() -> Vec<String> {
    let rich =
        Playford::new(RICH, None).unwrap_or_else(|p| panic!("the seed must load: {}", p.text()));
    let mut voiced = Playford::new(STARTER, None).unwrap();
    voiced.voice(vec!["Piano".into()], false, None).unwrap();
    vec![
        STARTER.to_string(),
        rich.show(),
        voiced.show(),
        RICH.to_string(),
    ]
}

/// One edit to a score's text: characters PTF gives meaning to, and others.
fn damage(text: &str, at: usize, len: usize, with: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let at = at % (chars.len() + 1);
    let end = (at + len).min(chars.len());
    chars[..at]
        .iter()
        .chain(with.chars().collect::<Vec<_>>().iter())
        .chain(&chars[end..])
        .collect()
}

#[derive(Debug, Clone)]
enum Call {
    Check,
    Show,
    Describe(Option<String>, Option<String>, bool, bool),
    Analyze(Option<String>),
    Voice(Vec<String>, bool, Option<String>),
    Move(String),
    Undo,
    Redo,
    MusicXml,
    Midi,
}

fn bars() -> impl Strategy<Value = Option<String>> {
    prop_oneof![
        Just(None),
        (-3i64..12).prop_map(|n| Some(n.to_string())),
        (-3i64..12, -3i64..12).prop_map(|(a, b)| Some(format!("{a}-{b}"))),
        "[0-9 -]{0,6}".prop_map(Some),
        Just(Some("99999999999999999999".into())),
    ]
}

fn part() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("Piano".to_string()),
        Just("violin".to_string()),
        Just("Clarinet".to_string()),
        Just("".to_string()),
        "\\PC{0,8}",
    ]
}

fn call() -> impl Strategy<Value = Call> {
    let moves = prop_oneof![
        Just("where"),
        Just("next"),
        Just("prev"),
        Just("next bar"),
        Just("prev bar"),
        Just("up"),
        Just("down"),
        Just("next part"),
        Just("prev voice"),
        Just("start"),
        Just("last"),
        Just("go 2"),
        Just("go 0 2 1/2"),
        Just("go -5"),
        Just("go e3"),
        Just("go n999999999999999999999"),
        Just("describe"),
        Just("describe full 1-3"),
        Just("describe score"),
        Just("describe 2 Violin"),
    ]
    .prop_map(String::from);
    prop_oneof![
        Just(Call::Check),
        Just(Call::Show),
        (
            bars(),
            proptest::option::of(part()),
            any::<bool>(),
            any::<bool>()
        )
            .prop_map(|(b, p, f, c)| Call::Describe(b, p, f, c)),
        bars().prop_map(Call::Analyze),
        (
            proptest::collection::vec(part(), 0..3),
            any::<bool>(),
            bars()
        )
            .prop_map(|(p, c, b)| Call::Voice(p, c, b)),
        moves.prop_map(Call::Move),
        "\\PC{0,12}".prop_map(Call::Move),
        Just(Call::Undo),
        Just(Call::Redo),
        Just(Call::MusicXml),
        Just(Call::Midi),
    ]
}

fn run(p: &mut Playford, calls: &[Call]) {
    for c in calls {
        // Answers and errors are both fine; a panic fails the test.
        let _ = match c.clone() {
            Call::Check => Ok(p.check()),
            Call::Show => Ok(p.show()),
            Call::Describe(b, part, f, c) => p.describe(b, part, f, c),
            Call::Analyze(b) => p.analyze(b),
            Call::Voice(parts, c, b) => p.voice(parts, c, b),
            Call::Move(m) => p.move_(&m),
            Call::Undo => p.undo(),
            Call::Redo => p.redo(),
            Call::MusicXml => p.musicxml(),
            Call::Midi => Ok(format!("{} bytes", p.midi().len())),
        };
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn any_text_loads_or_is_refused(text in "\\PC{0,300}") {
        let _ = Playford::new(&text, None);
    }

    #[test]
    fn damaged_scores_load_or_are_refused_and_then_anything_may_be_asked(
        seed in 0usize..4,
        edits in proptest::collection::vec(
            (any::<usize>(), 0usize..6, prop_oneof![
                "[|:<>()\\[\\]{}~@.0-9A-Gr#b/ \n-]{0,4}",
                "\\PC{0,3}",
            ]),
            1..4,
        ),
        calls in proptest::collection::vec(call(), 0..12),
    ) {
        let mut text = seeds()[seed].clone();
        for (at, len, with) in &edits {
            text = damage(&text, *at, *len, with);
        }
        if let Ok(mut p) = Playford::new(&text, Some("damaged.ptf".into())) {
            run(&mut p, &calls);
        }
    }

    #[test]
    fn anything_may_be_asked_of_a_good_score(
        seed in 0usize..4,
        calls in proptest::collection::vec(call(), 0..24),
    ) {
        let mut p = Playford::new(&seeds()[seed], None).unwrap();
        run(&mut p, &calls);
    }
}
