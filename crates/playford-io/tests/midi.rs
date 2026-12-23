//! MIDI export, read back with a small Standard MIDI File reader.

#[path = "../../playford-core/tests/common/edits.rs"]
mod edits;

use std::collections::HashMap;

use edits::*;
use playford_core::*;
use playford_io::{midi, ptf};
use proptest::prelude::*;

/// One event of a track: its time in ticks and its bytes (status first).
type Timed = (u64, Vec<u8>);

struct Smf {
    format: u16,
    division: u16,
    tracks: Vec<Vec<Timed>>,
}

fn read_vlq(b: &[u8], i: &mut usize) -> u64 {
    let mut n = 0u64;
    loop {
        let byte = b[*i];
        *i += 1;
        n = (n << 7) | u64::from(byte & 0x7F);
        if byte & 0x80 == 0 {
            return n;
        }
    }
}

/// Reads a file the way a player would, checking its structure as it goes.
fn read(bytes: &[u8]) -> Smf {
    assert_eq!(&bytes[0..4], b"MThd");
    assert_eq!(u32::from_be_bytes(bytes[4..8].try_into().unwrap()), 6);
    let format = u16::from_be_bytes([bytes[8], bytes[9]]);
    let count = u16::from_be_bytes([bytes[10], bytes[11]]);
    let division = u16::from_be_bytes([bytes[12], bytes[13]]);
    let mut at = 14;
    let mut tracks = Vec::new();
    for _ in 0..count {
        assert_eq!(&bytes[at..at + 4], b"MTrk");
        let len = u32::from_be_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let body = &bytes[at + 8..at + 8 + len];
        at += 8 + len;
        let (mut i, mut now, mut events) = (0, 0u64, Vec::new());
        let mut ended = false;
        while i < body.len() {
            assert!(!ended, "events after the end of the track");
            now += read_vlq(body, &mut i);
            let status = body[i];
            let size = match status & 0xF0 {
                0x80 | 0x90 => 3,
                0xC0 => 2,
                0xF0 => {
                    assert_eq!(status, 0xFF, "only meta events are written");
                    let mut j = i + 2;
                    let len = read_vlq(body, &mut j) as usize;
                    j - i + len
                }
                s => panic!("unexpected status {s:#x}"),
            };
            if body[i..].starts_with(&[0xFF, 0x2F, 0x00]) {
                ended = true;
            }
            events.push((now, body[i..i + size].to_vec()));
            i += size;
        }
        assert!(ended, "every track ends with an end-of-track event");
        tracks.push(events);
    }
    assert_eq!(at, bytes.len(), "nothing after the last track");
    Smf {
        format,
        division,
        tracks,
    }
}

/// The note-ons of a track: (tick, key), and each one's length in ticks.
fn notes(track: &[Timed]) -> Vec<(u64, u8, u64)> {
    let mut open: HashMap<u8, Vec<u64>> = HashMap::new();
    let mut out = Vec::new();
    for (t, e) in track {
        match e[0] & 0xF0 {
            0x90 => open.entry(e[1]).or_default().push(*t),
            0x80 => {
                let start = open
                    .get_mut(&e[1])
                    .and_then(|v| (!v.is_empty()).then(|| v.remove(0)));
                let start = start.expect("a note-off follows its note-on");
                out.push((start, e[1], t - start));
            }
            _ => {}
        }
    }
    assert!(open.values().all(Vec::is_empty), "every note is turned off");
    out.sort();
    out
}

fn metas(track: &[Timed], kind: u8) -> Vec<(u64, Vec<u8>)> {
    track
        .iter()
        .filter(|(_, e)| e[0] == 0xFF && e[1] == kind)
        .map(|(t, e)| (*t, e[3..].to_vec()))
        .collect()
}

const SCORE: &str = r#"ptf 1
title "Test"
part cl "Clarinet" instrument "clarinet-bb" clefs treble transpose 1/2
part pno "Piano" clefs treble bass
global 0-2: | pickup 1/4 time 3/4 key G major tempo 4.=60 | | tempo 2=80 |
cl 0-2:    | D5:4 | G5:4 [3:2/8 A5:8 G5:8 F#5:8] B5:4~ | B5:2. |
pno.1 0-2: | r:4 | <G4 B4 D5>:2. | R |
pno.2 0-2: | r:4 | G3:2.~ | G3:2 r:4 |
"#;

#[test]
fn notes_tempos_and_programs_are_written() {
    let doc = ptf::load(SCORE).unwrap();
    let smf = read(&midi::export(doc.score()));
    assert_eq!((smf.format, smf.division, smf.tracks.len()), (1, 480, 3));

    let conductor = &smf.tracks[0];
    assert_eq!(metas(conductor, 0x03), [(0, b"Test".to_vec())]);
    assert_eq!(metas(conductor, 0x58), [(0, vec![3, 2, 24, 8])]);
    assert_eq!(metas(conductor, 0x59), [(0, vec![1, 0])]);
    // Dotted quarter = 60 is 90 quarters a minute; half = 80 is 160. Bar 2 starts
    // after the quarter-note pickup and a 3/4 bar: 4 quarters.
    let tempo = |us: u32| us.to_be_bytes()[1..].to_vec();
    assert_eq!(
        metas(conductor, 0x51),
        [(0, tempo(666_667)), (4 * 480, tempo(375_000))]
    );

    let clarinet = &smf.tracks[1];
    assert_eq!(metas(clarinet, 0x03), [(0, b"Clarinet".to_vec())]);
    assert!(
        clarinet.contains(&(0, vec![0xC0, 71])),
        "program 72, Clarinet"
    );
    // Concert pitch, the triplet at 160 ticks apart, and the tied B joined.
    assert_eq!(
        notes(clarinet),
        [
            (0, 74, 480),
            (480, 79, 480),
            (960, 81, 160),
            (1120, 79, 160),
            (1280, 78, 160),
            (1440, 83, 480 + 1440),
        ]
    );

    let piano = &smf.tracks[2];
    assert!(piano.contains(&(0, vec![0xC1, 0])), "channel 2, piano");
    assert_eq!(
        notes(piano),
        [
            (480, 55, 1440 + 960),
            (480, 67, 1440),
            (480, 71, 1440),
            (480, 74, 1440)
        ]
    );
}

#[test]
fn channel_ten_is_left_for_percussion() {
    let mut text = String::from("ptf 1\n");
    for i in 0..17 {
        text += &format!("part p{i} \"Part {i}\" clefs treble\n");
    }
    text += "global 1: | |\n";
    let doc = ptf::load(&text).unwrap();
    let smf = read(&midi::export(doc.score()));
    let channels: Vec<u8> = smf.tracks[1..]
        .iter()
        .map(|t| t.iter().find(|(_, e)| e[0] & 0xF0 == 0xC0).unwrap().1[0] & 0x0F)
        .collect();
    assert_eq!(
        channels,
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 0, 1]
    );
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Every score exports to a well-formed file with one track per part, in which
    /// every note is turned off and every note that is not tied into sounds once.
    #[test]
    fn every_score_exports_a_well_formed_file(ops in prop::collection::vec(op_strategy(), 1..40)) {
        let mut doc = start();
        for op in &ops {
            if let Some(tx) = to_transaction(doc.score(), op) {
                let _ = doc.apply(&tx);
            }
        }
        let s = doc.score();
        let smf = read(&midi::export(s));
        prop_assert_eq!(smf.tracks.len(), s.part_count() + 1);
        let tied_into: std::collections::HashSet<NoteId> = sorted_notes(s)
            .iter()
            .filter_map(|n| s.note(*n)?.tie_to)
            .collect();
        for (part, track) in s.parts().zip(&smf.tracks[1..]) {
            let sounding = part
                .staves
                .iter()
                .flat_map(|st| s.measures().filter_map(|m| s.staff_measure(*st, m.id)).collect::<Vec<_>>())
                .flat_map(|sm| sm.voices.values().flatten().copied().collect::<Vec<_>>())
                .filter_map(|e| s.event(e))
                .flat_map(|ev| ev.notes().map(|n| n.id).collect::<Vec<_>>())
                .filter(|n| !tied_into.contains(n))
                .count();
            prop_assert_eq!(notes(track).len(), sounding);
        }
    }
}
