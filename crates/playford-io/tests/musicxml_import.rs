//! MusicXML import.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use edits::*;
use playford_core::*;
use playford_io::musicxml::{self, Imported, Loss};
use playford_io::ptf::{self, WriteOptions};
use proptest::prelude::*;

fn plain(score: &Score) -> String {
    ptf::write(score, &WriteOptions::default())
}

/// PTF without the difference between explicit and filler rests, which export cannot
/// carry. Import keeps every rest's value either way.
fn rests_alike(score: &Score) -> String {
    let text = plain(score).replace("r!:", "r:");
    // A bar of rests in Playford's grouping is written R when they are filler rests;
    // which they are is what export loses.
    text.lines()
        .map(|line| {
            if !line.contains(':')
                || line.starts_with("global")
                || line.starts_with("harmony")
                || !line.contains('|')
            {
                return line.to_string();
            }
            line.split('|')
                .map(|cell| {
                    let music: Vec<&str> = cell
                        .split_whitespace()
                        .filter(|t| !t.starts_with('{') && !t.ends_with('}'))
                        .collect();
                    if !music.is_empty() && music.iter().all(|t| t.starts_with("r:")) {
                        let clefs: Vec<&str> = cell
                            .split_whitespace()
                            .filter(|t| t.starts_with('{') || t.ends_with('}'))
                            .collect();
                        let mut c = clefs.join(" ");
                        if !c.is_empty() {
                            c.push(' ');
                        }
                        format!(" {c}R ")
                    } else {
                        cell.to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn import(xml: &str) -> Imported {
    musicxml::import(xml).unwrap_or_else(|e| panic!("import failed: {e}\n{xml}"))
}

/// A slur end on a chord's lowest note becomes an end on the chord, as export writes
/// both on the chord's first note.
///
/// Also, an irregular bar as long as its time signature is a regular bar.
fn canonical(mut doc: Document) -> Document {
    // MusicXML carries a harmony span's chord symbol only.
    let spans: Vec<serde_json::Value> = doc
        .score()
        .annotations()
        .map(|a| {
            let symbol = &a.harmony().unwrap().harmony.symbol;
            serde_json::json!({"command": "set_harmony", "annotation": a.id, "symbol": symbol})
        })
        .collect();
    if !spans.is_empty() {
        let tx: Transaction =
            serde_json::from_value(serde_json::json!({ "commands": spans })).unwrap();
        doc.apply(&tx).unwrap();
    }
    let shapes = doc.score().measure_shapes();
    for (i, (time, _)) in shapes.into_iter().enumerate() {
        let m = doc
            .score()
            .measure(doc.score().measure_id_at(i).unwrap())
            .unwrap()
            .clone();
        if m.kind
            == (MeasureKind::Irregular {
                length: time.bar_length(),
            })
        {
            let tx: Transaction = serde_json::from_value(serde_json::json!({"commands": [
                {"command": "set_measure_kind", "measure": {"id": m.id}, "kind": {"kind": "regular"}}]}))
            .unwrap();
            doc.apply(&tx).unwrap();
        }
    }
    let s = doc.score().clone();
    let first = |e: SlurEnd| {
        e.note.is_some()
            && s.event(e.event)
                .and_then(|ev| ev.notes().next())
                .map(|n| n.id)
                == e.note
    };
    for sl in s.slurs() {
        if first(sl.start) || first(sl.end) {
            let widen = |e: SlurEnd| {
                if first(e) {
                    serde_json::json!({"event": e.event})
                } else {
                    match e.note {
                        Some(n) => serde_json::json!({"note": n}),
                        None => serde_json::json!({"event": e.event}),
                    }
                }
            };
            let tx: Transaction = serde_json::from_value(serde_json::json!({"commands": [
                {"command": "remove_slur", "slur": sl.id},
                {"command": "add_slur", "from": widen(sl.start), "to": widen(sl.end)},
            ]}))
            .unwrap();
            if doc.apply(&tx).is_err() {
                // The widened slur already exists.
                let tx: Transaction = serde_json::from_value(serde_json::json!({"commands": [
                    {"command": "remove_slur", "slur": sl.id}]}))
                .unwrap();
                doc.apply(&tx).unwrap();
            }
        }
    }
    doc
}

const SAMPLE: &str = r#"ptf 1
title "Minuet & Trio"
composer "Anon."
part vln "Violin" clefs treble
part cl "Clarinet in Bb" transpose 1/2
part pno "Piano" clefs treble bass
global 0-3: | pickup 1/4 time 3/4 key G major | | | key F major |
vln 0-3:     | D5:4( | G5:4 A5:8 B5:8 C6:4) | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F5:8] F#5:8 F5:8 E5:4 |
cl 0-3:      | r:4 | Bb4:2. | R | F4:4 F#4:4 F#4:4 |
pno.1 0-3:   | r:4 | <G4 B4 D5(>:2.~ | <G4 B4 D5)>:2 r:4 | R |
pno.1/v2 0-3: | | D4:16 E4:16 F#4:8 G4:2 | | |
pno.2 0-3:   | r:4 | G3:2. | R | {clef tenor} C3:2. |
"#;

#[test]
fn a_sample_score_comes_back() {
    let doc = canonical(ptf::load(SAMPLE).unwrap());
    let back = import(&musicxml::export(doc.score()).unwrap());
    assert_eq!(back.losses, Vec::<Loss>::new());
    assert_eq!(rests_alike(back.document.score()), rests_alike(doc.score()));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Whatever commands make comes back from MusicXML unchanged, apart from what
    /// export cannot carry (see `canonical`), with nothing reported lost.
    #[test]
    fn scores_round_trip_through_musicxml(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        // MusicXML cannot say that a free bar also changes the meter, and the meter is
        // always restated after free bars, so a restatement there cannot be told apart.
        let s = doc.score();
        let ms: Vec<&Measure> = s.measures().collect();
        let free = |m: &Measure| matches!(m.kind, MeasureKind::Free { .. });
        if ms.iter().any(|m| m.time.is_some() && free(m))
            || ms.windows(2).enumerate().any(|(i, w)| {
                free(w[0]) && !free(w[1]) && w[1].time == Some(s.time_signature_at(i))
            })
        {
            return Ok(());
        }
        let canon = canonical(doc);
        let Ok(xml) = musicxml::export(canon.score()) else {
            return Ok(()); // no parts or no bars
        };
        let back = musicxml::import(&xml).map_err(|e| TestCaseError::fail(format!("{e}\n{}", plain(canon.score()))))?;
        let want = rests_alike(canon.score());
        prop_assert_eq!(&back.losses, &Vec::<Loss>::new(), "{}", want);
        prop_assert_eq!(rests_alike(back.document.score()), want);
    }
}

/// Real files, from a folder named by `PLAYFORD_MUSICXML_CORPUS` (none are kept in the
/// repository). Each must import or fail with an error, never crash; every loss must
/// say where it is; and an imported score must export and import again unchanged,
/// with nothing more lost. Run with `--nocapture` for the totals.
#[test]
fn corpus_files_import_without_crashing() {
    let Ok(dir) = std::env::var("PLAYFORD_MUSICXML_CORPUS") else {
        return;
    };
    let mut files: Vec<std::path::PathBuf> = walk(std::path::Path::new(&dir));
    files.sort();
    let (mut ok, mut failed) = (0, 0);
    let mut all_losses = Vec::new();
    let mut crashes = Vec::new();
    for f in &files {
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        let result = std::panic::catch_unwind(|| musicxml::import(&text));
        match result {
            Err(_) => crashes.push(f.display().to_string()),
            Ok(Err(e)) => {
                failed += 1;
                println!("{}: {e}", f.display());
            }
            Ok(Ok(imported)) => {
                ok += 1;
                for l in &imported.losses {
                    assert!(
                        l.line.is_some() || l.part.is_none(),
                        "{}: {l:?}",
                        f.display()
                    );
                }
                let score = imported.document.score();
                let xml = musicxml::export(score).unwrap();
                let again = musicxml::import(&xml).unwrap();
                assert_eq!(again.losses, Vec::<Loss>::new(), "{}", f.display());
                assert_eq!(
                    rests_alike(again.document.score()),
                    rests_alike(score),
                    "{}",
                    f.display()
                );
                all_losses.extend(imported.losses);
            }
        }
    }
    println!(
        "{} files: {ok} imported, {failed} refused, {} crashed",
        files.len(),
        crashes.len()
    );
    for g in musicxml::summarize(&all_losses) {
        println!(
            "{:6}  {}{}",
            g.count,
            g.what,
            if g.details.is_empty() {
                String::new()
            } else {
                format!(
                    " ({})",
                    g.details
                        .iter()
                        .take(6)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        );
    }
    assert!(crashes.is_empty(), "crashed on: {crashes:#?}");
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = entry.path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else if p.extension().is_some_and(|e| e == "xml" || e == "musicxml") {
            out.push(p);
        }
    }
    out
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    /// Damaged files (elements dropped, repeated or given other numbers) import or
    /// fail with an error; they never crash the importer, and what imports is valid.
    #[test]
    fn damaged_files_never_crash(
        ops in prop::collection::vec(op_strategy(), 1..30),
        damage in prop::collection::vec((0u8..3, any::<usize>(), any::<usize>(), -3i64..2000), 1..12),
    ) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        let Ok(xml) = musicxml::export(doc.score()) else {
            return Ok(());
        };
        let mut lines: Vec<String> = xml.lines().map(str::to_string).collect();
        // One-line elements: removing or repeating them keeps the XML well formed.
        let leaf = |l: &str| {
            let t = l.trim();
            t.starts_with('<') && !t.starts_with("<?") && !t.starts_with("<!")
                && (t.ends_with("/>") || t.matches('<').count() == 2)
        };
        for (kind, a, b, number) in damage {
            let leaves: Vec<usize> = (0..lines.len()).filter(|i| leaf(&lines[*i])).collect();
            if leaves.is_empty() {
                break;
            }
            let i = leaves[a % leaves.len()];
            match kind {
                0 => {
                    lines.remove(i);
                }
                1 => {
                    let l = lines[i].clone();
                    let j = leaves[b % leaves.len()];
                    lines.insert(j, l);
                }
                _ => {
                    // Replace the element's text with a number.
                    let l = &lines[i];
                    if let (Some(open), Some(close)) = (l.find('>'), l.rfind("</"))
                        && open < close
                    {
                        lines[i] = format!("{}{number}{}", &l[..=open], &l[close..]);
                    }
                }
            }
        }
        let text = lines.join("\n");
        match musicxml::import(&text) {
            Ok(imported) => prop_assert!(validate(imported.document.score()).is_empty()),
            // Errors are fine, but never an invalid score.
            Err(e) => prop_assert!(!e.message.contains("did not come out valid"), "{}\n{}", e, text),
        }
    }
}

/// A score-partwise document: each part is (name, measures), with `divisions` 4
/// (a quarter note is 4) unless a measure sets its own.
fn xml(parts: &[(&str, &str)]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<score-partwise version=\"4.0\">\n<part-list>\n",
    );
    for (i, (name, _)) in parts.iter().enumerate() {
        s += &format!("<score-part id=\"P{i}\"><part-name>{name}</part-name></score-part>\n");
    }
    s += "</part-list>\n";
    for (i, (_, measures)) in parts.iter().enumerate() {
        s += &format!("<part id=\"P{i}\">\n{measures}\n</part>\n");
    }
    s + "</score-partwise>\n"
}

/// A note: pitch like "C5" or "r" for a rest, duration in sixteenths, and extra
/// elements (voice, staff, ties...) as raw XML.
fn n(pitch: &str, sixteenths: i64, extra: &str) -> String {
    let p = if pitch == "r" {
        "<rest/>".to_string()
    } else {
        let p: SpelledPitch = pitch.parse().unwrap();
        let alter = if p.alter != 0 {
            format!("<alter>{}</alter>", p.alter)
        } else {
            String::new()
        };
        format!(
            "<pitch><step>{}</step>{alter}<octave>{}</octave></pitch>",
            p.step.letter(),
            p.octave
        )
    };
    format!("<note>{p}<duration>{sixteenths}</duration>{extra}</note>\n")
}

const ATTRS: &str = "<attributes><divisions>4</divisions><key><fifths>0</fifths><mode>major</mode></key><time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>G</sign><line>2</line></clef></attributes>\n";

fn measure(content: &str) -> String {
    format!("<measure>\n{content}</measure>\n")
}

fn music(xml: &str) -> String {
    let i = import(xml);
    let text = plain(i.document.score());
    // Just the global and music lines.
    text.lines()
        .filter(|l| l.contains('|'))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn pickups_gaps_and_hidden_rests() {
    // A pickup marked implicit; a forward leaves a gap; an invisible rest is a gap.
    let m0 = format!(
        "<measure implicit=\"yes\">\n{ATTRS}{}</measure>\n",
        n("G4", 4, "")
    );
    let m1 = measure(&format!(
        "{}<forward><duration>4</duration></forward>{}{}",
        n("C5", 4, ""),
        "<note print-object=\"no\"><rest/><duration>4</duration></note>",
        n("E5", 4, "")
    ));
    assert_eq!(
        music(&xml(&[("Flute", &(m0 + &m1))])),
        "global 0-1: | pickup 1/4 time 4/4 key C major | |\nflute 0-1:  | G4:4 | C5:4 r:4 r:4 E5:4 |"
    );
}

#[test]
fn rests_off_the_grouping_stay_explicit() {
    let m1 = measure(&format!(
        "{ATTRS}{}{}{}{}",
        n("C5", 4, ""),
        n("r", 4, ""),
        n("r", 4, ""),
        n("r", 4, "")
    ));
    let m2 = measure(&format!("{}{}", n("C5", 8, ""), n("r", 8, "")));
    assert_eq!(
        music(&xml(&[("Flute", &(m1 + &m2))])),
        "global 1-2: | time 4/4 key C major | |\nflute 1-2:  | C5:4 r!:4 r!:4 r!:4 | C5:2 r:2 |"
    );
}

#[test]
fn voices_numbered_by_staff_and_cross_voice_slurs() {
    // Piano: voice 1 on the treble staff and voice 5 on the bass staff. A slur from
    // the bass (written after the treble in the file) to the treble's second chord,
    // ending on the chord's first note (so on the chord); and one on the upper notes
    // of the two chords.
    let attrs = "<attributes><divisions>4</divisions><key><fifths>0</fifths></key><time><beats>4</beats><beat-type>4</beat-type></time><staves>2</staves><clef number=\"1\"><sign>G</sign><line>2</line></clef><clef number=\"2\"><sign>F</sign><line>4</line></clef></attributes>\n";
    let m = measure(&format!(
        "{attrs}{}{}{}{}<backup><duration>16</duration></backup>{}{}",
        n("C5", 8, "<voice>1</voice><staff>1</staff>"),
        n(
            "E5",
            8,
            "<chord/><voice>1</voice><staff>1</staff><notations><slur type=\"start\" number=\"2\"/></notations>"
        ),
        n(
            "D5",
            8,
            "<voice>1</voice><staff>1</staff><notations><slur type=\"stop\"/></notations>"
        ),
        n(
            "F5",
            8,
            "<chord/><voice>1</voice><staff>1</staff><notations><slur type=\"stop\" number=\"2\"/></notations>"
        ),
        n(
            "C3",
            8,
            "<voice>5</voice><staff>2</staff><notations><slur type=\"start\"/></notations>"
        ),
        n("D3", 8, "<voice>5</voice><staff>2</staff>"),
    ));
    let i = import(&xml(&[("Piano", &m)]));
    assert_eq!(i.losses, Vec::<Loss>::new());
    assert_eq!(
        music(&xml(&[("Piano", &m)])),
        "global 1:  | time 4/4 key 0 |\npiano.1 1: | <C5 E5(>:2 <D5 F5)>:2)sp1 |\npiano.2 1: | C3:2(sp1 D3:2 |"
    );
}

#[test]
fn transposing_parts_come_in_at_concert_pitch() {
    // A B-flat clarinet in D major written (2 sharps) plays in C; its written D5
    // sounds C5.
    let cl = cl_xml();
    let fl = measure(&(ATTRS.to_string() + &n("C5", 16, "")));
    let i = import(&xml(&[("Flute", &fl), ("Clarinet", &cl)]));
    assert_eq!(i.losses, Vec::<Loss>::new());
    let s = i.document.score();
    let cl = s.parts().nth(1).unwrap();
    assert_eq!(
        cl.transposition,
        Transposition {
            diatonic: 1,
            chromatic: 2
        }
    );
    assert_eq!(
        music(&xml(&[("Flute", &fl), ("Clarinet", &cl_xml())])),
        "global 1:   | time 4/4 key C major |\nflute 1:    | C5:1 |\nclarinet 1: | C5:1 |"
    );
}

fn cl_xml() -> String {
    measure(
        &("<attributes><divisions>4</divisions><key><fifths>2</fifths><mode>major</mode></key><time><beats>4</beats><beat-type>4</beat-type></time><transpose><diatonic>-1</diatonic><chromatic>-2</chromatic></transpose></attributes>\n".to_string()
            + &n("D5", 16, "")),
    )
}

#[test]
fn tuplets_without_a_normal_type_and_notes_split_by_ties() {
    // Triplet eighths with no normal-type, then a note of 5 sixteenths (no single
    // value), which becomes a quarter tied to a sixteenth. The closing rest, one
    // double-dotted quarter, is not how Playford groups rests, so it stays explicit.
    let tm = "<time-modification><actual-notes>3</actual-notes><normal-notes>2</normal-notes></time-modification>";
    let m = format!(
        "<measure>\n<attributes><divisions>12</divisions><key><fifths>0</fifths><mode>major</mode></key><time><beats>4</beats><beat-type>4</beat-type></time></attributes>\n{}{}{}{}{}</measure>\n",
        n("C5", 4, &format!("<type>eighth</type>{tm}")),
        n("D5", 4, &format!("<type>eighth</type>{tm}")),
        n("E5", 4, &format!("<type>eighth</type>{tm}")),
        n("F5", 15, ""),
        n("r", 21, ""),
    );
    assert_eq!(
        music(&xml(&[("Flute", &m)])),
        "global 1: | time 4/4 key C major |\nflute 1:  | [3:2/8 C5:8 D5:8 E5:8] F5:4~ F5:16 r!:4.. |"
    );
}

#[test]
fn percussion_and_clef_changes() {
    // Unpitched notes keep their display position; a clef change mid-bar goes before
    // its note, and one written at the end of a bar takes effect in the next.
    let drums = measure(
        &("<attributes><divisions>4</divisions><key><fifths>0</fifths><mode>major</mode></key><time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>percussion</sign></clef></attributes>\n".to_string()
            + "<note><unpitched><display-step>C</display-step><display-octave>5</display-octave></unpitched><duration>16</duration></note>\n"),
    );
    let bsn = measure(&format!(
        "<attributes><divisions>4</divisions><time><beats>4</beats><beat-type>4</beat-type></time><clef><sign>F</sign><line>4</line></clef></attributes>\n{}<attributes><clef><sign>C</sign><line>4</line></clef></attributes>{}<attributes><clef><sign>F</sign><line>4</line></clef></attributes>",
        n("D3", 8, ""),
        n("D4", 8, "")
    )) + &measure(&n("C3", 16, ""));
    assert_eq!(
        music(&xml(&[
            ("Drums", &(drums.clone() + &measure(&n("r", 16, "")))),
            ("Bassoon", &bsn)
        ])),
        "global 1-2:  | time 4/4 key C major | |\ndrums 1-2:   | C5:1 | R |\nbassoon 1-2: | D3:2 {clef tenor} D4:2 | {clef bass} C3:1 |"
    );
}

#[test]
fn ties_reach_into_the_next_bar() {
    // The dotted half rest stays explicit: Playford would write a quarter and a half.
    let m1 = measure(&format!(
        "{ATTRS}{}{}",
        n("C5", 8, ""),
        n("E5", 8, "<tie type=\"start\"/>")
    ));
    let m2 = measure(&format!(
        "{}{}",
        n("E5", 4, "<tie type=\"stop\"/>"),
        n("r", 12, "")
    ));
    assert_eq!(
        music(&xml(&[("Flute", &(m1 + &m2))])),
        "global 1-2: | time 4/4 key C major | |\nflute 1-2:  | C5:2 E5:2~ | E5:4 r!:2. |"
    );
}

#[test]
fn losses_are_reported_where_they_are() {
    let m1 = measure(&format!(
        "{ATTRS}<direction><direction-type><dynamics><p/></dynamics></direction-type></direction>\n{}{}{}",
        "<note><grace/><pitch><step>B</step><octave>4</octave></pitch><type>eighth</type></note>\n",
        n(
            "C5",
            8,
            "<notations><articulations><staccato/></articulations></notations><lyric><text>la</text></lyric>"
        ),
        n("D5", 8, ""),
    ));
    let m2 = measure(&format!(
        "<barline location=\"left\"><repeat direction=\"forward\"/></barline>{}",
        n("C5", 16, "")
    ));
    let i = import(&xml(&[("Flute", &(m1 + &m2))]));
    let got: Vec<(String, Option<String>, Option<i64>)> = i
        .losses
        .iter()
        .map(|l| (l.what.clone(), l.detail.clone(), l.bar))
        .collect();
    let want = [
        ("dynamics", Some("p"), 1),
        ("grace note", None, 1),
        ("articulation", Some("staccato"), 1),
        ("lyrics", None, 1),
        ("repeat", Some("forward"), 2),
    ];
    assert_eq!(
        got,
        want.iter()
            .map(|(w, d, b)| (w.to_string(), d.map(str::to_string), Some(*b)))
            .collect::<Vec<_>>()
    );
    assert!(
        i.losses
            .iter()
            .all(|l| l.part.as_deref() == Some("Flute") && l.line.is_some())
    );
    let groups = musicxml::summarize(&i.losses);
    assert_eq!(groups.len(), 5);
    assert_eq!(
        i.losses[0].place(),
        format!("Flute, bar 1 (line {})", i.losses[0].line.unwrap())
    );
    // The music itself is all there.
    assert_eq!(
        plain(i.document.score())
            .lines()
            .filter(|l| l.starts_with("flute"))
            .collect::<Vec<_>>(),
        ["flute 1-2:  | C5:2 D5:2 | C5:1 |"]
    );
}

#[test]
fn repeated_part_names_are_numbered() {
    let m = measure(&(ATTRS.to_string() + &n("C5", 16, "")));
    let i = import(&xml(&[("Guitar", &m), ("Guitar", &m)]));
    let names: Vec<String> = i.document.score().parts().map(|p| p.name.clone()).collect();
    assert_eq!(names, ["Guitar", "Guitar 2"]);
    assert_eq!(i.losses[0].what, "repeated part name");
}

#[test]
fn unreadable_files_are_refused() {
    for (text, want) in [
        ("not xml", "not readable XML"),
        ("<score-timewise/>", "timewise"),
        ("<html/>", "not a MusicXML score"),
        ("<score-partwise><part-list/></score-partwise>", "no parts"),
        (
            "<score-partwise><part id=\"P1\"/></score-partwise>",
            "no measures",
        ),
        (
            "<score-partwise><part id=\"P1\"><measure><attributes><divisions>999983</divisions></attributes></measure><measure><attributes><divisions>999979</divisions></attributes></measure></part></score-partwise>",
            "too fine",
        ),
    ] {
        let e = musicxml::import(text)
            .err()
            .unwrap_or_else(|| panic!("{text} imported"));
        assert!(e.message.contains(want), "{text}: {e}");
    }
    // Entity declarations are refused before parsing: neither external files nor
    // entities that expand to far more text than the file holds are read.
    let external = "<?xml version=\"1.0\"?>\n<!DOCTYPE score-partwise [<!ENTITY secret SYSTEM \"file:///etc/passwd\">]>\n<score-partwise><work><work-title>&secret;</work-title></work></score-partwise>";
    let mut laughs =
        String::from("<?xml version=\"1.0\"?>\n<!DOCTYPE score-partwise [<!ENTITY a \"");
    laughs += &"x".repeat(100_000);
    laughs += "\">]>\n<score-partwise><part-list><score-part id=\"P1\"><part-name>";
    laughs += &"&a;".repeat(100_000);
    laughs += "</part-name></score-part></part-list></score-partwise>";
    for text in [external, &laughs] {
        let e = musicxml::import(text).err().expect("refused");
        assert!(e.message.contains("declares XML entities"), "{e}");
        assert_eq!(e.line, Some(2));
    }
    // A plain MusicXML DOCTYPE is fine.
    let plain_doctype = xml(&[("Flute", &measure(&(ATTRS.to_string() + &n("C5", 16, ""))))]).replacen(
        "<score-partwise",
        "<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \"http://www.musicxml.org/dtds/partwise.dtd\">\n<score-partwise",
        1,
    );
    import(&plain_doctype);
}

#[test]
fn scores_with_too_many_bars_are_refused_early() {
    let too_many_bars = xml(&[("Flute", &"<measure/>\n".repeat(MAX_MEASURES + 1))]);
    let e = musicxml::import(&too_many_bars).err().expect("refused");
    assert!(e.message.contains("bars"), "{e}");
}

#[test]
fn scores_with_too_many_parts_are_refused_before_they_are_read() {
    let parts: Vec<(String, String)> = (0..=MAX_PARTS)
        .map(|i| (format!("Part {i}"), "<measure/>\n".to_string()))
        .collect();
    let refs: Vec<(&str, &str)> = parts
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let e = musicxml::import(&xml(&refs)).err().expect("refused");
    assert!(e.message.contains("at most 256"), "{e}");
}

#[test]
fn files_may_be_utf16_or_carry_a_byte_order_mark() {
    let text = xml(&[("Flute", &measure(&(ATTRS.to_string() + &n("C5", 16, ""))))]);
    let mut utf8 = vec![0xEF, 0xBB, 0xBF];
    utf8.extend(text.as_bytes());
    let mut le = vec![0xFF, 0xFE];
    le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let mut be = vec![0xFE, 0xFF];
    be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
    for bytes in [utf8, le, be] {
        let i = musicxml::import_bytes(&bytes).unwrap();
        assert_eq!(i.document.score().event_count(), 1);
    }
    assert!(
        musicxml::import_bytes(&[0xC3, 0x28])
            .err()
            .unwrap()
            .message
            .contains("not UTF-8")
    );
}

#[test]
fn tuplet_brackets_group_their_notes() {
    // Four quarters in the time of two, bracketed, with no normal type: one tuplet,
    // not four one-note tuplets.
    let tm = "<time-modification><actual-notes>4</actual-notes><normal-notes>2</normal-notes></time-modification>";
    let mark = |kind: &str| format!("<notations><tuplet type=\"{kind}\"/></notations>");
    let m = measure(&format!(
        "{ATTRS}{}{}{}{}{}",
        n(
            "C5",
            2,
            &format!("<type>quarter</type>{tm}{}", mark("start"))
        ),
        n("D5", 2, &format!("<type>quarter</type>{tm}")),
        n("E5", 2, &format!("<type>quarter</type>{tm}")),
        n(
            "F5",
            2,
            &format!("<type>quarter</type>{tm}{}", mark("stop"))
        ),
        n("G5", 8, ""),
    ));
    assert_eq!(
        music(&xml(&[("Flute", &m)])),
        "global 1: | time 4/4 key C major |\nflute 1:  | [4:2/4 C5:4 D5:4 E5:4 F5:4] G5:2 |"
    );
}

fn one_bar(direction: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<score-partwise version="4.0">
  <part-list><score-part id="P1"><part-name>Flute</part-name></score-part></part-list>
  <part id="P1"><measure number="1">
    <attributes><divisions>1</divisions><time><beats>2</beats><beat-type>4</beat-type></time></attributes>
    {direction}
    <note><pitch><step>C</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type></note>
    <note><pitch><step>D</step><octave>5</octave></pitch><duration>1</duration><type>quarter</type></note>
  </measure></part>
</score-partwise>"#
    )
}

#[test]
fn tempo_marks_are_imported_at_the_start_of_a_bar() {
    let metronome = r#"<direction><direction-type><words>Brisk</words></direction-type><direction-type><metronome><beat-unit>half</beat-unit><beat-unit-dot/><per-minute>50</per-minute></metronome></direction-type><sound tempo="150"/></direction>"#;
    let got = import(&one_bar(metronome));
    assert_eq!(got.losses, Vec::<Loss>::new());
    let t = got.document.score().tempo_at(0).unwrap().clone();
    assert_eq!(
        (t.beat.base, t.beat.dots, t.per_minute, t.text.as_deref()),
        (BaseValue::Half, 1, 50, Some("Brisk"))
    );

    // A playback tempo alone becomes quarter notes a minute.
    let got = import(&one_bar(
        r#"<direction><direction-type><words> </words></direction-type><sound tempo="99.6"/></direction>"#,
    ));
    assert_eq!(got.document.score().tempo_at(0).unwrap().per_minute, 100);

    // A mark after the start of the bar is reported, not moved.
    let late = one_bar("").replace(
        "<note><pitch><step>D</step>",
        r#"<direction><direction-type><metronome><beat-unit>quarter</beat-unit><per-minute>60</per-minute></metronome></direction-type></direction><note><pitch><step>D</step>"#,
    );
    let got = import(&late);
    assert!(got.document.score().tempo_at(0).is_none());
    assert_eq!(got.losses.len(), 1, "{:?}", got.losses);
    assert!(
        got.losses[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("after the start of a bar")
    );
}

#[test]
fn chord_symbols_of_every_quality_come_back() {
    let suffixes = [
        "", "m", "dim", "aug", "5", "sus2", "sus4", "6", "m6", "7", "maj7", "m7", "m7b5", "dim7",
        "m(maj7)", "7sus4", "add9", "9", "maj9", "m9",
    ];
    let roots = ["C", "F#", "Bb", "Eb", "G", "Ab", "D", "C#", "A", "E"];
    let cells: Vec<String> = (0..10)
        .map(|i| {
            let bass = if i == 4 { "/E" } else { "" };
            format!(
                "{}{}{bass}:4 r:8 {}{}:8 ~:2",
                roots[i],
                suffixes[2 * i],
                roots[(i + 3) % 10],
                suffixes[2 * i + 1]
            )
        })
        .collect();
    // A transposing part: chord symbols are written at its written pitch.
    let text = format!(
        "ptf 1\npart cl \"Clarinet\" instrument \"clarinet-bb\" clefs treble transpose 1/2\n\
         harmony 1-10: | {} |\ncl 1-10: | {} |\n",
        cells.join(" | "),
        ["C5:2. D5:4"; 10].join(" | ")
    );
    let doc = ptf::load(&text).unwrap();
    let xml = musicxml::export(doc.score()).unwrap();
    assert!(
        xml.contains("<root-step>D</root-step>"),
        "C is written D for a B-flat clarinet"
    );
    let back = import(&xml);
    assert_eq!(back.losses, Vec::<Loss>::new());
    assert_eq!(plain(back.document.score()), plain(doc.score()));
}

#[test]
fn chords_playford_cannot_hold_are_reported() {
    let xml = r#"<?xml version="1.0"?>
<score-partwise version="4.0"><part-list><score-part id="P1"><part-name>A</part-name></score-part></part-list>
<part id="P1"><measure number="1"><attributes><divisions>1</divisions><time><beats>4</beats><beat-type>4</beat-type></time></attributes>
<harmony><root><root-step>C</root-step></root><kind>dominant-13th</kind></harmony>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>2</duration><type>half</type></note>
<harmony><root><root-step>G</root-step></root><kind>dominant</kind><degree><degree-value>9</degree-value><degree-alter>1</degree-alter><degree-type>alter</degree-type></degree></harmony>
<harmony><root><root-step>F</root-step></root><kind>major</kind><offset>1</offset></harmony>
<note><pitch><step>C</step><octave>4</octave></pitch><duration>2</duration><type>half</type></note>
</measure></part></score-partwise>"#;
    let back = import(xml);
    let lost: Vec<&str> = back.losses.iter().map(|l| l.what.as_str()).collect();
    assert_eq!(lost, ["chord symbol", "chord symbol"]);
    let spans = back.document.score().harmony_spans();
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].1.harmony.symbol, "F");
    assert_eq!(spans[0].1.start.offset, Fraction::new(3, 4));
}

#[test]
fn an_unknown_instrument_name_is_read_by_its_sound() {
    let m = measure(&(ATTRS.to_string() + &n("C5", 16, "")));
    let text = xml(&[("Fiddle", &m), ("Lute", &m), ("Bratsche", &m)])
        .replace(
            "<part-name>Fiddle</part-name>",
            "<part-name>Fiddle</part-name><score-instrument id=\"P0-I1\"><instrument-name>Fiddle</instrument-name><instrument-sound>strings.fiddle</instrument-sound></score-instrument>",
        )
        .replace(
            "<part-name>Lute</part-name>",
            "<part-name>Lute</part-name><score-instrument id=\"P1-I1\"><instrument-name>Lute</instrument-name><instrument-sound>pluck.lute</instrument-sound></score-instrument>",
        )
        .replace(
            "<part-name>Bratsche</part-name>",
            "<part-name>Bratsche</part-name><score-instrument id=\"P2-I1\"><instrument-name>Bratsche</instrument-name><instrument-sound>strings.viola</instrument-sound></score-instrument>",
        );
    let i = import(&text);
    let instruments: Vec<Option<String>> = i
        .document
        .score()
        .parts()
        .map(|p| p.instrument.clone())
        .collect();
    // Fiddle is in the table by name; a lute is not, by name or sound; Bratsche is a
    // viola by its sound.
    assert_eq!(
        instruments,
        [
            Some("Fiddle".into()),
            Some("Lute".into()),
            Some("viola".into())
        ]
    );
}

#[test]
fn the_paper_comes_and_goes_as_the_page_layout() {
    let text =
        "ptf 1\npaper a4\npart p \"P\" clefs treble\nglobal 1: | time 4/4 |\np 1: | C5:1 |\n";
    let doc = ptf::load(text).unwrap();
    let xml = musicxml::export(doc.score()).unwrap();
    assert!(xml.contains("<page-height>1697.14</page-height>"), "{xml}");
    assert_eq!(import(&xml).document.score().metadata().paper, Paper::A4);
    // Letter for a Letter page, and for a file that gives none.
    let letter = xml
        .replace("1697.14", "1596.57")
        .replace("1200.00", "1233.71");
    assert_eq!(
        import(&letter).document.score().metadata().paper,
        Paper::Letter
    );
    let start = xml.find("<defaults>").unwrap();
    let end = xml.find("</defaults>").unwrap() + "</defaults>".len();
    let none = format!("{}{}", &xml[..start], &xml[end..]);
    assert_eq!(
        import(&none).document.score().metadata().paper,
        Paper::Letter
    );
    // A4 by its size, however the file scales its tenths, and either way round.
    let scaled = xml
        .replace(
            "<millimeters>7</millimeters>",
            "<millimeters>3.5</millimeters>",
        )
        .replace(
            "<page-height>1697.14</page-height>",
            "<page-height>2400</page-height>",
        )
        .replace(
            "<page-width>1200.00</page-width>",
            "<page-width>3394.29</page-width>",
        );
    assert_eq!(import(&scaled).document.score().metadata().paper, Paper::A4);
}
