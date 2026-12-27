//! The deterministic voicer (DESIGN §7.2): harmony spans realized as voices in
//! chosen staves: a piano accompaniment, SATB parts, or any ensemble of up to
//! [`MAX_VOICES`] voices, working around music already there (a melody).
//!
//! The pieces are separate so that other voicers (a model, say) can use the ones they
//! need:
//!
//! - [`candidates`] lists the voicings of one chord that fit the ranges;
//! - [`chord_cost`] and [`motion_cost`] score a voicing and a move between two, with
//!   [`Weights`] that follow the voice-leading [`Rules`], counting the fixed notes
//!   (the melody) each chord sounds against;
//! - [`voice_chords`] picks the cheapest path through a progression;
//! - [`Texture`] says which voices go to which staves, with their ranges, and
//!   [`realize`] writes voicings into the score as `replace_bars` commands, one chord
//!   held for each span.
//!
//! A voice can rest for some chords (a part that is tacet): the chord says which
//! voices rest, its voicings have pitches for the others only, and the lowest voice
//! sounding takes the bass.
//!
//! [`voice`] does all of it for the harmony spans of some bars, with the parts that
//! rest for some of them.

use std::ops::Range;

use playford_core::{
    BarItem, Clef, Command, EventSpec, Fraction, MeasureKind, MeasureRef, NoteSpec, NoteValue,
    PartId, Score, SpelledPitch, StaffId, StaffRef, TimeSignature, Transaction, filler_rests,
};
use serde::Serialize;

use crate::check::{Rule, Rules};
use crate::key::Key;
use crate::name::{Interval, PitchName};
use crate::slice::Bars;
use crate::symbol::ChordSymbol;

/// The classic texture's voices: bass, tenor, alto, soprano.
pub const VOICES: usize = 4;

/// Most voices the voicer writes at once.
pub const MAX_VOICES: usize = 8;

/// Pitches, bass first, one for each voice that sounds: every voice of the texture
/// but those `resting`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Voicing {
    pub pitches: Vec<SpelledPitch>,
    /// The texture's voices (bass 0 upward) that rest, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resting: Vec<usize>,
}

impl Voicing {
    fn midi(&self) -> Vec<i32> {
        self.pitches.iter().map(|p| p.midi()).collect()
    }

    /// The pitch of one of the texture's voices; `None` while it rests.
    pub fn pitch(&self, voice: usize) -> Option<SpelledPitch> {
        if self.resting.contains(&voice) {
            return None;
        }
        let before = self.resting.iter().filter(|r| **r < voice).count();
        self.pitches.get(voice - before).copied()
    }
}

/// The texture's voices that sound when `resting` rest, of `total`.
fn sounding(total: usize, resting: &[usize]) -> Vec<usize> {
    (0..total).filter(|v| !resting.contains(v)).collect()
}

/// A note already in the music that a chord sounds against: the top note of a fixed
/// line (a melody, say) at the chord's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FixedNote {
    /// Which fixed line, so motion can be followed from chord to chord.
    pub line: usize,
    pub pitch: SpelledPitch,
    /// The line is above the voices written (a melody), so they should stay under it.
    pub above: bool,
    /// What the line played just before the chord began, when it moved since the
    /// chord before (a melody's notes between chord changes): motion into the chord
    /// is from there.
    pub before: Option<SpelledPitch>,
}

/// A chord to voice: its symbol, the key it is heard in (for the leading tone), the
/// fixed notes it sounds against, and the voices that rest for it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChordContext {
    pub symbol: ChordSymbol,
    pub key: Option<Key>,
    pub fixed: Vec<FixedNote>,
    /// The texture's voices (bass 0 upward) that rest for this chord, in order.
    pub resting: Vec<usize>,
    /// Notes the fixed lines reach later in the chord, other than what they start
    /// it on (a melody's seventh on the last beat): they count as the chord's tones,
    /// a voice holding one of them that is a seventh or leading tone doubles it, and
    /// a melody climbing more than an octave above the voices spaces them too widely.
    pub heard: Vec<FixedNote>,
}

impl ChordContext {
    pub fn new(symbol: ChordSymbol, key: Option<Key>) -> Self {
        ChordContext {
            symbol,
            key,
            fixed: Vec::new(),
            resting: Vec::new(),
            heard: Vec::new(),
        }
    }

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

    /// The highest fixed note above the voices, if any.
    fn melody(&self) -> Option<FixedNote> {
        self.fixed
            .iter()
            .filter(|f| f.above)
            .max_by_key(|f| f.pitch.midi())
            .copied()
    }
}

/// The lowest and highest MIDI key of each voice, bass first, and the voices played
/// by one hand of a keyboard with the widest span that hand reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ranges {
    pub voices: Vec<(i32, i32)>,
    pub hands: Vec<(Vec<usize>, i32)>,
}

impl Ranges {
    /// Choir ranges: bass E2–C4, tenor C3–G4, alto G3–D5, soprano C4–G5.
    pub fn chorale() -> Ranges {
        Ranges {
            voices: vec![(40, 60), (48, 67), (55, 74), (60, 79)],
            hands: Vec::new(),
        }
    }

    /// A piano accompaniment: the bass C2–C4 in the left hand, three voices from E3
    /// to E5 in the right, within an octave.
    pub fn keyboard() -> Ranges {
        Ranges {
            voices: vec![(36, 60), (52, 72), (55, 74), (57, 76)],
            hands: vec![(vec![1, 2, 3], 12)],
        }
    }

    /// The ranges of the voices that sound when `resting` rest, numbered afresh.
    pub fn without(&self, resting: &[usize]) -> Ranges {
        let keep = sounding(self.voices.len(), resting);
        Ranges {
            voices: keep.iter().map(|v| self.voices[*v]).collect(),
            hands: self
                .hands
                .iter()
                .filter_map(|(vs, span)| {
                    let vs: Vec<usize> = vs
                        .iter()
                        .filter_map(|v| keep.iter().position(|k| k == v))
                        .collect();
                    (!vs.is_empty()).then_some((vs, *span))
                })
                .collect(),
        }
    }
}

/// What the voicer avoids, and how much. Costs are added up; the cheapest voicing of
/// a progression wins.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Weights {
    /// Per semitone an upper voice moves.
    pub motion: f64,
    /// Per semitone the bass moves.
    pub bass_motion: f64,
    /// The bass leaping by a seventh (or a diminished octave), a tritone, or more
    /// than an octave: fourths, fifths and octaves are the bass's leaps.
    pub bass_leap: f64,
    /// Per semitone of an upper voice's leap beyond a major third.
    pub leap: f64,
    pub parallel_fifths: f64,
    pub parallel_octaves: f64,
    /// The outer voices moving the same way into a fifth or octave, the top by leap.
    pub direct: f64,
    /// A voice moving past where the voice next to it just was.
    pub overlap: f64,
    /// A chord's seventh not falling by step when the root changes.
    pub seventh: f64,
    /// The leading tone of a dominant, in the top voice, not rising to the tonic.
    pub leading_tone: f64,
    /// Each essential chord tone left out (by the voices and the fixed notes).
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
    /// Per semitone the voice above the bass is more than a twelfth above it.
    pub wide_bass: f64,
    /// Each voice above the melody it accompanies.
    pub above_melody: f64,
    /// The melody more than an octave above the top voice.
    pub spacing: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Weights {
            motion: 1.0,
            bass_motion: 0.3,
            bass_leap: 10.0,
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
            above_melody: 25.0,
            spacing: 10.0,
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
            w.above_melody = 0.0;
        }
        if off(Rule::Spacing) {
            w.spacing = 0.0;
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

/// Most candidates listed for one chord.
const MAX_CANDIDATES: usize = 60_000;

/// Every voicing of a chord that fits the ranges: the symbol's bass in the lowest
/// voice sounding, chord tones above it, no voice crossing, upper voices within an
/// octave of each other, and a keyboard hand within its span. Chord tones may be left
/// out or doubled ([`chord_cost`] says how much that costs). With every voice
/// resting, the one voicing is silence.
pub fn candidates(chord: &ChordContext, ranges: &Ranges) -> Vec<Voicing> {
    if ranges.voices.is_empty() {
        return Vec::new();
    }
    let ranges = &ranges.without(&chord.resting);
    let n = ranges.voices.len();
    if n == 0 {
        return vec![Voicing {
            pitches: Vec::new(),
            resting: chord.resting.clone(),
        }];
    }
    let tones: Vec<PitchName> = chord.symbol.tones().iter().map(|(t, _)| *t).collect();
    let options: Vec<Vec<SpelledPitch>> = (0..n)
        .map(|v| {
            let mut o: Vec<SpelledPitch> = tones
                .iter()
                .flat_map(|t| placements(*t, ranges.voices[v]))
                .collect();
            o.sort_by_key(|p| p.midi());
            o
        })
        .collect();
    let hands_ok = |cur: &[SpelledPitch]| {
        ranges.hands.iter().all(|(vs, span)| {
            let placed: Vec<i32> = vs
                .iter()
                .filter(|v| **v < cur.len())
                .map(|v| cur[*v].midi())
                .collect();
            match (placed.iter().min(), placed.iter().max()) {
                (Some(lo), Some(hi)) => hi - lo <= *span,
                _ => true,
            }
        })
    };
    // Voices in one hand are written as one chord, so they may not share a pitch.
    let shared: Vec<bool> = (0..n)
        .map(|v| {
            v > 0
                && ranges
                    .hands
                    .iter()
                    .any(|(vs, _)| vs.contains(&v) && vs.contains(&(v - 1)))
        })
        .collect();
    fn walk(
        v: usize,
        cur: &mut Vec<SpelledPitch>,
        options: &[Vec<SpelledPitch>],
        shared: &[bool],
        hands_ok: &dyn Fn(&[SpelledPitch]) -> bool,
        out: &mut Vec<Voicing>,
    ) {
        if out.len() >= MAX_CANDIDATES {
            return;
        }
        if v == options.len() {
            out.push(Voicing {
                pitches: cur.clone(),
                resting: Vec::new(),
            });
            return;
        }
        let prev = cur[v - 1].midi();
        for &p in &options[v] {
            let m = p.midi();
            if m < prev || (shared[v] && m == prev) {
                continue;
            }
            if v >= 2 && m - prev > 12 {
                break;
            }
            cur.push(p);
            if hands_ok(cur) {
                walk(v + 1, cur, options, shared, hands_ok, out);
            }
            cur.pop();
        }
    }
    let mut out = Vec::new();
    for bass in placements(chord.bass(), ranges.voices[0]) {
        let mut cur = vec![bass];
        walk(1, &mut cur, &options, &shared, &hands_ok, &mut out);
    }
    if !chord.resting.is_empty() {
        for v in &mut out {
            v.resting.clone_from(&chord.resting);
        }
    }
    out
}

/// What a voicing costs on its own: tones left out (counting the fixed notes),
/// doublings, distance from the middle of the ranges, unisons, a wide gap above the
/// bass, and voices above the melody.
pub fn chord_cost(v: &Voicing, chord: &ChordContext, ranges: &Ranges, w: &Weights) -> f64 {
    let fewer;
    let ranges = if chord.resting.is_empty() {
        ranges
    } else {
        fewer = ranges.without(&chord.resting);
        &fewer
    };
    let mut names: Vec<PitchName> = v.pitches.iter().map(|p| PitchName::of(*p)).collect();
    names.extend(chord.fixed.iter().map(|f| PitchName::of(f.pitch)));
    let mut cost = 0.0;
    let heard: Vec<PitchName> = chord.heard.iter().map(|f| PitchName::of(f.pitch)).collect();
    for (t, required) in chord.symbol.tones() {
        if !names.contains(&t) && !heard.contains(&t) {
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
    // A seventh or leading tone the melody reaches later, held by a voice already.
    for h in &heard {
        let tendency = chord.role(*h) == Some(6) || leading == Some(*h);
        let count = names.iter().filter(|n| *n == h).count();
        if tendency && count == 1 && v.pitches.iter().any(|p| PitchName::of(*p) == *h) {
            cost += w.doubled_tendency;
        }
    }
    let midi = v.midi();
    if midi.is_empty() {
        return cost;
    }
    for (i, m) in midi.iter().enumerate() {
        let (lo, hi) = ranges.voices[i];
        cost += w.center * (2 * m - lo - hi).abs() as f64 / 2.0;
    }
    let (lo, hi) = ranges.voices[0];
    cost += w.bass_center * (2 * midi[0] - lo - hi).abs() as f64 / 2.0;
    cost += w.unison * midi.windows(2).filter(|p| p[0] == p[1]).count() as f64;
    if midi.len() >= 2 {
        cost += w.wide_bass * (midi[1] - midi[0] - 19).max(0) as f64;
    }
    if let Some(m) = chord.melody() {
        let top = m.pitch.midi();
        cost += w.above_melody * midi.iter().filter(|p| **p > top).count() as f64;
        cost += w.unison * midi.iter().filter(|p| **p == top).count() as f64;
    }
    // The melody more than an octave above the top voice, at the start or later.
    if midi.len() >= 2 {
        let high = midi[midi.len() - 1];
        let wide = chord
            .fixed
            .iter()
            .chain(&chord.heard)
            .filter(|f| f.above)
            .any(|f| f.pitch.midi() - high > 12);
        if wide {
            cost += w.spacing;
        }
    }
    cost
}

/// Parallel fifths and octaves between two lines moving from (a, b) to (c, d).
fn parallels(a: i32, b: i32, c: i32, d: i32, w: &Weights) -> f64 {
    if a == c || b == d {
        return 0.0;
    }
    let (before, after) = ((b - a).rem_euclid(12), (d - c).rem_euclid(12));
    match (before, after) {
        (7, 7) => w.parallel_fifths,
        (0, 0) => w.parallel_octaves,
        _ => 0.0,
    }
}

/// What moving from one voicing to the next costs: how far the voices move, parallel
/// and direct fifths and octaves (with the melody too), overlapping voices, and
/// tendency tones that do not resolve. Each voice is followed to itself: the lowest
/// voices sounding are the bass even when they are different voices, and a voice that
/// stops on a seventh (or on the leading tone, at the top) leaves it unresolved.
pub fn motion_cost(
    a: &Voicing,
    from: &ChordContext,
    b: &Voicing,
    to: &ChordContext,
    w: &Weights,
) -> f64 {
    let total = a.pitches.len() + a.resting.len();
    let doubles = doubles_leading_tone(b, to);
    step_cost(
        a,
        &a.midi(),
        &b.midi(),
        doubles,
        &Step::between(from, to, total),
        w,
    )
}

/// What [`motion_cost`] needs to know about a pair of chords, apart from their
/// voicings: worked out once for a pair, not once for every pair of voicings.
struct Step {
    /// The voices sounding at both chords, low to high: where each is among the
    /// first chord's pitches and among the second's.
    pairs: Vec<(usize, usize)>,
    /// Where the voices that stop are among the first chord's pitches.
    exits: Vec<usize>,
    /// The fixed lines sounding at both chords: their MIDI keys at each.
    fixed: Vec<(i32, i32)>,
    /// The melody's MIDI keys at each chord, when one line is the melody at both.
    melody: Option<(i32, i32)>,
    root_moves: bool,
    /// Notes that are the first chord's seventh.
    sevenths: Vec<PitchName>,
    /// The leading tone, when the first chord is a dominant whose root moves.
    leading_tone: Option<PitchName>,
    /// The second chord's leading tone as a pitch class, when it is a dominant.
    arrival_leading_tone: Option<i32>,
}

/// Whether a voicing, with the fixed notes, doubles its chord's leading tone, which
/// [`chord_cost`] charges for.
fn doubles_leading_tone(v: &Voicing, chord: &ChordContext) -> bool {
    let Some(lt) = chord.leading_tone().filter(|_| chord.is_dominant()) else {
        return false;
    };
    let count = v
        .pitches
        .iter()
        .map(|p| PitchName::of(*p))
        .chain(chord.fixed.iter().map(|f| PitchName::of(f.pitch)))
        .filter(|n| *n == lt)
        .count();
    count >= 2
}

impl Step {
    /// Between two chords of a texture of `total` voices.
    fn between(from: &ChordContext, to: &ChordContext, total: usize) -> Step {
        let (was, now) = (sounding(total, &from.resting), sounding(total, &to.resting));
        let mut pairs = Vec::new();
        let mut exits = Vec::new();
        for (i, v) in was.iter().enumerate() {
            match now.iter().position(|u| u == v) {
                Some(j) => pairs.push((i, j)),
                None => exits.push(i),
            }
        }
        // A fixed line moves into the second chord from what it played last.
        let into =
            |f: &FixedNote, g: &FixedNote| (g.before.unwrap_or(f.pitch).midi(), g.pitch.midi());
        let fixed = from
            .fixed
            .iter()
            .filter_map(|f| {
                let g = to.fixed.iter().find(|g| g.line == f.line)?;
                Some(into(f, g))
            })
            .collect();
        let melody = match (from.melody(), to.melody()) {
            (Some(f), Some(g)) if f.line == g.line => Some(into(&f, &g)),
            _ => None,
        };
        let root_moves = from.symbol.root != to.symbol.root;
        let sevenths = from
            .symbol
            .tones()
            .iter()
            .map(|(t, _)| *t)
            .filter(|t| from.role(*t) == Some(6))
            .collect();
        let leading_tone = (root_moves && from.is_dominant())
            .then(|| from.leading_tone())
            .flatten();
        let arrival_leading_tone = to
            .leading_tone()
            .filter(|_| to.is_dominant())
            .map(|t| i32::from(t.pitch_class()));
        Step {
            arrival_leading_tone,
            pairs,
            exits,
            fixed,
            melody,
            root_moves,
            sevenths,
            leading_tone,
        }
    }
}

/// [`motion_cost`], from `a` (with MIDI keys `x`) to a voicing with MIDI keys `y`,
/// which doubles its leading tone or not (`doubles`).
fn step_cost(a: &Voicing, x: &[i32], y: &[i32], doubles: bool, s: &Step, w: &Weights) -> f64 {
    let mut cost = 0.0;
    let both = !x.is_empty() && !y.is_empty();
    // The bass is whatever sounds lowest.
    if both {
        let d = (y[0] - x[0]).abs();
        cost += w.bass_motion * d as f64;
        if matches!(d, 6 | 10 | 11) || d > 12 {
            cost += w.bass_leap;
        }
    }
    for &(i, j) in &s.pairs {
        if i == 0 && j == 0 {
            continue;
        }
        let d = (y[j] - x[i]).abs();
        cost += w.motion * d as f64 + w.leap * (d - 4).max(0) as f64;
    }
    for (k, &(i, j)) in s.pairs.iter().enumerate() {
        for &(p, q) in &s.pairs[k + 1..] {
            cost += parallels(x[i], x[p], y[j], y[q], w);
        }
    }
    // Against each fixed line sounding at both chords.
    for &(p, q) in &s.fixed {
        for &(i, j) in &s.pairs {
            cost += parallels(x[i].min(p), x[i].max(p), y[j].min(q), y[j].max(q), w);
        }
    }
    // The outer voices: the bass, and the melody when there is one, else the top
    // voice. Each is the line that is outer at the second chord, followed from its own
    // last note; a line coming in has no motion into it.
    let top_is_ours = s.melody.is_none();
    let from_of = |j: usize| s.pairs.iter().find(|p| p.1 == j).map(|p| x[p.0]);
    let bass_from = if y.is_empty() { None } else { from_of(0) };
    let top = if top_is_ours {
        (y.len() >= 2)
            .then(|| from_of(y.len() - 1).map(|f| (f, y[y.len() - 1])))
            .flatten()
    } else {
        s.melody
    };
    if let (Some(b0), Some((top_from, top_to))) = (bass_from, top) {
        let (bass, sop) = (y[0] - b0, top_to - top_from);
        let outer = (top_to - y[0]).rem_euclid(12);
        if bass.signum() == sop.signum() && bass != 0 && sop.abs() > 2 && (outer == 0 || outer == 7)
        {
            cost += w.direct;
        }
    }
    for pair in s.pairs.windows(2) {
        let ((i, j), (p, q)) = (pair[0], pair[1]);
        if y[j] > x[p] || y[q] < x[i] {
            cost += w.overlap;
        }
    }
    let seventh = |i: usize| s.sevenths.contains(&PitchName::of(a.pitches[i]));
    if s.root_moves && !s.sevenths.is_empty() {
        for &(i, j) in &s.pairs {
            if seventh(i) && !matches!(x[i] - y[j], 1 | 2) {
                cost += w.seventh;
            }
        }
        cost += w.seventh * s.exits.iter().filter(|i| seventh(**i)).count() as f64;
        // A seventh falling to the next chord's leading tone may double it: resolving
        // a tendency tone comes before the doubling rules (ii7 to V with the leading
        // tone in the melody), so the doubling is not charged.
        if doubles
            && s.pairs.iter().any(|&(i, j)| {
                seventh(i)
                    && matches!(x[i] - y[j], 1 | 2)
                    && s.arrival_leading_tone == Some(y[j].rem_euclid(12))
            })
        {
            cost -= w.doubled_tendency;
        }
    }
    // The leading tone is ours to resolve only when our top voice is the top.
    if top_is_ours && !x.is_empty() {
        let top = x.len() - 1;
        if s.leading_tone == Some(PitchName::of(a.pitches[top])) {
            let rises = s
                .pairs
                .iter()
                .find(|(i, _)| *i == top)
                .is_some_and(|&(i, j)| y[j] - x[i] == 1);
            if !rises {
                cost += w.leading_tone;
            }
        }
    }
    cost
}

/// Most voicings of each chord the search keeps, the cheapest on their own.
const KEEP: usize = 120;

/// The cheapest voicing of each chord of a progression, taken as a whole. `None` for
/// a chord with no voicing in the ranges.
pub fn voice_chords(chords: &[ChordContext], ranges: &Ranges, w: &Weights) -> Vec<Option<Voicing>> {
    // A chord heard again in the same key over the same fixed notes has the same
    // voicings and costs: each list is worked out once.
    let mut seen: std::collections::HashMap<&ChordContext, std::rc::Rc<Vec<(Voicing, f64)>>> =
        std::collections::HashMap::new();
    let lists: Vec<std::rc::Rc<Vec<(Voicing, f64)>>> = chords
        .iter()
        .map(|c| {
            seen.entry(c)
                .or_insert_with(|| {
                    let mut l: Vec<(Voicing, f64)> = candidates(c, ranges)
                        .into_iter()
                        .map(|v| {
                            let cost = chord_cost(&v, c, ranges, w);
                            (v, cost)
                        })
                        .collect();
                    l.sort_by(|a, b| a.1.total_cmp(&b.1));
                    l.truncate(KEEP);
                    std::rc::Rc::new(l)
                })
                .clone()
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
        let mut prev_midi: Vec<Vec<i32>> = lists[i].iter().map(|(v, _)| v.midi()).collect();
        i += 1;
        while i < chords.len() && !lists[i].is_empty() {
            let (prev, cur) = (&lists[i - 1], &lists[i]);
            let step = Step::between(&chords[i - 1], &chords[i], ranges.voices.len());
            let cur_midi: Vec<Vec<i32>> = cur.iter().map(|(v, _)| v.midi()).collect();
            let mut next = Vec::with_capacity(cur.len());
            let mut ptr = Vec::with_capacity(cur.len());
            for ((b, cb), y) in cur.iter().zip(&cur_midi) {
                let doubles = doubles_leading_tone(b, &chords[i]);
                let (j, cost) = prev
                    .iter()
                    .zip(&prev_midi)
                    .enumerate()
                    .map(|(j, ((a, _), x))| (j, best[j] + step_cost(a, x, y, doubles, &step, w)))
                    .min_by(|p, q| p.1.total_cmp(&q.1))
                    .expect("never empty");
                next.push(cost + cb);
                ptr.push(j);
            }
            best = next;
            back.push(ptr);
            prev_midi = cur_midi;
            i += 1;
        }
        let mut k = (0..best.len())
            .min_by(|p, q| best[*p].total_cmp(&best[*q]))
            .expect("never empty");
        for step in (0..back.len()).rev() {
            out[start + step] = Some(lists[start + step][k].0.clone());
            k = back[step][k];
        }
    }
    out
}

/// Which voices go to which staves, and their ranges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    pub lines: Vec<Line>,
    pub ranges: Ranges,
    /// In words, for people and prompts: "four voices: Piano (three voices above the
    /// bass)".
    pub description: String,
}

/// One voice of one staff, and the voices (bass 0 upward) it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub staff: StaffId,
    pub voice: u8,
    pub voices: Vec<usize>,
}

fn line(staff: StaffId, voice: u8, voices: &[usize]) -> Line {
    Line {
        staff,
        voice,
        voices: voices.to_vec(),
    }
}

/// A keyboard or two-staff part's share of an ensemble, before the voices are
/// numbered: its voices low to high with ranges, which staff and staff voice each
/// goes to, and which go in one hand.
struct Group {
    name: String,
    voices: Vec<((i32, i32), StaffId, u8)>,
    hand: Option<(Vec<usize>, i32)>,
    words: String,
}

impl Texture {
    /// A piano: tenor, alto and soprano as chords in the upper staff, the bass in the
    /// lower.
    pub fn keyboard(upper: StaffId, lower: StaffId) -> Texture {
        Texture {
            lines: vec![line(upper, 1, &[1, 2, 3]), line(lower, 1, &[0])],
            ranges: Ranges::keyboard(),
            description: "four voices: three above the bass".into(),
        }
    }

    /// Two staves of two voices: soprano and alto above, tenor and bass below.
    pub fn chorale(upper: StaffId, lower: StaffId) -> Texture {
        Texture {
            lines: vec![
                line(upper, 1, &[3]),
                line(upper, 2, &[2]),
                line(lower, 1, &[1]),
                line(lower, 2, &[0]),
            ],
            ranges: Ranges::chorale(),
            description: "four voices, two a staff".into(),
        }
    }

    /// One staff for each voice, soprano first, in choir ranges.
    pub fn parts(staves: [StaffId; VOICES]) -> Texture {
        Texture {
            lines: (0..VOICES).map(|i| line(staves[i], 1, &[3 - i])).collect(),
            ranges: Ranges::chorale(),
            description: "four voices, one a part".into(),
        }
    }

    /// The texture for some parts, in any number: a part with two staves (or a
    /// keyboard instrument) takes four voices, as a keyboard or (`chorale`) two a
    /// staff; any other part takes one voice in its instrument's comfortable range.
    /// Voices are ordered low to high by the middle of their ranges; parts given
    /// highest first keep that order where ranges tie. At most [`MAX_VOICES`].
    pub fn for_parts(score: &Score, parts: &[PartId], chorale: bool) -> Result<Texture, String> {
        if parts.is_empty() {
            return Err("name the parts to voice into".into());
        }
        let mut groups: Vec<Group> = Vec::new();
        for (i, id) in parts.iter().enumerate() {
            let part = score.part(*id).ok_or("no such part")?;
            if parts[..i].contains(id) {
                return Err(format!("{} is named twice", part.name));
            }
            let staves: Vec<StaffId> = part.staves.iter().copied().collect();
            let range = crate::instrument::of_part(part);
            match staves.as_slice() {
                [upper, lower] => {
                    let r = if chorale {
                        Ranges::chorale()
                    } else {
                        Ranges::keyboard()
                    };
                    let places: [(StaffId, u8); 4] = if chorale {
                        [(*lower, 2), (*lower, 1), (*upper, 2), (*upper, 1)]
                    } else {
                        [(*lower, 1), (*upper, 1), (*upper, 1), (*upper, 1)]
                    };
                    groups.push(Group {
                        name: part.name.clone(),
                        voices: (0..4)
                            .map(|v| (r.voices[v], places[v].0, places[v].1))
                            .collect(),
                        hand: (!chorale).then(|| (vec![1, 2, 3], 12)),
                        words: if chorale {
                            format!("{} (two voices a staff)", part.name)
                        } else {
                            format!("{} (three voices above the bass)", part.name)
                        },
                    });
                }
                [staff] => {
                    let clef = score.staff(*staff).map(|s| s.clef);
                    let comfortable = match range {
                        Some(r) => r.comfortable,
                        None => match clef {
                            Some(Clef::Bass) => (40, 64),
                            Some(Clef::Tenor) | Some(Clef::Treble8vb) => (45, 69),
                            Some(Clef::Alto) => (48, 74),
                            Some(Clef::Percussion) => {
                                return Err(format!("{} is a percussion part", part.name));
                            }
                            _ => (55, 81),
                        },
                    };
                    groups.push(Group {
                        name: part.name.clone(),
                        voices: vec![(comfortable, *staff, 1)],
                        hand: None,
                        words: part.name.clone(),
                    });
                }
                _ => {
                    return Err(format!(
                        "{} has {} staves; Playford voices into parts with one or two",
                        part.name,
                        staves.len()
                    ));
                }
            }
        }
        // The classic four one-staff parts, soprano first, with no known ranges: a
        // choir.
        let known = parts
            .iter()
            .any(|p| crate::instrument::of(score, *p).is_some());
        if groups.len() == VOICES && groups.iter().all(|g| g.voices.len() == 1) && !known {
            let staves: Vec<StaffId> = groups.iter().map(|g| g.voices[0].1).collect();
            let mut t = Texture::parts([staves[0], staves[1], staves[2], staves[3]]);
            t.description = format!(
                "four voices, one a part: {}",
                groups
                    .iter()
                    .map(|g| g.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return Ok(t);
        }
        let total: usize = groups.iter().map(|g| g.voices.len()).sum();
        if total > MAX_VOICES {
            return Err(format!(
                "that is {total} voices; Playford voices at most {MAX_VOICES} at once"
            ));
        }
        // Every voice, with its group and place in the group; low to high.
        let mut all: Vec<(usize, usize)> = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            for v in 0..group.voices.len() {
                all.push((g, v));
            }
        }
        let middle = |(g, v): (usize, usize)| {
            let (lo, hi) = groups[g].voices[v].0;
            lo + hi
        };
        // Parts are given highest first, so a tie keeps the later part lower.
        all.sort_by_key(|&(g, v)| (middle((g, v)), std::cmp::Reverse(g), v));
        let index_of = |g: usize, v: usize| all.iter().position(|x| *x == (g, v)).expect("listed");
        let mut lines: Vec<Line> = Vec::new();
        let mut hands = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            for (v, (_, staff, voice)) in group.voices.iter().enumerate() {
                let i = index_of(g, v);
                match lines
                    .iter_mut()
                    .find(|l| l.staff == *staff && l.voice == *voice)
                {
                    Some(l) => l.voices.push(i),
                    None => lines.push(line(*staff, *voice, &[i])),
                }
            }
            if let Some((vs, span)) = &group.hand {
                hands.push((vs.iter().map(|v| index_of(g, *v)).collect(), *span));
            }
        }
        let ranges = Ranges {
            voices: all.iter().map(|&(g, v)| groups[g].voices[v].0).collect(),
            hands,
        };
        let description = format!(
            "{total} voice{}: {}",
            if total == 1 { "" } else { "s" },
            groups
                .iter()
                .map(|g| g.words.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        Ok(Texture {
            lines,
            ranges,
            description,
        })
    }

    pub fn lines(&self) -> Vec<Line> {
        self.lines.clone()
    }

    /// The staves it writes, each once.
    pub fn staves(&self) -> Vec<StaffId> {
        let mut out: Vec<StaffId> = Vec::new();
        for l in &self.lines {
            if !out.contains(&l.staff) {
                out.push(l.staff);
            }
        }
        out
    }

    pub fn ranges(&self) -> Ranges {
        self.ranges.clone()
    }
}

/// A voicing held from `start` to `end`, in whole notes from the start of the score.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub start: Fraction,
    pub end: Fraction,
    pub voicing: Voicing,
    /// The chord goes on in the next one, with a part resting or coming in: a voice
    /// that keeps its pitch is tied into it rather than played again.
    pub joined: bool,
}

/// How a line plays each chord it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Figure {
    /// Held for the chord's span (tied over bar lines).
    Held,
    /// Struck again every note value.
    Repeated,
    /// One note at a time, low to high, again and again.
    Up,
    /// One note at a time, high to low.
    Down,
    /// Low, high, middle, high: the Alberti figure.
    Alberti,
}

/// A figure and the note value it moves in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pattern {
    pub figure: Figure,
    pub every: NoteValue,
}

impl Pattern {
    pub const HELD: Pattern = Pattern {
        figure: Figure::Held,
        every: NoteValue {
            base: playford_core::BaseValue::Whole,
            dots: 0,
        },
    };

    /// A pattern as people write it: `held`, `repeated 4`, `broken 8`, `broken down
    /// 16`, `alberti 8`. Repeated chords move in quarters unless a value is given,
    /// the others in eighths.
    pub fn parse(text: &str) -> Result<Pattern, String> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let bad = || {
            format!(
                "{:?}: a pattern is held, repeated, broken, broken down or alberti, then a note value (\"alberti 16\")",
                text.trim()
            )
        };
        let (figure, rest) = match words
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["held", rest @ ..] => (Figure::Held, rest.to_vec()),
            ["repeated", rest @ ..] => (Figure::Repeated, rest.to_vec()),
            ["broken", "down", rest @ ..] => (Figure::Down, rest.to_vec()),
            ["broken", "up", rest @ ..] | ["broken", rest @ ..] => (Figure::Up, rest.to_vec()),
            ["alberti", rest @ ..] => (Figure::Alberti, rest.to_vec()),
            _ => return Err(bad()),
        };
        let every = match rest.as_slice() {
            [] => match figure {
                Figure::Repeated => NoteValue::new(playford_core::BaseValue::Quarter, 0),
                _ => NoteValue::new(playford_core::BaseValue::Eighth, 0),
            },
            [v] if figure != Figure::Held => value(v).ok_or_else(bad)?,
            _ => return Err(bad()),
        };
        if figure == Figure::Held {
            return Ok(Pattern::HELD);
        }
        Ok(Pattern { figure, every })
    }

    /// The notes struck at the `k`th step of a chord whose line has `notes` (low to
    /// high).
    fn notes(self, notes: &[SpelledPitch], k: usize) -> Vec<SpelledPitch> {
        let n = notes.len();
        match self.figure {
            Figure::Held | Figure::Repeated => notes.to_vec(),
            Figure::Up => vec![notes[k % n]],
            Figure::Down => vec![notes[n - 1 - k % n]],
            Figure::Alberti => {
                let order = [0, n - 1, n / 2, n - 1];
                vec![notes[order[k % 4]]]
            }
        }
    }
}

/// A note value written as PTF writes it: 1, 2, 4, 8, 16 or 32, with dots.
fn value(text: &str) -> Option<NoteValue> {
    let base = text.trim_end_matches('.');
    let dots = (text.len() - base.len()) as u8;
    let den: i64 = base.parse().ok()?;
    if !matches!(den, 1 | 2 | 4 | 8 | 16 | 32) || dots > 2 {
        return None;
    }
    let plain = Fraction::new(1, den);
    let length = (0..=dots).fold(Fraction::ZERO, |sum, d| {
        sum + plain * Fraction::new(1, 1 << d)
    });
    NoteValue::from_length(length)
}

/// A pattern for one part of the texture, or (`part` absent) for all of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartPattern {
    pub part: Option<PartId>,
    pub pattern: Pattern,
}

impl PartPattern {
    /// `Piano: alberti 16`, or a pattern alone for every part.
    pub fn parse(score: &Score, spec: &str) -> Result<PartPattern, String> {
        let (part, pattern) = match spec.rsplit_once(':') {
            Some((name, pattern)) => {
                let name = name.trim();
                let part = score
                    .parts()
                    .find(|p| p.name.eq_ignore_ascii_case(name))
                    .map(|p| p.id)
                    .ok_or_else(|| format!("no part is named {name:?}"))?;
                (Some(part), pattern)
            }
            None => (None, spec),
        };
        Ok(PartPattern {
            part,
            pattern: Pattern::parse(pattern)?,
        })
    }
}

/// Where a chord can change: on sixteenths from the bar line.
const STEP: i64 = 16;

/// The `replace_bars` commands that write the held voicings into the bars of `range`,
/// with rests where nothing is held, each line in its pattern (one for each of the
/// texture's lines; held when absent). Held notes that cross a bar line, and any note
/// across a beat a note value cannot cross, are tied. A broken or Alberti figure needs
/// two notes or more in the line: a line of one voice holds its note. A figure
/// starts again with each chord. Each held chord must start and end on a sixteenth
/// from its bar line (or at the bar line).
pub fn realize(
    score: &Score,
    texture: &Texture,
    range: Range<usize>,
    held: &[Held],
    patterns: &[Pattern],
) -> Result<Vec<Command>, String> {
    let bars = Bars::of(score);
    let mut commands = Vec::new();
    for (n, line) in texture.lines().into_iter().enumerate() {
        let pattern = patterns.get(n).copied().unwrap_or(Pattern::HELD);
        let mut out: Vec<Option<Vec<BarItem>>> = Vec::new();
        for i in range.clone() {
            let (b0, b1) = (bars.starts[i], bars.starts[i + 1]);
            let len = b1 - b0;
            let time = bars.times[i];
            let phase = phase(score, i, time, len);
            let mut items = Vec::new();
            let mut at = b0;
            // Notes from `from` to `to` (a rest when there are none), each with
            // whether it is tied on at the end.
            let mut put = |from: Fraction, to: Fraction, chord: &[(SpelledPitch, bool)]| {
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
                    let notes = chord
                        .iter()
                        .map(|&(pitch, tie_on)| NoteSpec {
                            pitch,
                            id: None,
                            tie: k < last || tie_on,
                            tie_to: None,
                        })
                        .collect();
                    items.push(BarItem::Event(EventSpec {
                        id: None,
                        value,
                        notes,
                        explicit: false,
                    }));
                }
                Ok::<(), String>(())
            };
            for (k, h) in held.iter().enumerate() {
                if h.end <= b0 || h.start >= b1 {
                    continue;
                }
                let (s, e) = (h.start.max(b0), h.end.min(b1));
                if s > at {
                    put(at, s, &[])?;
                }
                let next = held
                    .get(k + 1)
                    .filter(|n| h.joined && h.end <= b1 && n.start == h.end);
                // The line's notes, low to high; none when its voices rest.
                let notes: Vec<(usize, SpelledPitch)> = line
                    .voices
                    .iter()
                    .filter_map(|&v| Some((v, h.voicing.pitch(v)?)))
                    .collect();
                let figured = match pattern.figure {
                    Figure::Held => false,
                    Figure::Repeated => true,
                    _ => notes.len() >= 2,
                };
                if figured && !notes.is_empty() {
                    let pitches: Vec<SpelledPitch> = notes.iter().map(|(_, p)| *p).collect();
                    let step = pattern.every.length();
                    let mut t = s;
                    while t < e {
                        let k = ((t - h.start) / step).floor();
                        let u = (h.start + step * Fraction::from_int(k + 1)).min(e);
                        let struck: Vec<(SpelledPitch, bool)> = pattern
                            .notes(&pitches, k as usize)
                            .into_iter()
                            .map(|p| (p, false))
                            .collect();
                        put(t, u, &struck)?;
                        t = u;
                    }
                } else {
                    let chord: Vec<(SpelledPitch, bool)> = notes
                        .iter()
                        .map(|&(v, pitch)| {
                            let on = h.end > b1
                                || next.is_some_and(|n| n.voicing.pitch(v) == Some(pitch));
                            (pitch, on)
                        })
                        .collect();
                    put(s, e, &chord)?;
                }
                at = e;
            }
            if at < b1 {
                put(at, b1, &[])?;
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
    /// Staves whose music the voices are written around (a melody): their notes
    /// count toward each chord, and motion against them is scored. By default every
    /// staff outside the texture with notes in these bars.
    pub around: Option<Vec<StaffId>>,
    /// Parts of the texture that rest for some bars (tacet): their voices are left
    /// out of the chords there, and a chord held into or out of those bars is split
    /// where the rest begins and ends.
    pub rests: Vec<Rest>,
    /// How parts play their chords, in order: a later pattern for a part replaces an
    /// earlier one, and one without a part is for every part. Held when none says.
    pub patterns: Vec<PartPattern>,
}

/// A part of the texture resting for some bars (indices, end excluded).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rest {
    pub part: PartId,
    pub bars: Range<usize>,
}

impl Rest {
    /// A rest as people write it: a part's name, a colon, and a bar number or range
    /// ("Oboe: 5-8", "Violin 1: 12").
    pub fn parse(score: &Score, spec: &str) -> Result<Rest, String> {
        let bad = || format!("{spec:?}: write a part, a colon and bars, such as \"Oboe: 5-8\"");
        let (name, bars) = spec.rsplit_once(':').ok_or_else(bad)?;
        let name = name.trim();
        let part = score
            .parts()
            .find(|p| p.name.eq_ignore_ascii_case(name))
            .map(|p| p.id)
            .ok_or_else(|| format!("no part is named {name:?}"))?;
        let number = |t: &str| t.trim().parse::<i64>().map_err(|_| bad());
        let (a, b) = match bars.split_once('-') {
            Some((a, b)) => (number(a)?, number(b)?),
            None => {
                let n = number(bars)?;
                (n, n)
            }
        };
        let index = |n: i64| {
            score
                .measure_index_for_number(n)
                .ok_or_else(|| format!("bar {n} does not exist"))
        };
        let (a, b) = (index(a)?, index(b)?);
        if b < a {
            return Err(bad());
        }
        Ok(Rest {
            part,
            bars: a..b + 1,
        })
    }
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
    /// When some line breaks its chords into figures (broken, Alberti), the same
    /// voicings written held: voice leading is judged on the chords under a figure,
    /// not note by note, so this is what to check.
    pub held: Option<Transaction>,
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
    // Which part each of the texture's voices belongs to, and where parts rest, in
    // whole notes from the start.
    let total = opts.texture.ranges.voices.len();
    let mut part_of: Vec<Option<PartId>> = vec![None; total];
    for l in &lines {
        let part = score.staff(l.staff).map(|st| st.part);
        for v in &l.voices {
            if let Some(slot) = part_of.get_mut(*v) {
                *slot = part;
            }
        }
    }
    let mut rests: Vec<(PartId, Fraction, Fraction)> = Vec::new();
    for r in &opts.rests {
        if !part_of.contains(&Some(r.part)) {
            let name = score.part(r.part).map_or("that part", |p| p.name.as_str());
            return Err(format!(
                "{name} rests, but it is not one of the parts being voiced"
            ));
        }
        let (a, b) = (r.bars.start.min(count), r.bars.end.min(count));
        if a < b {
            rests.push((r.part, bars.starts[a], bars.starts[b]));
        }
    }
    // A point on the sixteenth grid of its bar, in whole notes from the start.
    let snap = |i: usize, offset: Fraction| {
        let ticks = (offset * Fraction::from_int(STEP) + Fraction::new(1, 2)).floor();
        let snapped = Fraction::new(ticks, STEP).min(score.measure_length(i));
        (bars.starts[i] + snapped, snapped != offset)
    };
    let mut skipped = Vec::new();
    let mut moved = 0;
    let mut spans: Vec<(Fraction, Fraction, ChordContext)> = Vec::new();
    // Whether each span goes on in the next (a span split where a part rests).
    let mut joined: Vec<bool> = Vec::new();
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
        let chord = ChordContext::new(symbol, Some(key));
        // Split where a rest begins or ends, so each piece has one set of voices.
        let mut cuts: Vec<Fraction> = rests
            .iter()
            .flat_map(|(_, a, b)| [*a, *b])
            .filter(|t| start < *t && *t < end)
            .collect();
        cuts.sort();
        cuts.dedup();
        let mut from = start;
        let pieces = cuts.len() + 1;
        for (k, to) in cuts.into_iter().chain([end]).enumerate() {
            joined.push(k + 1 < pieces);
            let mut piece = chord.clone();
            piece.resting = (0..total)
                .filter(|v| {
                    rests
                        .iter()
                        .any(|(p, a, b)| part_of[*v] == Some(*p) && *a <= from && from < *b)
                })
                .collect();
            spans.push((from, to, piece));
            from = to;
        }
    }

    // The music the voices go around, and the notes of it each chord starts against.
    let slices = crate::slice::slices_in(score, &bars, range.clone());
    let written = opts.texture.staves();
    let around: Vec<StaffId> = match &opts.around {
        Some(a) => a.iter().copied().filter(|s| !written.contains(s)).collect(),
        None => {
            let mut a: Vec<StaffId> = Vec::new();
            for sl in &slices {
                for n in &sl.notes {
                    if !written.contains(&n.staff) && !a.contains(&n.staff) {
                        a.push(n.staff);
                    }
                }
            }
            a
        }
    };
    let ranges = opts.texture.ranges();
    // A fixed line is a melody to stay under when it sits above the middle of the
    // texture: a flute over a wind quintet's other four is; a cello tune inside a
    // piano accompaniment is not.
    let middle = if ranges.voices.is_empty() {
        60
    } else {
        ranges.voices.iter().map(|(lo, hi)| lo + hi).sum::<i32>() / (2 * ranges.voices.len() as i32)
    };
    let above: Vec<bool> = around
        .iter()
        .map(|staff| {
            let mut m: Vec<i32> = slices
                .iter()
                .flat_map(|sl| sl.notes.iter())
                .filter(|n| n.staff == *staff)
                .map(|n| n.pitch.midi())
                .collect();
            m.sort_unstable();
            m.get(m.len() / 2).is_some_and(|mid| *mid > middle)
        })
        .collect();
    let top = |sl: &crate::slice::Slice, staff: StaffId| {
        sl.notes
            .iter()
            .filter(|n| n.staff == staff)
            .max_by_key(|n| n.pitch.midi())
            .map(|n| n.pitch)
    };
    // Slices are in time order: each chord's are found by halving.
    for (start, end, chord) in &mut spans {
        let k = slices.partition_point(|sl| sl.start <= *start);
        let Some(sl) = k
            .checked_sub(1)
            .map(|i| &slices[i])
            .filter(|sl| *start < sl.end)
        else {
            continue;
        };
        // What sounded just before, for the motion into this chord.
        let prev = if sl.start < *start {
            Some(sl)
        } else {
            k.checked_sub(2)
                .map(|i| &slices[i])
                .filter(|p| *start <= p.end)
        };
        for (line, staff) in around.iter().enumerate() {
            let first = top(sl, *staff);
            if let Some(pitch) = first {
                chord.fixed.push(FixedNote {
                    line,
                    pitch,
                    above: above[line],
                    before: prev.and_then(|p| top(p, *staff)),
                });
            }
            for later in slices[k..]
                .iter()
                .take_while(|l| l.start < *end)
                .filter_map(|l| top(l, *staff))
            {
                let new = first.map(PitchName::of) != Some(PitchName::of(later))
                    && !chord.heard.iter().any(|h| h.pitch == later);
                if new {
                    chord.heard.push(FixedNote {
                        line,
                        pitch: later,
                        above: above[line],
                        before: None,
                    });
                }
            }
        }
    }
    let chords: Vec<ChordContext> = spans.iter().map(|(_, _, c)| c.clone()).collect();
    let voiced = voice_chords(&chords, &ranges, &opts.weights);
    let mut held = Vec::new();
    for (((start, end, chord), v), joined) in spans.iter().zip(&voiced).zip(joined) {
        match v {
            Some(voicing) => held.push(Held {
                start: *start,
                end: *end,
                voicing: voicing.clone(),
                joined,
            }),
            None => skipped.push(Skipped {
                bar: score.measure_number(bars.starts.partition_point(|s| s <= start) - 1),
                symbol: chord.symbol.to_string(),
                reason: "no voicing fits the ranges".into(),
            }),
        }
    }
    // Each line's pattern, by its part.
    let mut patterns = vec![Pattern::HELD; lines.len()];
    for pp in &opts.patterns {
        if let Some(part) = pp.part
            && !part_of.contains(&Some(part))
        {
            let name = score.part(part).map_or("that part", |p| p.name.as_str());
            return Err(format!(
                "{name} has a pattern, but it is not one of the parts being voiced"
            ));
        }
        for (n, l) in lines.iter().enumerate() {
            let line_part = score.staff(l.staff).map(|st| st.part);
            if pp.part.is_none() || pp.part == line_part {
                patterns[n] = pp.pattern;
            }
        }
    }
    let commands = realize(score, &opts.texture, range.clone(), &held, &patterns)?;
    let broken = patterns
        .iter()
        .any(|p| matches!(p.figure, Figure::Up | Figure::Down | Figure::Alberti));
    let held_tx = if broken {
        Some(Transaction {
            label: "Voice the harmony".into(),
            commands: realize(score, &opts.texture, range, &held, &[])?,
        })
    } else {
        None
    };
    Ok(Voiced {
        transaction: Transaction {
            label: "Voice the harmony".into(),
            commands,
        },
        voicings: held.iter().map(|h| h.voicing.clone()).collect(),
        skipped,
        moved,
        held: held_tx,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chord(s: &str, key: &str) -> ChordContext {
        let tonic = ChordSymbol::parse(key).unwrap().root;
        ChordContext::new(
            ChordSymbol::parse(s).unwrap(),
            Some(Key {
                tonic,
                mode: playford_core::Mode::Major,
            }),
        )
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
        let all = candidates(&c, &Ranges::chorale());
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
        let v: Vec<Voicing> = voice_chords(&chords, &Ranges::chorale(), &w)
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
            let have: Vec<PitchName> = v.pitches.iter().map(|p| PitchName::of(*p)).collect();
            for (t, required) in c.symbol.tones() {
                assert!(!required || have.contains(&t), "{} lacks {t}", names(v));
            }
        }
    }

    #[test]
    fn two_voices_under_a_melody_count_its_notes() {
        // A cello and a viola under a violin that has the third.
        let ranges = Ranges {
            voices: vec![(36, 69), (48, 79)],
            hands: Vec::new(),
        };
        let mut c = chord("C", "C");
        c.fixed.push(FixedNote {
            line: 0,
            pitch: SpelledPitch::new(playford_core::Step::E, 0, 5),
            above: true,
            before: None,
        });
        let w = Weights::default();
        let v = voice_chords(&[c.clone()], &ranges, &w)[0].clone().unwrap();
        let names: Vec<String> = v
            .pitches
            .iter()
            .map(|p| PitchName::of(*p).to_string())
            .collect();
        // Root in the bass; the other voice takes the fifth, not a third the melody has.
        assert_eq!(names, ["C", "G"], "{}", names.join(" "));
        assert!(v.pitches.iter().all(|p| p.midi() < 76));
    }

    #[test]
    fn a_resting_voice_leaves_the_bass_to_the_next() {
        let r = Ranges::keyboard().without(&[0]);
        assert_eq!(r.voices, [(52, 72), (55, 74), (57, 76)]);
        assert_eq!(r.hands, [(vec![0, 1, 2], 12)]);
        let mut c = chord("G7", "C");
        c.resting = vec![0];
        let all = candidates(&c, &Ranges::keyboard());
        assert!(!all.is_empty());
        for v in &all {
            assert_eq!(v.pitches.len(), 3);
            assert_eq!(PitchName::of(v.pitches[0]).to_string(), "G");
            assert_eq!(v.pitch(0), None);
            assert_eq!(v.pitch(1), Some(v.pitches[0]));
        }
        // With every voice resting, the chord is silence.
        c.resting = vec![0, 1, 2, 3];
        let v = voice_chords(&[c], &Ranges::keyboard(), &Weights::default());
        assert_eq!(v[0].as_ref().map(|v| v.pitches.len()), Some(0));
    }

    #[test]
    fn a_voice_that_stops_on_a_seventh_leaves_it_unresolved() {
        let w = Weights::default();
        let p = |s: playford_core::Step, o| SpelledPitch::new(s, 0, o);
        use playford_core::Step::*;
        let g7 = chord("G7", "C");
        let c = chord("C", "C");
        // Bass G2, tenor F3 (the seventh), alto B3, soprano D4.
        let a = Voicing {
            pitches: vec![p(G, 2), p(F, 3), p(B, 3), p(D, 4)],
            resting: Vec::new(),
        };
        let on = Voicing {
            pitches: vec![p(C, 3), p(E, 3), p(C, 4), p(C, 4)],
            resting: Vec::new(),
        };
        let mut c_rest = c.clone();
        c_rest.resting = vec![1];
        let off = Voicing {
            pitches: vec![p(C, 3), p(C, 4), p(C, 4)],
            resting: vec![1],
        };
        let resolved = motion_cost(&a, &g7, &on, &c, &w);
        let dropped = motion_cost(&a, &g7, &off, &c_rest, &w);
        // The tenor's step down is no longer counted, but the seventh is.
        let step = w.motion;
        assert_eq!(dropped, resolved - step + w.seventh, "{resolved} {dropped}");
    }

    #[test]
    fn a_seventh_resolves_into_a_leading_tone_the_melody_has() {
        // ii7 to V7 to I under a melody D5, B4, C5: the seventh of Dm7 (C) must fall
        // to B though the melody has B too.
        use playford_core::Step::*;
        let w = Weights::default();
        let ranges = Ranges {
            voices: vec![(36, 64), (41, 67), (52, 76), (62, 86)],
            hands: Vec::new(),
        };
        let melody = [
            SpelledPitch::new(D, 0, 5),
            SpelledPitch::new(B, 0, 4),
            SpelledPitch::new(C, 0, 5),
        ];
        let mut failures = 0;
        // Every way in: what comes before decides which voice has the seventh.
        for first in ["C", "Am", "F", "C/E", "Em"] {
            let chords: Vec<ChordContext> = [first, "Dm7", "G7", "C"]
                .iter()
                .enumerate()
                .map(|(k, s)| {
                    let mut c = chord(s, "C");
                    if k > 0 {
                        c.fixed.push(FixedNote {
                            line: 0,
                            pitch: melody[k - 1],
                            above: true,
                            before: None,
                        });
                    } else {
                        c.fixed.push(FixedNote {
                            line: 0,
                            pitch: SpelledPitch::new(E, 0, 5),
                            above: true,
                            before: None,
                        });
                    }
                    c
                })
                .collect();
            let v: Vec<Voicing> = voice_chords(&chords, &ranges, &w)
                .into_iter()
                .map(Option::unwrap)
                .collect();
            for (i, p) in v[1].pitches.iter().enumerate() {
                if PitchName::of(*p).to_string() == "C" {
                    let d = p.midi() - v[2].pitches[i].midi();
                    if !matches!(d, 1 | 2) {
                        failures += 1;
                    }
                }
            }
        }
        assert_eq!(failures, 0);
    }

    #[test]
    fn patterns_are_read_as_written_and_figure_their_notes() {
        use playford_core::BaseValue::*;
        let p = |t: &str| Pattern::parse(t).unwrap();
        assert_eq!(
            p("alberti"),
            Pattern {
                figure: Figure::Alberti,
                every: NoteValue::new(Eighth, 0)
            }
        );
        assert_eq!(
            p("Repeated"),
            Pattern {
                figure: Figure::Repeated,
                every: NoteValue::new(Quarter, 0)
            }
        );
        assert_eq!(p("broken down 16").figure, Figure::Down);
        assert_eq!(p("broken up 4.").every, NoteValue::new(Quarter, 1));
        assert_eq!(p("held"), Pattern::HELD);
        for bad in ["", "arpeggio", "alberti 3", "held 8", "broken 8 8"] {
            assert!(Pattern::parse(bad).is_err(), "{bad}");
        }
        use playford_core::Step::*;
        let c = [
            SpelledPitch::new(C, 0, 4),
            SpelledPitch::new(E, 0, 4),
            SpelledPitch::new(G, 0, 4),
        ];
        let take = |pat: &str| -> Vec<String> {
            (0..4)
                .map(|k| {
                    p(pat)
                        .notes(&c, k)
                        .iter()
                        .map(|n| n.to_string())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect()
        };
        assert_eq!(take("alberti"), ["C4", "G4", "E4", "G4"]);
        assert_eq!(take("broken"), ["C4", "E4", "G4", "C4"]);
        assert_eq!(take("broken down"), ["G4", "E4", "C4", "G4"]);
        assert_eq!(take("repeated 8")[0], "C4 E4 G4");
    }

    #[test]
    fn rules_turned_off_cost_nothing() {
        let mut rules = Rules::default();
        rules.turn_off(Rule::ParallelFifths);
        let w = Weights::following(&rules);
        assert_eq!(w.parallel_fifths, 0.0);
        assert_eq!(w.parallel_octaves, Weights::default().parallel_octaves);
    }
}
