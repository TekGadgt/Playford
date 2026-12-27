//! Key estimates, for a passage and bar by bar.
//!
//! A passage's pitch classes are weighted by how long they sound and compared with
//! the Krumhansl–Kessler profiles of all 24 major and minor keys. A key's fit is
//! the correlation, from -1 to 1, less a penalty for time spent on notes outside the
//! key's scale that the signature writes plain (4 times the share of the time spent
//! on them), so it can fall below -1. The written key signature also breaks near ties: a key it names gets
//! a small bonus in the ranking, never in the reported fit. A signature that names
//! its mode ("C major") names only that key, not its relative.
//!
//! Regions come from fits bar by bar, each bar weighed with its neighbours, and a cost
//! for every change of key, so a key changes only when the music stays away long
//! enough to pay for it (a best path found by dynamic programming). A region is at
//! least [`MIN_REGION`] bars long, so one chord cannot make a key of its own.

use std::fmt;

use playford_core::{KeySignature, Mode, Score};
use serde::Serialize;

use crate::name::PitchName;
use crate::slice::{Bars, Slice};

/// A key: a tonic and a mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct Key {
    pub tonic: PitchName,
    pub mode: Mode,
}

impl Key {
    /// The key signature's position on the line of fifths: sharps positive.
    pub fn fifths(self) -> i32 {
        match self.mode {
            Mode::Major => self.tonic.fifths(),
            Mode::Minor => self.tonic.fifths() - 3,
        }
    }

    /// The key a signature names, major when it names no mode.
    pub fn of_signature(k: KeySignature) -> Key {
        let mode = k.mode.unwrap_or(Mode::Major);
        let offset = if mode == Mode::Minor { 3 } else { 0 };
        Key {
            tonic: PitchName::from_fifths(k.fifths as i32 + offset),
            mode,
        }
    }

    /// The pitch class a semitone below the tonic.
    pub fn leading_tone(self) -> u8 {
        (self.tonic.pitch_class() + 11) % 12
    }

    /// The pitch class a fifth above the tonic.
    pub fn dominant(self) -> u8 {
        (self.tonic.pitch_class() + 7) % 12
    }

    /// The key with this tonic pitch class and mode, spelled with the signature
    /// nearest `near` (in fifths), of at most seven sharps or flats.
    fn spelled(pc: u8, mode: Mode, near: i32) -> Key {
        (-7..=7)
            .map(|f| Key::of_signature(KeySignature::new(f, Some(mode))))
            .filter(|k| k.tonic.pitch_class() == pc)
            .min_by_key(|k| ((k.fifths() - near).abs(), k.fifths().abs()))
            .expect("every pitch class has a key within seven accidentals")
    }
}

/// "D major", "F# minor".
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mode = match self.mode {
            Mode::Major => "major",
            Mode::Minor => "minor",
        };
        write!(f, "{} {mode}", self.tonic)
    }
}

/// One candidate key and how well it fits.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct KeyEstimate {
    pub key: Key,
    /// Correlation with the key's profile, from -1 to 1, less the penalty for notes
    /// outside its scale.
    pub fit: f64,
    /// Whether the written key signature names this key: its own, or its relative's
    /// when the signature does not say major or minor.
    pub matches_signature: bool,
}

/// Whether a key signature names a key (see [`KeyEstimate::matches_signature`]).
pub fn names(signature: KeySignature, key: Key) -> bool {
    key.fifths() == signature.fifths as i32 && signature.mode.is_none_or(|m| m == key.mode)
}

/// Krumhansl–Kessler probe-tone profiles, from the tonic up.
const MAJOR_PROFILE: [f64; 12] = [
    6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
];
const MINOR_PROFILE: [f64; 12] = [
    6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
];

/// Added to a key's fit when ranking if the key signature is its own.
const SIGNATURE_BONUS: f64 = 0.05;

/// How long each pitch class sounds in some slices, in whole notes.
pub fn weights<'a>(slices: impl IntoIterator<Item = &'a Slice>) -> [f64; 12] {
    let mut w = [0.0; 12];
    for s in slices {
        let d = s.duration();
        let d = d.numer() as f64 / d.denom() as f64;
        for n in &s.notes {
            w[PitchName::of(n.pitch).pitch_class() as usize] += d;
        }
    }
    w
}

fn correlation(a: &[f64; 12], b: &[f64]) -> f64 {
    let ma = a.iter().sum::<f64>() / 12.0;
    let mb = b.iter().sum::<f64>() / 12.0;
    let (mut num, mut da, mut db) = (0.0, 0.0, 0.0);
    for i in 0..12 {
        num += (a[i] - ma) * (b[i] - mb);
        da += (a[i] - ma).powi(2);
        db += (b[i] - mb).powi(2);
    }
    if da == 0.0 || db == 0.0 {
        0.0
    } else {
        num / (da * db).sqrt()
    }
}

/// Scale degrees, in semitones above the tonic. Minor has both forms of its sixth
/// and seventh, natural and raised.
const MAJOR_SCALE: [usize; 7] = [0, 2, 4, 5, 7, 9, 11];
const MINOR_SCALE: [usize; 9] = [0, 2, 3, 5, 7, 8, 9, 10, 11];

/// Taken from a key's fit for each whole of the music's time spent on notes that
/// the key signature makes plain (written without accidentals) but that lie outside
/// the key's scale. The profiles alone barely count such notes: a melody in G major
/// that dwells on B and D fits B minor better, its C naturals notwithstanding. Notes
/// written with accidentals cost nothing, since they are the composer's own chromatic
/// notes: an applied chord's leading tone, a Picardy third.
const FOREIGN: f64 = 4.0;

/// The share of the time in some weights spent on notes plain in the signature
/// but outside a key's scale.
fn foreign(w: &[f64; 12], tonic: usize, minor: bool, signature: KeySignature) -> f64 {
    let total: f64 = w.iter().sum();
    if total == 0.0 {
        return 0.0;
    }
    let plain_tonic = Key::of_signature(KeySignature::new(signature.fifths, Some(Mode::Major)))
        .tonic
        .pitch_class() as usize;
    let scale: &[usize] = if minor { &MINOR_SCALE } else { &MAJOR_SCALE };
    let in_key = |pc: usize| scale.contains(&((pc + 12 - tonic) % 12));
    let outside: f64 = MAJOR_SCALE
        .iter()
        .map(|d| (plain_tonic + d) % 12)
        .filter(|pc| !in_key(*pc))
        .map(|pc| w[pc])
        .sum();
    outside / total
}

/// The fit of each of the 24 keys to some weights, unranked: major keys on C to B,
/// then minor keys. The profile correlation, less [`FOREIGN`] for each whole of the
/// time spent on the signature's plain notes outside the key. All zero when nothing
/// sounds.
fn fits(w: &[f64; 12], signature: KeySignature) -> [f64; 24] {
    let mut out = [0.0; 24];
    for (m, profile) in [MAJOR_PROFILE, MINOR_PROFILE].iter().enumerate() {
        for tonic in 0..12 {
            let rotated: Vec<f64> = (0..12).map(|i| profile[(i + 12 - tonic) % 12]).collect();
            out[m * 12 + tonic] =
                correlation(w, &rotated) - FOREIGN * foreign(w, tonic, m == 1, signature);
        }
    }
    out
}

fn key_at(i: usize, signature: KeySignature) -> Key {
    let mode = if i < 12 { Mode::Major } else { Mode::Minor };
    Key::spelled((i % 12) as u8, mode, signature.fifths as i32)
}

/// All 24 keys ranked for some weights, best first; empty when nothing sounds.
pub fn estimate(w: &[f64; 12], signature: KeySignature) -> Vec<KeyEstimate> {
    if w.iter().all(|x| *x == 0.0) {
        return Vec::new();
    }
    let f = fits(w, signature);
    let mut out: Vec<KeyEstimate> = (0..24)
        .map(|i| {
            let key = key_at(i, signature);
            KeyEstimate {
                key,
                fit: (f[i] * 1000.0).round() / 1000.0,
                matches_signature: names(signature, key),
            }
        })
        .collect();
    let rank = |e: &KeyEstimate| {
        e.fit
            + if e.matches_signature {
                SIGNATURE_BONUS
            } else {
                0.0
            }
    };
    out.sort_by(|a, b| rank(b).total_cmp(&rank(a)));
    out
}

/// How well a key fits some bars (by index), as a region's fit is reported.
pub fn fit_in(info: &Bars, slices: &[Slice], bars: std::ops::Range<usize>, key: Key) -> f64 {
    let signature = info.keys[bars.start];
    let w = weights(slices.iter().filter(|s| bars.contains(&s.measure)));
    let k = (key.tonic.pitch_class() as usize) + if key.mode == Mode::Minor { 12 } else { 0 };
    (fits(&w, signature)[k] * 1000.0).round() / 1000.0
}

/// A stretch of bars in one key.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Region {
    /// Bar indices, first and last (inclusive).
    pub first: usize,
    pub last: usize,
    pub key: Key,
    /// The key's fit over the whole region.
    pub fit: f64,
}

/// The cost of changing key, against fits that run from -1 to 1 a bar.
const CHANGE_COST: f64 = 0.4;
/// Added to a bar's fit for a key its signature names.
const REGION_BONUS: f64 = 0.1;
/// How much the bars on either side count towards a bar's fit.
const NEIGHBOUR: f64 = 0.5;
/// The fewest bars a key region has, unless the passage is shorter.
pub const MIN_REGION: usize = 2;

/// Key regions over some bars, given their slices (which must lie in those bars).
pub fn regions(score: &Score, slices: &[Slice], bars: std::ops::Range<usize>) -> Vec<Region> {
    regions_in(&Bars::of(score), slices, bars)
}

/// [`regions`], with the bars already worked out.
pub fn regions_in(info: &Bars, slices: &[Slice], bars: std::ops::Range<usize>) -> Vec<Region> {
    let n = bars.len();
    if n == 0 {
        return Vec::new();
    }
    let mut per_bar = vec![[0.0; 12]; n];
    for s in slices {
        if let Some(w) = s
            .measure
            .checked_sub(bars.start)
            .and_then(|i| per_bar.get_mut(i))
        {
            let one = weights([s]);
            for i in 0..12 {
                w[i] += one[i];
            }
        }
    }
    let local: Vec<[f64; 24]> = (0..n)
        .map(|i| {
            let mut w = per_bar[i];
            for j in [i.wrapping_sub(1), i + 1] {
                if let Some(other) = per_bar.get(j) {
                    for k in 0..12 {
                        w[k] += NEIGHBOUR * other[k];
                    }
                }
            }
            fits(&w, info.keys[bars.start + i])
        })
        .collect();

    // Best path: total fit, less the cost of each change. The state is a key and how
    // many bars its region has run so far (counted up to MIN_REGION), and a region
    // may only end once it has run MIN_REGION bars.
    let signature = |i: usize| info.keys[bars.start + i];
    let bonus = |i: usize, k: usize| {
        if names(signature(i), key_at(k, signature(i))) {
            REGION_BONUS
        } else {
            0.0
        }
    };
    let min = MIN_REGION.min(n).max(1);
    const NONE: f64 = f64::NEG_INFINITY;
    // best[i][k][r]: the best total for bars 0..=i ending in key k, its region r+1 bars
    // long so far (r = min - 1 meaning at least min).
    let mut best = vec![vec![[NONE; 24]; min]; n];
    let mut from = vec![vec![[(0usize, 0usize); 24]; min]; n];
    for k in 0..24 {
        best[0][0][k] = local[0][k] + bonus(0, k);
    }
    for i in 1..n {
        // The best region that may end at bar i - 1.
        let (top, top_k) = (0..24)
            .map(|k| (best[i - 1][min - 1][k], k))
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .expect("24 keys");
        for k in 0..24 {
            let here = local[i][k] + bonus(i, k);
            // Staying in k: the region grows by a bar.
            for r in 0..min {
                let prev = best[i - 1][r][k];
                if prev == NONE {
                    continue;
                }
                let next = (r + 1).min(min - 1);
                if prev + here > best[i][next][k] {
                    best[i][next][k] = prev + here;
                    from[i][next][k] = (k, r);
                }
            }
            // Changing to k from the best finished region in another key.
            if top != NONE && top_k != k && top - CHANGE_COST + here > best[i][0][k] {
                best[i][0][k] = top - CHANGE_COST + here;
                from[i][0][k] = (top_k, min - 1);
            }
        }
    }
    let mut path = vec![0usize; n];
    let (mut k, mut r) = (
        (0..24)
            .max_by(|a, b| best[n - 1][min - 1][*a].total_cmp(&best[n - 1][min - 1][*b]))
            .expect("24 keys"),
        min - 1,
    );
    for i in (0..n).rev() {
        path[i] = k;
        if i > 0 {
            (k, r) = from[i][r][k];
        }
    }

    let mut out: Vec<Region> = Vec::new();
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && path[j + 1] == path[i] {
            j += 1;
        }
        let mut w = [0.0; 12];
        for bar in &per_bar[i..=j] {
            for k in 0..12 {
                w[k] += bar[k];
            }
        }
        out.push(Region {
            first: bars.start + i,
            last: bars.start + j,
            key: key_at(path[i], signature(i)),
            fit: (fits(&w, signature(i))[path[i]] * 1000.0).round() / 1000.0,
        });
        i = j + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_spelled_near_the_signature() {
        let sig = |f| KeySignature::new(f, None);
        assert_eq!(Key::spelled(6, Mode::Major, 6).to_string(), "F# major");
        assert_eq!(Key::spelled(6, Mode::Major, -5).to_string(), "Gb major");
        assert_eq!(Key::spelled(1, Mode::Major, 0).to_string(), "Db major");
        assert_eq!(Key::spelled(8, Mode::Minor, 0).to_string(), "G# minor");
        assert_eq!(Key::of_signature(sig(-3)).to_string(), "Eb major");
        assert_eq!(
            Key::of_signature(KeySignature::new(1, Some(Mode::Minor))).to_string(),
            "E minor"
        );
    }

    #[test]
    fn a_scale_finds_its_key() {
        // C major scale with a long tonic triad.
        let mut w = [0.0; 12];
        for pc in [0, 2, 4, 5, 7, 9, 11] {
            w[pc] = 1.0;
        }
        for pc in [0, 4, 7] {
            w[pc] += 2.0;
        }
        let e = estimate(&w, KeySignature::new(0, None));
        assert_eq!(e[0].key.to_string(), "C major");
        assert!(e[0].matches_signature);
        // A minor's tonic triad with its leading tone.
        let mut w = [0.0; 12];
        for pc in [9, 11, 0, 2, 4, 5, 8] {
            w[pc] = 1.0;
        }
        for pc in [9, 0, 4] {
            w[pc] += 2.0;
        }
        assert_eq!(
            estimate(&w, KeySignature::new(0, None))[0].key.to_string(),
            "A minor"
        );
        assert!(estimate(&[0.0; 12], KeySignature::new(0, None)).is_empty());
    }

    /// Weights from (pitch class, quarters) pairs.
    fn quarters(notes: &[(usize, f64)]) -> [f64; 12] {
        let mut w = [0.0; 12];
        for (pc, q) in notes {
            w[*pc] += q / 4.0;
        }
        w
    }

    #[test]
    fn a_bare_melody_keeps_its_written_key() {
        // B D G F# | E C A:2 | G B D C | B:4, in G major: B minor fits the profile
        // better, but the C naturals are plain in the signature and not B minor's.
        let g = quarters(&[
            (11, 1.0),
            (2, 1.0),
            (7, 1.0),
            (6, 1.0),
            (4, 1.0),
            (0, 1.0),
            (9, 2.0),
            (7, 1.0),
            (11, 1.0),
            (2, 1.0),
            (0, 1.0),
            (11, 4.0),
        ]);
        let e = estimate(&g, KeySignature::new(1, None));
        assert_eq!(e[0].key.to_string(), "G major", "{e:?}");
        // A C A | G:2 F | E G Bb | A:3, in F major, against A minor.
        let f = quarters(&[
            (9, 1.0),
            (0, 1.0),
            (9, 1.0),
            (7, 2.0),
            (5, 1.0),
            (4, 1.0),
            (7, 1.0),
            (10, 1.0),
            (9, 3.0),
        ]);
        let e = estimate(&f, KeySignature::new(-1, None));
        assert_eq!(e[0].key.to_string(), "F major", "{e:?}");
        assert!(
            e[0].fit > e[1].fit + SIGNATURE_BONUS,
            "not a near tie: {e:?}"
        );
    }

    #[test]
    fn written_accidentals_cost_the_key_nothing() {
        // C major with an applied chord's C#: no penalty, so the plain fit stands.
        let mut w = [0.0; 12];
        for pc in [0, 2, 4, 5, 7, 9, 11] {
            w[pc] = 1.0;
        }
        for pc in [0, 4, 7] {
            w[pc] += 2.0;
        }
        w[1] = 0.5;
        let sig = KeySignature::new(0, None);
        let f = fits(&w, sig);
        assert_eq!(f[0], correlation(&w, &MAJOR_PROFILE));
        // E minor ending on E major: the G# is written, so E minor keeps its fit.
        assert_eq!(
            foreign(&[1.0; 12], 4, true, KeySignature::new(1, None)),
            0.0
        );
    }
}
