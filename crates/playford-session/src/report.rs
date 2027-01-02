//! Turning results into text for people: errors with their place, and diffs as short
//! readable lines.

use std::fmt::Write as _;

use playford_core::{
    Change, Clef, ClefInfo, CommandError, EventInfo, KeySignature, MeasureInfo, MeasureKind,
    NoteValue, PartId, Score, ScoreDiff, SlurInfo, TimeSignature,
};
use playford_io::ptf::PtfError;

/// One PTF error as `path:line:column: bar N: message`, with the hint on its own line.
pub fn ptf_error(path: &str, e: &PtfError) -> String {
    let mut s = String::from(path);
    if let Some(l) = e.line {
        let _ = write!(s, ":{l}");
        if let Some(c) = e.column {
            let _ = write!(s, ":{c}");
        }
    }
    s.push_str(": ");
    if let Some(b) = e.bar {
        let _ = write!(s, "bar {b}: ");
    }
    s.push_str(&e.message);
    if let Some(h) = &e.hint {
        let _ = write!(s, "\n  hint: {h}");
    }
    s
}

pub fn command_error(e: &CommandError) -> String {
    let mut s = String::new();
    if let Some(i) = e.command_index {
        let _ = write!(s, "command {}: ", i + 1);
    }
    s.push_str(&e.message);
    if let Some(p) = &e.position {
        let _ = write!(s, " ({p})");
    }
    if let Some(h) = &e.hint {
        let _ = write!(s, "\n  hint: {h}");
    }
    s
}

fn value(v: NoteValue) -> String {
    v.describe()
}

fn event(e: &EventInfo) -> String {
    let tied = e.notes.iter().any(|n| n.tie_to.is_some());
    let what = match e.notes.as_slice() {
        [] => "rest".to_string(),
        [n] => n.pitch.to_string(),
        ns => format!(
            "chord {}",
            ns.iter()
                .map(|n| n.pitch.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        ),
    };
    let mut s = format!("{what} {}", value(e.value));
    if e.tuplet.is_some() {
        s.push_str(" (in a tuplet)");
    }
    if tied {
        s.push_str(", tied");
    }
    s
}

/// "Violin, bar 2, beat 1", with the staff and voice when they are not the only ones.
fn place(score: &Score, e: &EventInfo) -> String {
    let mut s = part_name(score, e.part);
    if let Some(p) = score.part(e.part)
        && p.staves.len() > 1
        && let Some(i) = p.staves.index_of(&e.staff)
    {
        let _ = write!(s, " staff {}", i + 1);
    }
    if e.voice != 1 {
        let _ = write!(s, " voice {}", e.voice);
    }
    format!("{s}, {}", e.position)
}

fn part_name(score: &Score, id: PartId) -> String {
    score
        .part(id)
        .map_or_else(|| id.to_string(), |p| safe(&p.name))
}

/// Like [`safe`], but keeps line breaks: for multi-line messages that may quote input.
pub fn safe_lines(s: &str) -> String {
    s.split('\n').map(safe).collect::<Vec<_>>().join("\n")
}

/// Text from a score, with control characters escaped so it cannot rewrite the
/// terminal, and bidirectional controls and invisible characters escaped so it
/// cannot pass for other text. Core already refuses control characters and
/// bidirectional controls; this is a second line of defence.
pub fn safe(s: &str) -> String {
    let hidden = |c: char| {
        c.is_control() || playford_core::is_bidi_control(c) || playford_core::is_invisible(c)
    };
    if s.chars().any(hidden) {
        s.chars()
            .flat_map(|c| {
                if hidden(c) {
                    c.escape_default().collect::<Vec<_>>()
                } else {
                    vec![c]
                }
            })
            .collect()
    } else {
        s.to_string()
    }
}

fn clef(c: Clef) -> &'static str {
    match c {
        Clef::Treble => "treble",
        Clef::Bass => "bass",
        Clef::Alto => "alto",
        Clef::Tenor => "tenor",
        Clef::Treble8vb => "treble 8vb",
        Clef::Percussion => "percussion",
    }
}

/// "Piano, bar 1, beat 1 to bar 2, beat 3".
fn slur_place(s: &Score, info: &SlurInfo) -> String {
    let name = s
        .part(info.part)
        .map_or_else(|| "?".to_string(), |p| safe(&p.name));
    format!("{name}, {} to {}", info.start.position, info.end.position)
}

/// "Bassoon, bar 3, beat 2" (with the staff number for parts with several).
fn clef_place(s: &Score, at: &ClefInfo) -> String {
    let Some(part) = s.part(at.part) else {
        return at.position.clone();
    };
    let name = safe(&part.name);
    match part.staves.index_of(&at.staff) {
        Some(i) if part.staves.len() > 1 => format!("{name} staff {}, {}", i + 1, at.position),
        _ => format!("{name}, {}", at.position),
    }
}

fn time(t: TimeSignature) -> String {
    format!("{}/{}", t.numerator, t.denominator)
}

/// "D major", or for a key without a mode "2 sharps", as descriptions say it.
fn key(k: KeySignature) -> String {
    playford_core::key_words(k)
}

/// A bar's own change of `what` (time, key, tempo mark): added, removed or
/// changed. A bar with none of its own keeps what came before.
fn own_change<T: PartialEq>(
    what: &str,
    before: &Option<T>,
    after: &Option<T>,
    words: impl Fn(&T) -> String,
) -> Option<String> {
    match (before, after) {
        (b, a) if b == a => None,
        (None, Some(a)) => Some(format!("{what} change to {}", words(a))),
        (Some(b), None) => Some(format!("{what} change to {} removed", words(b))),
        (Some(b), Some(a)) => Some(format!("{what} {} becomes {}", words(b), words(a))),
        (None, None) => None,
    }
}

fn kind(k: MeasureKind) -> String {
    match k {
        MeasureKind::Regular => "regular".into(),
        MeasureKind::Pickup { length } => format!("pickup of {length}"),
        MeasureKind::Irregular { length } => format!("irregular, {length} long"),
        MeasureKind::Free { length } => format!("free, {length} long"),
    }
}

fn measure_changes(b: &MeasureInfo, a: &MeasureInfo) -> Vec<String> {
    let mut out = Vec::new();
    out.extend(own_change("time", &b.time, &a.time, |t| time(*t)));
    out.extend(own_change("key", &b.key, &a.key, |k| key(*k)));
    out.extend(own_change(
        "tempo",
        &b.tempo,
        &a.tempo,
        playford_core::tempo_words,
    ));
    if b.kind != a.kind {
        out.push(format!("{} becomes {}", kind(b.kind), kind(a.kind)));
    }
    out
}

/// A harmony span's content as written: "G7 = V7 in C major".
fn harmony(h: &playford_core::Harmony) -> String {
    let mut out = h.symbol.clone();
    if let Some(r) = &h.roman {
        out += &format!(" = {r}");
    }
    if let Some(k) = &h.key {
        out += &format!(" in {k}");
    }
    out
}

/// One line per change.
pub fn diff_lines(before: &Score, after: &Score, d: &ScoreDiff) -> Vec<String> {
    d.changes
        .iter()
        .map(|c| match c {
            Change::Metadata {
                field,
                before,
                after,
            } => format!(
                "{field}: {} becomes {}",
                before
                    .as_deref()
                    .map_or("none".into(), |s| format!("{s:?}")),
                after.as_deref().map_or("none".into(), |s| format!("{s:?}"))
            ),
            Change::PartAdded { after: p, .. } => format!("added part {:?}", p.name),
            Change::PartRemoved { before: p, .. } => format!("removed part {:?}", p.name),
            Change::PartChanged {
                before: b,
                after: a,
                ..
            } => {
                let mut said = Vec::new();
                if b.name != a.name {
                    said.push(format!(
                        "part {:?} renamed to {:?}",
                        safe(&b.name),
                        safe(&a.name)
                    ));
                }
                if b.transposition != a.transposition {
                    said.push(format!(
                        "part {:?} now {}",
                        safe(&a.name),
                        a.transposition.words()
                    ));
                }
                if !said.is_empty() {
                    said.join("; ")
                } else if b.clefs != a.clefs {
                    let names =
                        |c: &[Clef]| c.iter().map(|c| clef(*c)).collect::<Vec<_>>().join(", ");
                    format!(
                        "part {:?}: clefs {} becomes {}",
                        safe(&a.name),
                        names(&b.clefs),
                        names(&a.clefs)
                    )
                } else {
                    format!("part {:?} changed", a.name)
                }
            }
            Change::MeasureAdded { after: m, .. } => format!("added bar {}", m.number),
            Change::MeasureRemoved { before: m, .. } => format!("removed bar {}", m.number),
            Change::MeasureChanged {
                before: b,
                after: a,
                ..
            } => format!("bar {}: {}", a.number, measure_changes(b, a).join(", ")),
            Change::TupletAdded {
                actual,
                normal,
                unit,
                ..
            } => format!(
                "added a {actual}:{normal} tuplet of {}",
                unit.describe_plural()
            ),
            Change::TupletRemoved {
                actual,
                normal,
                unit,
                ..
            } => format!(
                "removed a {actual}:{normal} tuplet of {}",
                unit.describe_plural()
            ),
            Change::EventAdded { after: e, .. } => {
                format!("{}: added {}", place(after, e), event(e))
            }
            Change::EventRemoved { before: e, .. } => {
                format!("{}: removed {}", place(before, e), event(e))
            }
            Change::EventChanged {
                before: b,
                after: a,
                ..
            } => {
                if a.moved_from(b) {
                    format!(
                        "{}: {} becomes {}: {}",
                        place(before, b),
                        event(b),
                        place(after, a),
                        event(a)
                    )
                } else {
                    format!("{}: {} becomes {}", place(after, a), event(b), event(a))
                }
            }
            Change::ClefAdded { at, clef: c } => {
                format!("{}: added {} clef", clef_place(after, at), clef(*c))
            }
            Change::ClefRemoved { at, clef: c } => {
                format!("{}: removed {} clef", clef_place(before, at), clef(*c))
            }
            Change::SlurAdded { after: info, .. } => {
                format!("{}: added slur", slur_place(after, info))
            }
            Change::SlurRemoved { before: info, .. } => {
                format!("{}: removed slur", slur_place(before, info))
            }
            Change::SlurChanged {
                before: b,
                after: a,
                ..
            } => format!(
                "slur {} becomes {}",
                slur_place(before, b),
                slur_place(after, a)
            ),
            Change::HarmonyAdded { after: h, .. } => format!(
                "{} to {}: added harmony {}",
                h.from,
                h.to,
                safe(&harmony(&h.harmony))
            ),
            Change::HarmonyRemoved { before: h, .. } => format!(
                "{} to {}: removed harmony {}",
                h.from,
                h.to,
                safe(&harmony(&h.harmony))
            ),
            Change::HarmonyChanged {
                before: b,
                after: a,
                ..
            } => {
                let (x, y) = (&b.harmony, &a.harmony);
                let others: Vec<&str> = [
                    ("function", x.function != y.function),
                    ("cadence", x.cadence != y.cadence),
                    ("confidence", x.confidence != y.confidence),
                    ("rationale", x.rationale != y.rationale),
                    ("notes", x.notes != y.notes),
                ]
                .into_iter()
                .filter_map(|(what, differs)| differs.then_some(what))
                .collect();
                let mut line = format!(
                    "harmony {} ({} to {}) becomes {} ({} to {})",
                    safe(&harmony(x)),
                    b.from,
                    b.to,
                    safe(&harmony(y)),
                    a.from,
                    a.to
                );
                if !others.is_empty() {
                    line += &format!("; {} changed", others.join(", "));
                }
                line
            }
            Change::ClefChanged {
                at,
                before: b,
                after: a,
            } => format!(
                "{}: {} clef becomes {} clef",
                clef_place(after, at),
                clef(*b),
                clef(*a)
            ),
        })
        .collect()
}

/// A diff for printing: the lines, or "no changes".
pub fn diff_text(before: &Score, after: &Score, d: &ScoreDiff) -> String {
    if d.is_empty() {
        return "no changes".into();
    }
    diff_lines(before, after, d).join("\n")
}

/// What an import could not keep, by kind, most frequent first. Without `all`, each
/// kind lists its first few places. Empty if nothing was lost.
pub fn losses(losses: &[playford_io::musicxml::Loss], all: bool) -> String {
    const PLACES: usize = 3;
    let groups = playford_io::musicxml::summarize(losses);
    if groups.is_empty() {
        return String::new();
    }
    let mut out = format!("not kept ({}):", losses.len());
    for g in groups {
        let mut line = format!("\n  {} {}", g.count, safe(&g.what));
        if !g.details.is_empty() {
            let shown: Vec<String> = g.details.iter().take(6).map(|d| safe(d)).collect();
            let more = if g.details.len() > 6 { ", ..." } else { "" };
            line += &format!(" ({}{more})", shown.join(", "));
        }
        let n = if all {
            g.places.len()
        } else {
            PLACES.min(g.places.len())
        };
        let places: Vec<String> = g.places.iter().take(n).map(|p| safe(p)).collect();
        if !places.is_empty() && !places.iter().all(String::is_empty) {
            line += &format!(": {}", places.join("; "));
            if g.places.len() > n {
                line += &format!("; and {} more", g.places.len() - n);
            }
        }
        out += &line;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_s_own_changes_are_said_as_added_removed_or_changed() {
        let k = |f, m| Some(KeySignature::new(f, Some(m)));
        let words = |k: &KeySignature| key(*k);
        use playford_core::Mode::{Major, Minor};
        assert_eq!(
            own_change("key", &None, &k(2, Major), words).as_deref(),
            Some("key change to D major")
        );
        assert_eq!(
            own_change("key", &k(-3, Minor), &None, words).as_deref(),
            Some("key change to C minor removed")
        );
        assert_eq!(
            own_change("key", &k(-1, Major), &k(2, Major), words).as_deref(),
            Some("key F major becomes D major")
        );
        assert_eq!(own_change("key", &k(0, Major), &k(0, Major), words), None);
    }
}
