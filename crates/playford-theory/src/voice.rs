//! The deterministic voicer (DESIGN §7.2): harmony spans realized as four voices in
//! chosen staves, as a piano accompaniment or as SATB parts.
//!
//! The pieces are separate so that other voicers (a model, say) can use the ones they
//! need:
//!
//! - [`candidates`] lists the voicings of one chord that fit the ranges;
//! - [`chord_cost`] and [`motion_cost`] score a voicing and a move between two, with
//!   [`Weights`] that follow the voice-leading [`Rules`];
//! - [`voice_chords`] picks the cheapest path through a progression;
//! - [`Texture`] says which voices go to which staves, and [`realize`] writes voicings
//!   into the score as `replace_bars` commands, one chord held for each span.
//!
//! [`voice`] does all of it for the harmony spans of some bars.

use std::ops::Range;

use playford_core::{
    BarItem, Command, EventSpec, Fraction, MeasureKind, MeasureRef, NoteSpec, NoteValue, PartId,
    Score, SpelledPitch, StaffId, StaffRef, TimeSignature, Transaction, filler_rests,
};
use serde::Serialize;

use crate::check::{Rule, Rules};
use crate::key::Key;
use crate::name::{Interval, PitchName};
use crate::slice::Bars;
use crate::symbol::ChordSymbol;

/// Voices, low to high: bass, tenor, alto, soprano.
pub const VOICES: usize = 4;

/// Four pitches, bass first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Voicing {
    pub pitches: [SpelledPitch; VOICES],
}

impl Voicing {
    fn midi(&self) -> [i32; VOICES] {
        self.pitches.map(|p| p.midi())
    }
}

/// A chord to voice: its symbol, and the key it is heard in (for the leading tone).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChordContext {
    pub symbol: ChordSymbol,
    pub key: Option<Key>,
}

impl ChordContext {
    fn bass(&self) -> PitchName {
        self.symbol.bass.unwrap_or(self.symbol.root)
    }

    /// The chord tone a name is, as letter steps above the root (0 root, 2 third,
    /// 4 fifth, 6 seventh, 1 ninth); `None` for a name outside the chord.
    fn role(&self, name: PitchName) -> Option<u8> {
        self.symbol
            .tones()
            .iter()
            .any(|(t, _)| *t == name)
            .then(|| Interval::between(self.symbol.root, name).steps)
    }

    fn leading_tone(&self) -> Option<PitchName> {
        self.key.map(|k| k.tonic.up(Interval::new(6, 11)))
    }

    /// A dominant-functioning chord in its key: built on the fifth degree with a major
    /// third.
    fn is_dominant(&self) -> bool {
        let Some(k) = self.key else { return false };
        let root = self.symbol.root;
        root == k.tonic.up(Interval::new(4, 7))
            && self
                .symbol
                .tones()
                .iter()
                .any(|(t, _)| *t == root.up(Interval::new(2, 4)))
    }
}

/// The lowest and highest MIDI key of each voice, bass first, and for a keyboard the
/// widest span of the right hand (tenor to soprano).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ranges {
    pub voices: [(i32, i32); VOICES],
    pub hand: Option<i32>,
}

impl Ranges {
    /// Choir ranges: bass E2–C4, tenor C3–G4, alto G3–D5, soprano C4–G5.
    pub const CHORALE: Ranges = Ranges {
        voices: [(40, 60), (48, 67), (55, 74), (60, 79)],
        hand: None,
    };
    /// A piano accompaniment: the bass C2–C4 in the left hand, three voices from E3
    /// to E5 in the right, within an octave.
    pub const KEYBOARD: Ranges = Ranges {
        voices: [(36, 60), (52, 72), (55, 74), (57, 76)],
        hand: Some(12),
    };
}

/// What the voicer avoids, and how much. Costs are added up; the cheapest voicing of
/// a progression wins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weights {
    /// Per semitone an upper voice moves.
    pub motion: f64,
    /// Per semitone the bass moves.
    pub bass_motion: f64,
    /// Per semitone of an upper voice's leap beyond a major third.
    pub leap: f64,
    pub parallel_fifths: f64,
    pub parallel_octaves: f64,
    /// The outer voices moving the same way into a fifth or octave, the soprano by leap.
    pub direct: f64,
    /// A voice moving past where the voice next to it just was.
    pub overlap: f64,
    /// A chord's seventh not falling by step when the root changes.
    pub seventh: f64,
    /// The leading tone of a dominant, in the soprano, not rising to the tonic.
    pub leading_tone: f64,
    /// Each essential chord tone left out.
    pub missing_required: f64,
    /// Each other chord tone left out.
    pub missing_optional: f64,
    pub doubled_third: f64,
    /// The leading tone or a seventh doubled.
    pub doubled_tendency: f64,
    /// Any tone in three voices.
    pub tripled: f64,
    /// Per semitone from the middle of a voice's range.
    pub center: f64,
    /// Per semitone the bass is from the middle of its range, on top of `center`.
    pub bass_center: f64,
    /// Two voices on the same pitch.
    pub unison: f64,
    /// Per semitone the tenor is more than a twelfth above the bass.
    pub wide_bass: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Weights {
            motion: 1.0,
            bass_motion: 0.3,
            leap: 1.0,
            parallel_fifths: 100.0,
            parallel_octaves: 100.0,
            direct: 20.0,
            overlap: 15.0,
            seventh: 30.0,
            leading_tone: 30.0,
            missing_required: 60.0,
            missing_optional: 4.0,
            doubled_third: 3.0,
            doubled_tendency: 40.0,
            tripled: 10.0,
            center: 0.1,
            bass_center: 0.4,
            unison: 2.0,
            wide_bass: 0.5,
        }
    }
}

impl Weights {
    /// The default weights, without those of rules turned off.
    pub fn following(rules: &Rules) -> Weights {
        let mut w = Weights::default();
        let off = |r: Rule| !rules.is_on(r);
        if off(Rule::ParallelFifths) {
            w.parallel_fifths = 0.0;
        }
        if off(Rule::ParallelOctaves) {
            w.parallel_octaves = 0.0;
        }
        if off(Rule::DirectFifthsOctaves) {
            w.direct = 0.0;
        }
        if off(Rule::VoiceCrossing) {
            w.overlap = 0.0;
        }
        if off(Rule::UnresolvedSeventh) {
            w.seventh = 0.0;
        }
        if off(Rule::UnresolvedLeadingTone) {
            w.leading_tone = 0.0;
        }
        w
    }
}

/// Where a name can sit in a range: each octave of it that fits.
fn placements(name: PitchName, (lo, hi): (i32, i32)) -> Vec<SpelledPitch> {
    (0..=9)
        .map(|o| SpelledPitch::new(name.step, name.alter, o))
        .filter(|p| (lo..=hi).contains(&p.midi()))
        .collect()
}

/// Every voicing of a chord that fits the ranges: the symbol's bass in the bass, chord
/// tones above it, no voice crossing, upper voices within an octave of each other, and
/// a keyboard's right hand within its span. Chord tones may be left out or doubled
/// ([`chord_cost`] says how much that costs).
pub fn candidates(chord: &ChordContext, ranges: &Ranges) -> Vec<Voicing> {
    let tones: Vec<PitchName> = chord.symbol.tones().iter().map(|(t, _)| *t).collect();
    let mut out = Vec::new();
    for bass in placements(chord.bass(), ranges.voices[0]) {
        let options: Vec<Vec<SpelledPitch>> = (1..VOICES)
            .map(|v| {
                tones
                    .iter()
                    .flat_map(|t| placements(*t, ranges.voices[v]))
                    .collect()
            })
            .collect();
        for &t in &options[0] {
            if t.midi() < bass.midi() {
                continue;
            }
            for &a in &options[1] {
                if a.midi() < t.midi() || a.midi() - t.midi() > 12 {
                    continue;
                }
                for &s in &options[2] {
                    if s.midi() < a.midi() || s.midi() - a.midi() > 12 {
                        continue;
                    }
                    if ranges.hand.is_some_and(|h| s.midi() - t.midi() > h) {
                        continue;
                    }
                    out.push(Voicing {
                        pitches: [bass, t, a, s],
                    });
                }
            }
        }
    }
    out
}

/// What a voicing costs on its own: tones left out, doublings, and distance from the
/// middle of the ranges, unisons, and a tenor far above the bass.
pub fn chord_cost(v: &Voicing, chord: &ChordContext, ranges: &Ranges, w: &Weights) -> f64 {
    let names = v.pitches.map(PitchName::of);
    let mut cost = 0.0;
    for (t, required) in chord.symbol.tones() {
        if !names.contains(&t) {
            cost += if required {
                w.missing_required
            } else {
                w.missing_optional
            };
        }
    }
    let leading = chord.leading_tone().filter(|_| chord.is_dominant());
    for (i, n) in names.iter().enumerate() {
        if names[..i].contains(n) {
            continue;
        }
        let count = names.iter().filter(|m| *m == n).count();
        if count >= 3 {
            cost += w.tripled;
        }
        if count >= 2 {
            match chord.role(*n) {
                Some(2) => cost += w.doubled_third,
                Some(6) => cost += w.doubled_tendency,
                _ => {}
            }
            if leading == Some(*n) {
                cost += w.doubled_tendency;
            }
        }
    }
    let midi = v.midi();
    for (i, m) in midi.iter().enumerate() {
        let (lo, hi) = ranges.voices[i];
        cost += w.center * (2 * m - lo - hi).abs() as f64 / 2.0;
    }
    let (lo, hi) = ranges.voices[0];
    cost += w.bass_center * (2 * midi[0] - lo - hi).abs() as f64 / 2.0;
    cost += w.unison * midi.windows(2).filter(|p| p[0] == p[1]).count() as f64;
    cost += w.wide_bass * (midi[1] - midi[0] - 19).max(0) as f64;
    cost
}

/// What moving from one voicing to the next costs: how far the voices move, parallel
/// and direct fifths and octaves, overlapping voices, and tendency tones that do not
/// resolve.
pub fn motion_cost(
    a: &Voicing,
    from: &ChordContext,
    b: &Voicing,
    to: &ChordContext,
    w: &Weights,
) -> f64 {
    let (x, y) = (a.midi(), b.midi());
    let mut cost = w.bass_motion * (y[0] - x[0]).abs() as f64;
    for v in 1..VOICES {
        let d = (y[v] - x[v]).abs();
        cost += w.motion * d as f64 + w.leap * (d - 4).max(0) as f64;
    }
    for lo in 0..VOICES {
        for hi in lo + 1..VOICES {
            if x[lo] == y[lo] || x[hi] == y[hi] {
                continue;
            }
            let (before, after) = (
                (x[hi] - x[lo]).rem_euclid(12),
                (y[hi] - y[lo]).rem_euclid(12),
            );
            if before == after && before == 7 {
                cost += w.parallel_fifths;
            }
            if before == after && before == 0 {
                cost += w.parallel_octaves;
            }
        }
    }
    let (bass, sop) = (y[0] - x[0], y[3] - x[3]);
    let outer = (y[3] - y[0]).rem_euclid(12);
    if bass.signum() == sop.signum() && bass != 0 && sop.abs() > 2 && (outer == 0 || outer == 7) {
        cost += w.direct;
    }
    for v in 0..VOICES - 1 {
        if y[v] > x[v + 1] || y[v + 1] < x[v] {
            cost += w.overlap;
        }
    }
    let root_moves = from.symbol.root != to.symbol.root;
    for v in 0..VOICES {
        let name = PitchName::of(a.pitches[v]);
        if root_moves && from.role(name) == Some(6) && !matches!(x[v] - y[v], 1 | 2) {
            cost += w.seventh;
        }
    }
    if from.is_dominant()
        && root_moves
        && from.leading_tone() == Some(PitchName::of(a.pitches[3]))
        && y[3] - x[3] != 1
    {
        cost += w.leading_tone;
    }
    cost
}

/// Most voicings of each chord the search keeps, the cheapest on their own.
const KEEP: usize = 120;

/// The cheapest voicing of each chord of a progression, taken as a whole. `None` for
/// a chord with no voicing in the ranges.
pub fn voice_chords(chords: &[ChordContext], ranges: &Ranges, w: &Weights) -> Vec<Option<Voicing>> {
    let lists: Vec<Vec<(Voicing, f64)>> = chords
        .iter()
        .map(|c| {
            let mut l: Vec<(Voicing, f64)> = candidates(c, ranges)
                .into_iter()
                .map(|v| {
                    let cost = chord_cost(&v, c, ranges, w);
                    (v, cost)
                })
                .collect();
            l.sort_by(|a, b| a.1.total_cmp(&b.1));
            l.truncate(KEEP);
            l
        })
        .collect();
    // Viterbi over the chords that have voicings; one with none breaks the chain.
    let mut out = vec![None; chords.len()];
    let mut i = 0;
    while i < chords.len() {
        if lists[i].is_empty() {
            i += 1;
            continue;
        }
        let start = i;
        let mut best: Vec<f64> = lists[i].iter().map(|(_, c)| *c).collect();
        let mut back: Vec<Vec<usize>> = vec![vec![0; best.len()]];
        i += 1;
        while i < chords.len() && !lists[i].is_empty() {
            let (prev, cur) = (&lists[i - 1], &lists[i]);
            let mut next = Vec::with_capacity(cur.len());
            let mut ptr = Vec::with_capacity(cur.len());
            for (b, cb) in cur {
                let (j, cost) = prev
                    .iter()
                    .enumerate()
                    .map(|(j, (a, _))| {
                        (
                            j,
                            best[j] + motion_cost(a, &chords[i - 1], b, &chords[i], w),
                        )
                    })
                    .min_by(|p, q| p.1.total_cmp(&q.1))
                    .expect("never empty");
                next.push(cost + cb);
                ptr.push(j);
            }
            best = next;
            back.push(ptr);
            i += 1;
        }
        let mut k = (0..best.len())
            .min_by(|p, q| best[*p].total_cmp(&best[*q]))
            .expect("never empty");
        for step in (0..back.len()).rev() {
            out[start + step] = Some(lists[start + step][k].0);
            k = back[step][k];
        }
    }
    out
}

/// Which voices go to which staves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Texture {
    /// A piano: tenor, alto and soprano as chords in the upper staff, the bass in the
    /// lower.
    Keyboard { upper: StaffId, lower: StaffId },
    /// Two staves of two voices: soprano and alto above, tenor and bass below.
    Chorale { upper: StaffId, lower: StaffId },
    /// One staff for each voice, soprano first.
    Parts([StaffId; VOICES]),
}

/// One voice of one staff, and the voices (bass 0 to soprano 3) it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub staff: StaffId,
    pub voice: u8,
    pub voices: Vec<usize>,
}

impl Texture {
    pub fn lines(&self) -> Vec<Line> {
        let line = |staff, voice, voices: &[usize]| Line {
            staff,
            voice,
            voices: voices.to_vec(),
        };
        match *self {
            Texture::Keyboard { upper, lower } => {
                vec![line(upper, 1, &[1, 2, 3]), line(lower, 1, &[0])]
            }
            Texture::Chorale { upper, lower } => vec![
                line(upper, 1, &[3]),
                line(upper, 2, &[2]),
                line(lower, 1, &[1]),
                line(lower, 2, &[0]),
            ],
            Texture::Parts(s) => (0..VOICES).map(|i| line(s[i], 1, &[3 - i])).collect(),
        }
    }

    /// The texture for some parts: one part with two staves (two voices a staff when
    /// `chorale`, else a keyboard), or four one-staff parts, soprano first.
    pub fn for_parts(score: &Score, parts: &[PartId], chorale: bool) -> Result<Texture, String> {
        let staves: Vec<Vec<StaffId>> = parts
            .iter()
            .map(|p| {
                score
                    .part(*p)
                    .map(|p| p.staves.iter().copied().collect())
                    .unwrap_or_default()
            })
            .collect();
        match staves.as_slice() {
            [s] if s.len() == 2 => {
                let (upper, lower) = (s[0], s[1]);
                Ok(if chorale {
                    Texture::Chorale { upper, lower }
                } else {
                    Texture::Keyboard { upper, lower }
                })
            }
            [a, b, c, d] if [a, b, c, d].iter().all(|s| s.len() == 1) => {
                Ok(Texture::Parts([a[0], b[0], c[0], d[0]]))
            }
            _ => {
                Err("name one part with two staves, or four one-staff parts (soprano first)".into())
            }
        }
    }

    /// The staves it writes, each once.
    pub fn staves(&self) -> Vec<StaffId> {
        let mut out: Vec<StaffId> = Vec::new();
        for l in self.lines() {
            if !out.contains(&l.staff) {
                out.push(l.staff);
            }
        }
        out
    }

    pub fn ranges(&self) -> Ranges {
        match self {
            Texture::Keyboard { .. } => Ranges::KEYBOARD,
            _ => Ranges::CHORALE,
        }
    }
}

/// A voicing held from `start` to `end`, in whole notes from the start of the score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub start: Fraction,
    pub end: Fraction,
    pub voicing: Voicing,
}

/// Where a chord can change: on sixteenths from the bar line.
const STEP: i64 = 16;

/// The `replace_bars` commands that write the held voicings into the bars of `range`,
/// with rests where nothing is held. Notes that cross a bar line, or a beat a note
/// value cannot, are tied. Each held chord must start and end on a sixteenth from
/// its bar line (or at the bar line).
pub fn realize(
    score: &Score,
    texture: &Texture,
    range: Range<usize>,
    held: &[Held],
) -> Result<Vec<Command>, String> {
    let bars = Bars::of(score);
    let mut commands = Vec::new();
    for line in texture.lines() {
        let mut out: Vec<Option<Vec<BarItem>>> = Vec::new();
        for i in range.clone() {
            let (b0, b1) = (bars.starts[i], bars.starts[i + 1]);
            let len = b1 - b0;
            let time = bars.times[i];
            let phase = phase(score, i, time, len);
            let mut items = Vec::new();
            let mut at = b0;
            let mut put = |from: Fraction, to: Fraction, chord: Option<(&Held, bool)>| {
                let (f, t) = (from - b0, to - b0);
                let values = match NoteValue::from_length(t - f) {
                    Some(v) => vec![v],
                    None => filler_rests(time, len, phase, f, t).ok_or_else(|| {
                        format!(
                            "bar {}: cannot write a note from {} to {} of the bar",
                            score.measure_number(i),
                            f,
                            t
                        )
                    })?,
                };
                let last = values.len() - 1;
                for (k, value) in values.into_iter().enumerate() {
                    let notes = chord.map_or(Vec::new(), |(h, tie_on)| {
                        line.voices
                            .iter()
                            .map(|&v| NoteSpec {
                                pitch: h.voicing.pitches[v],
                                id: None,
                                tie: k < last || tie_on,
                                tie_to: None,
                            })
                            .collect()
                    });
                    items.push(BarItem::Event(EventSpec {
                        id: None,
                        value,
                        notes,
                        explicit: false,
                    }));
                }
                Ok::<(), String>(())
            };
            for h in held.iter().filter(|h| h.end > b0 && h.start < b1) {
                let (s, e) = (h.start.max(b0), h.end.min(b1));
                if s > at {
                    put(at, s, None)?;
                }
                put(s, e, Some((h, h.end > b1)))?;
                at = e;
            }
            if at < b1 {
                put(at, b1, None)?;
            }
            out.push(Some(items));
        }
        commands.push(Command::ReplaceBars {
            staff: StaffRef::Id { id: line.staff },
            voice: Some(line.voice),
            from: MeasureRef::Id {
                id: score.measure_id_at(range.start).ok_or("no bars to voice")?,
            },
            bars: out,
        });
    }
    Ok(commands)
}

/// Where a bar's beats fall: a pickup is counted from the end of a full bar.
fn phase(score: &Score, index: usize, time: TimeSignature, len: Fraction) -> Fraction {
    match score.measures().nth(index).map(|m| m.kind) {
        Some(MeasureKind::Pickup { .. }) => time.bar_length() - len,
        _ => Fraction::ZERO,
    }
}

/// What to voice, and how.
#[derive(Clone, Debug)]
pub struct VoiceOptions {
    /// Bar indices; all bars when absent.
    pub bars: Option<Range<usize>>,
    pub texture: Texture,
    pub weights: Weights,
}

/// A span the voicer left as rests, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Skipped {
    pub bar: i64,
    pub symbol: String,
    pub reason: String,
}

/// The voicer's result: a transaction to apply, and what it could not do.
#[derive(Clone, Debug)]
pub struct Voiced {
    pub transaction: Transaction,
    pub voicings: Vec<Voicing>,
    pub skipped: Vec<Skipped>,
    /// Spans whose start or end moved to the nearest sixteenth.
    pub moved: usize,
}

/// Voices the harmony spans of some bars into the texture's staves, replacing what
/// those staves' voices held there. Fails when a staff has music in a voice the
/// texture does not write, or a bar cannot be written in note values.
pub fn voice(score: &Score, opts: &VoiceOptions) -> Result<Voiced, String> {
    let count = score.measure_count();
    let range = opts.bars.clone().unwrap_or(0..count);
    let range = range.start.min(count)..range.end.min(count);
    if range.is_empty() {
        return Err("the score has no bars to voice".into());
    }
    let lines = opts.texture.lines();
    for staff in lines.iter().map(|l| l.staff) {
        for i in range.clone() {
            let m = score.measure_id_at(i).expect("in range");
            for v in 1..=4u8 {
                if lines.iter().any(|l| l.staff == staff && l.voice == v) {
                    continue;
                }
                let busy = score.voice(staff, m, v).is_some_and(|evs| {
                    evs.iter()
                        .any(|e| score.event(*e).is_some_and(|e| !e.is_rest()))
                });
                if busy {
                    let part = score.staff(staff).and_then(|st| score.part(st.part));
                    let name = part.map_or_else(String::new, |p| {
                        let n = p.staves.iter().position(|s| *s == staff).unwrap_or(0) + 1;
                        if p.staves.len() > 1 {
                            format!("{} staff {n}", p.name)
                        } else {
                            p.name.clone()
                        }
                    });
                    return Err(format!(
                        "bar {} has music in voice {v} of {name}, which voicing does not write; remove it first",
                        score.measure_number(i)
                    ));
                }
            }
        }
    }

    let bars = Bars::of(score);
    let (r0, r1) = (bars.starts[range.start], bars.starts[range.end]);
    // A point on the sixteenth grid of its bar, in whole notes from the start.
    let snap = |i: usize, offset: Fraction| {
        let ticks = (offset * Fraction::from_int(STEP) + Fraction::new(1, 2)).floor();
        let snapped = Fraction::new(ticks, STEP).min(score.measure_length(i));
        (bars.starts[i] + snapped, snapped != offset)
    };
    let mut skipped = Vec::new();
    let mut moved = 0;
    let mut spans: Vec<(Fraction, Fraction, ChordContext)> = Vec::new();
    for (_, h) in score.harmony_spans() {
        let (Some(si), Some(ei)) = (
            score.measure_index(h.start.measure),
            score.measure_index(h.end.measure),
        ) else {
            continue;
        };
        let ((start, m0), (end, m1)) = (snap(si, h.start.offset), snap(ei, h.end.offset));
        let (start, end) = (start.max(r0), end.min(r1));
        if start >= end {
            if bars.starts[si] + h.start.offset < r1 && bars.starts[ei] + h.end.offset > r0 {
                skipped.push(Skipped {
                    bar: score.measure_number(si),
                    symbol: h.harmony.symbol.clone(),
                    reason: "too short to voice in sixteenths".into(),
                });
            }
            continue;
        }
        let Some(symbol) = ChordSymbol::parse(&h.harmony.symbol) else {
            skipped.push(Skipped {
                bar: score.measure_number(si),
                symbol: h.harmony.symbol.clone(),
                reason: "not a chord symbol the voicer reads".into(),
            });
            continue;
        };
        if m0 || m1 {
            moved += 1;
        }
        let key = h
            .harmony
            .key
            .map(|k| Key {
                tonic: PitchName::new(k.step, k.alter),
                mode: k.mode,
            })
            .unwrap_or_else(|| Key::of_signature(score.key_signature_at(si)));
        spans.push((
            start,
            end,
            ChordContext {
                symbol,
                key: Some(key),
            },
        ));
    }

    let ranges = opts.texture.ranges();
    let chords: Vec<ChordContext> = spans.iter().map(|(_, _, c)| *c).collect();
    let voiced = voice_chords(&chords, &ranges, &opts.weights);
    let mut held = Vec::new();
    for ((start, end, chord), v) in spans.iter().zip(&voiced) {
        match v {
            Some(voicing) => held.push(Held {
                start: *start,
                end: *end,
                voicing: *voicing,
            }),
            None => skipped.push(Skipped {
                bar: score.measure_number(bars.starts.partition_point(|s| s <= start) - 1),
                symbol: chord.symbol.to_string(),
                reason: "no voicing fits the ranges".into(),
            }),
        }
    }
    let commands = realize(score, &opts.texture, range, &held)?;
    Ok(Voiced {
        transaction: Transaction {
            label: "Voice the harmony".into(),
            commands,
        },
        voicings: held.iter().map(|h| h.voicing).collect(),
        skipped,
        moved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(s: &str, key: &str) -> ChordContext {
        let tonic = ChordSymbol::parse(key).unwrap().root;
        ChordContext {
            symbol: ChordSymbol::parse(s).unwrap(),
            key: Some(Key {
                tonic,
                mode: playford_core::Mode::Major,
            }),
        }
    }

    fn names(v: &Voicing) -> String {
        v.pitches
            .iter()
            .map(|p| p.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn candidates_keep_the_bass_and_the_ranges() {
        let c = chord("G7/B", "C");
        let all = candidates(&c, &Ranges::CHORALE);
        assert!(!all.is_empty());
        for v in &all {
            assert_eq!(PitchName::of(v.pitches[0]).to_string(), "B");
            let m = v.midi();
            assert!(m.windows(2).all(|w| w[0] <= w[1]));
            assert!(m[3] - m[2] <= 12 && m[2] - m[1] <= 12);
        }
    }

    #[test]
    fn a_cadence_is_voiced_by_the_book() {
        let chords: Vec<ChordContext> = ["C", "F", "G7", "C"]
            .iter()
            .map(|s| chord(s, "C"))
            .collect();
        let w = Weights::default();
        let v: Vec<Voicing> = voice_chords(&chords, &Ranges::CHORALE, &w)
            .into_iter()
            .map(Option::unwrap)
            .collect();
        // No parallels, every chord complete but for a fifth, the seventh falls and
        // the leading tone in the soprano rises.
        for (i, pair) in v.windows(2).enumerate() {
            let cost = motion_cost(&pair[0], &chords[i], &pair[1], &chords[i + 1], &w);
            assert!(
                cost < w.direct,
                "{} → {}: {cost}",
                names(&pair[0]),
                names(&pair[1])
            );
        }
        for (v, c) in v.iter().zip(&chords) {
            let have = v.pitches.map(PitchName::of);
            for (t, required) in c.symbol.tones() {
                assert!(!required || have.contains(&t), "{} lacks {t}", names(v));
            }
        }
    }

    #[test]
    fn rules_turned_off_cost_nothing() {
        let mut rules = Rules::all();
        rules.turn_off(Rule::ParallelFifths);
        let w = Weights::following(&rules);
        assert_eq!(w.parallel_fifths, 0.0);
        assert_eq!(w.parallel_octaves, Weights::default().parallel_octaves);
    }
}
