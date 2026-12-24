//! Chord symbols: harmony spans as MusicXML `<harmony>` elements and back.
//!
//! Export writes each span whose symbol `playford-theory` can read as a `<harmony>`
//! above the top part, where it starts, and a `<harmony>` of kind `none` (N.C.) where
//! a span ends and no other starts. Roman numerals, keys, functions, cadences,
//! confidences, reasons and notes are not written, nor are symbols that cannot be read.
//! Import reads `<harmony>` in every part; each lasts until the next one, in any part,
//! or the end of the score.

use playford_core::{Fraction, MeasureId, Score, SpelledPitch, Step, Transposition};
use playford_theory::{ChordSymbol, PitchName, Quality};

/// A MusicXML `kind`, and the one `<degree>` added to it, for each quality.
fn kind(q: Quality) -> (&'static str, Option<(u8, i8)>) {
    match q {
        Quality::Major => ("major", None),
        Quality::Minor => ("minor", None),
        Quality::Diminished => ("diminished", None),
        Quality::Augmented => ("augmented", None),
        Quality::Power => ("power", None),
        Quality::Sus2 => ("suspended-second", None),
        Quality::Sus4 => ("suspended-fourth", None),
        Quality::Major6 => ("major-sixth", None),
        Quality::Minor6 => ("minor-sixth", None),
        Quality::Dominant7 => ("dominant", None),
        Quality::Major7 => ("major-seventh", None),
        Quality::Minor7 => ("minor-seventh", None),
        Quality::HalfDiminished7 => ("half-diminished", None),
        Quality::Diminished7 => ("diminished-seventh", None),
        Quality::MinorMajor7 => ("major-minor", None),
        Quality::Dominant7Sus4 => ("suspended-fourth", Some((7, -1))),
        Quality::Add9 => ("major", Some((9, 0))),
        Quality::Dominant9 => ("dominant-ninth", None),
        Quality::Major9 => ("major-ninth", None),
        Quality::Minor9 => ("minor-ninth", None),
    }
}

/// The quality for a MusicXML `kind` and its added degrees, if Playford has one.
pub(super) fn quality(kind_name: &str, added: &[(u8, i8)]) -> Option<Quality> {
    let base = match kind_name {
        "major" => Quality::Major,
        "minor" => Quality::Minor,
        "diminished" => Quality::Diminished,
        "augmented" => Quality::Augmented,
        "power" => Quality::Power,
        "suspended-second" => Quality::Sus2,
        "suspended-fourth" => Quality::Sus4,
        "major-sixth" => Quality::Major6,
        "minor-sixth" => Quality::Minor6,
        "dominant" => Quality::Dominant7,
        "major-seventh" => Quality::Major7,
        "minor-seventh" => Quality::Minor7,
        "half-diminished" => Quality::HalfDiminished7,
        "diminished-seventh" => Quality::Diminished7,
        "major-minor" => Quality::MinorMajor7,
        "dominant-ninth" => Quality::Dominant9,
        "major-ninth" => Quality::Major9,
        "minor-ninth" => Quality::Minor9,
        _ => return None,
    };
    match (base, added) {
        (q, []) => Some(q),
        (Quality::Sus4, [(7, -1)]) => Some(Quality::Dominant7Sus4),
        (Quality::Major, [(9, 0)]) => Some(Quality::Add9),
        _ => None,
    }
}

/// What a `<harmony>` says: a chord, or no chord (N.C.).
pub(super) type Mark = Option<ChordSymbol>;

/// The marks to write in each measure, by offset, in order.
pub(super) fn marks(score: &Score) -> Vec<Vec<(Fraction, Mark)>> {
    let n = score.measure_count();
    let mut out = vec![Vec::new(); n];
    let index = |m: MeasureId| score.measure_index(m);
    let spans = score.harmony_spans();
    let mut ends: Vec<(usize, Fraction)> = Vec::new();
    let mut starts: Vec<(usize, Fraction)> = Vec::new();
    for (_, h) in &spans {
        let Some(sym) = ChordSymbol::parse(&h.harmony.symbol) else {
            continue;
        };
        let Some(i) = index(h.start.measure) else {
            continue;
        };
        out[i].push((h.start.offset, Some(sym)));
        starts.push((i, h.start.offset));
        if let Some(e) = index(h.end.measure) {
            // An end at a bar line is the start of the next bar.
            if h.end.offset == score.measure_length(e) {
                if e + 1 < n {
                    ends.push((e + 1, Fraction::ZERO));
                }
            } else {
                ends.push((e, h.end.offset));
            }
        }
    }
    for e in ends {
        if !starts.contains(&e) {
            out[e.0].push((e.1, None));
        }
    }
    for m in &mut out {
        m.sort_by_key(|(o, _)| *o);
    }
    out
}

/// A name as written in a part with transposition `t`.
fn written(p: PitchName, t: Transposition) -> PitchName {
    let w = super::export::written_pitch(
        SpelledPitch {
            step: p.step,
            alter: p.alter,
            octave: 4,
        },
        t,
    );
    PitchName {
        step: w.step,
        alter: w.alter,
    }
}

/// A name written in a part with transposition `t`, at concert pitch.
pub(super) fn concert(p: PitchName, t: Transposition) -> PitchName {
    written(
        p,
        Transposition {
            diatonic: t.diatonic.saturating_neg(),
            chromatic: t.chromatic.saturating_neg(),
        },
    )
}

/// The `<harmony>` element's lines for a mark, with `offset` divisions after the note
/// it is written before.
pub(super) fn element(mark: &Mark, offset: i64, t: Transposition) -> Vec<String> {
    let mut l = vec!["<harmony>".to_string()];
    let root = |tag: &str, p: PitchName, l: &mut Vec<String>| {
        let p = written(p, t);
        let (s, a) = (p.step.letter(), p.alter);
        l.push(format!("  <{tag}>"));
        l.push(format!("    <{tag}-step>{s}</{tag}-step>"));
        if a != 0 {
            l.push(format!("    <{tag}-alter>{a}</{tag}-alter>"));
        }
        l.push(format!("  </{tag}>"));
    };
    match mark {
        Some(sym) => {
            root("root", sym.root, &mut l);
            let (k, degree) = kind(sym.quality);
            l.push(format!(
                "  <kind text=\"{}\">{k}</kind>",
                super::export::escape(sym.quality.suffix())
            ));
            if let Some(b) = sym.bass {
                root("bass", b, &mut l);
            }
            if let Some((value, alter)) = degree {
                l.push("  <degree>".into());
                l.push(format!("    <degree-value>{value}</degree-value>"));
                l.push(format!("    <degree-alter>{alter}</degree-alter>"));
                l.push("    <degree-type>add</degree-type>".into());
                l.push("  </degree>".into());
            }
        }
        None => {
            root(
                "root",
                PitchName {
                    step: Step::C,
                    alter: 0,
                },
                &mut l,
            );
            l.push("  <kind text=\"N.C.\">none</kind>".into());
        }
    }
    if offset != 0 {
        l.push(format!("  <offset>{offset}</offset>"));
    }
    l.push("</harmony>".into());
    l
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_quality_maps_both_ways() {
        for q in Quality::ALL {
            let (k, d) = kind(q);
            let added: Vec<(u8, i8)> = d.into_iter().collect();
            assert_eq!(quality(k, &added), Some(q), "{q:?}");
        }
    }
}
