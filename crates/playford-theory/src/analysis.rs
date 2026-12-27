//! Everything the engine works out about some bars, in one value: the key and key
//! regions, the chord at each change, the slices underneath, and what the checks
//! found. It serializes as JSON for tools and models, and [`Analysis::text`] says it
//! for people.

use std::fmt::Write;
use std::ops::Range;

use playford_core::{
    Command, EventId, Fraction, HARMONY_GRID, Harmony, HarmonySpanSpec, KeyName, MeasureId,
    MeasureRef, NoteId, Score, TimeRef, beat_text, symbol_problem,
};
use serde::Serialize;

use crate::check::{self, Context, Issue, Rule, Rules, Severity};
use crate::chord::{Reading, identify};
use crate::key::{self, Key, KeyEstimate, Region};
use crate::name::PitchName;
use crate::slice::{self, Bars, Slice, Sounding};

/// What to analyze, and how.
#[derive(Clone, Debug)]
pub struct Options {
    /// Bar indices; all bars when absent.
    pub bars: Option<Range<usize>>,
    pub rules: Rules,
    /// Most chord readings kept for each slice.
    pub readings: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            bars: None,
            rules: Rules::default(),
            readings: 3,
        }
    }
}

/// A point in the score, as people and commands name it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Place {
    pub measure: MeasureId,
    /// The bar number shown to people (a pickup is bar 0).
    pub bar: i64,
    /// The beat, as commands take it: "1", "2 1/2".
    pub beat: String,
}

impl Place {
    fn new(score: &Score, bars: &Bars, measure: usize, offset: Fraction) -> Place {
        Place {
            measure: score.measure_id_at(measure).unwrap_or(MeasureId(0)),
            bar: score.measure_number(measure),
            beat: beat_text(bars.times[measure], offset),
        }
    }

    fn words(&self) -> String {
        format!("bar {} beat {}", self.bar, self.beat)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SliceReport {
    pub at: Place,
    /// In whole notes from the start of the score.
    pub start: Fraction,
    pub duration: Fraction,
    pub notes: Vec<Sounding>,
    pub names: Vec<PitchName>,
    pub bass: PitchName,
    /// Best first.
    pub readings: Vec<Reading>,
}

/// A run of slices with the same best reading.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChordSpan {
    pub at: Place,
    pub duration: Fraction,
    pub symbol: String,
    /// In the key of its region.
    pub roman: Option<String>,
    pub key: Option<Key>,
    /// The next-best readings at its start.
    pub alternatives: Vec<String>,
    /// The slices it covers, by index into `slices`.
    pub slices: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RegionReport {
    pub first_bar: i64,
    pub last_bar: i64,
    pub key: Key,
    pub fit: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct IssueReport {
    pub rule: Rule,
    pub severity: Severity,
    pub at: Place,
    pub message: String,
    pub events: Vec<EventId>,
    pub notes: Vec<NoteId>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Analysis {
    /// First and last bar numbers analyzed.
    pub bars: (i64, i64),
    /// The key the signature at the first bar names.
    pub signature: Key,
    /// The best few keys for the whole passage.
    pub key: Vec<KeyEstimate>,
    pub regions: Vec<RegionReport>,
    pub chords: Vec<ChordSpan>,
    pub issues: Vec<IssueReport>,
    pub slices: Vec<SliceReport>,
    /// The bar indices analyzed.
    #[serde(skip)]
    range: Range<usize>,
}

/// Analyzes a score, or some of its bars.
pub fn analyze(score: &Score, opts: &Options) -> Analysis {
    let count = score.measure_count();
    let bars = opts.bars.clone().unwrap_or(0..count);
    let bars = bars.start.min(count)..bars.end.min(count);
    let info = Bars::of(score);
    let slices = slice::slices_in(score, &info, bars.clone());
    let signature_at = if count == 0 {
        playford_core::DEFAULT_KEY
    } else {
        info.keys[bars.start.min(count - 1)]
    };

    let readings: Vec<Vec<Reading>> = slices
        .iter()
        .map(|s| identify(&s.names(), PitchName::of(s.bass().pitch), opts.readings))
        .collect();
    let regions = tonicizations(
        &info,
        &slices,
        &readings,
        key::regions_in(&info, &slices, bars.clone()),
    );
    let region_key = |measure: usize| {
        regions
            .iter()
            .find(|r| (r.first..=r.last).contains(&measure))
            .map(|r| r.key)
    };
    let best: Vec<Option<Reading>> = readings.iter().map(|r| r.first().cloned()).collect();
    let keys: Vec<Option<Key>> = slices.iter().map(|s| region_key(s.measure)).collect();
    let issues = check::check(
        score,
        &slices,
        &Context {
            readings: &best,
            keys: &keys,
        },
        &opts.rules,
    );

    let mut estimate = key::estimate(&key::weights(&slices), signature_at);
    estimate.truncate(3);

    Analysis {
        bars: (
            score.measure_number(bars.start),
            score.measure_number(bars.end.saturating_sub(1).max(bars.start)),
        ),
        signature: Key::of_signature(signature_at),
        key: estimate,
        regions: regions
            .iter()
            .map(|r| RegionReport {
                first_bar: score.measure_number(r.first),
                last_bar: score.measure_number(r.last),
                key: r.key,
                fit: r.fit,
            })
            .collect(),
        chords: spans(score, &info, &slices, &readings, &keys),
        issues: issues
            .into_iter()
            .map(|i| report(score, &info, i))
            .collect(),
        slices: slices
            .iter()
            .zip(readings)
            .map(|(s, readings)| SliceReport {
                at: Place::new(score, &info, s.measure, s.offset),
                start: s.start,
                duration: s.duration(),
                names: s.names(),
                bass: PitchName::of(s.bass().pitch),
                notes: s.notes.clone(),
                readings,
            })
            .collect(),
        range: bars,
    }
}

/// The most bars a tonicization may last: a region no longer than this, with no key
/// signature of its own, whose chords all belong to the key around it (diatonic, or
/// applied chords leading to diatonic ones), is part of that key.
pub const TONICIZATION_BARS: usize = 2;

fn tonicizations(
    info: &Bars,
    slices: &[Slice],
    readings: &[Vec<Reading>],
    mut regions: Vec<Region>,
) -> Vec<Region> {
    let mut i = 0;
    while i < regions.len() {
        let r = regions[i];
        let around = if i > 0 {
            Some(regions[i - 1].key)
        } else {
            regions.get(1).map(|n| n.key)
        };
        let own_signature = r.first > 0 && info.keys[r.first] != info.keys[r.first - 1];
        let short = r.last - r.first < TONICIZATION_BARS;
        let fits = around.is_some_and(|k| {
            let chords: Vec<&Reading> = slices
                .iter()
                .zip(readings)
                .filter(|(s, _)| (r.first..=r.last).contains(&s.measure))
                .filter_map(|(_, rs)| rs.first())
                .collect();
            // The chord after the region, which the last may lead to.
            let after = slices
                .iter()
                .zip(readings)
                .find(|(s, _)| s.measure > r.last)
                .and_then(|(_, rs)| rs.first());
            !chords.is_empty()
                && chords.iter().enumerate().all(|(j, c)| {
                    crate::chord::diatonic(c, k)
                        || chords
                            .get(j + 1..)
                            .and_then(|rest| rest.iter().find(|n| n.symbol != c.symbol))
                            .copied()
                            .or(after)
                            .is_some_and(|n| crate::chord::applied(c, n, k).is_some())
                })
        });
        if let (Some(k), true, false, true) = (around, short, own_signature, fits) {
            regions[i].key = k;
            // Join it to its neighbours in the same key.
            if i > 0 && regions[i - 1].key == k {
                regions[i - 1].last = regions[i].last;
                regions.remove(i);
                i -= 1;
            }
            if regions.get(i + 1).is_some_and(|n| n.key == k) {
                regions[i].last = regions[i + 1].last;
                regions.remove(i + 1);
            }
            let r = regions[i];
            regions[i].fit = key::fit_in(info, slices, r.first..r.last + 1, k);
        }
        i += 1;
    }
    regions
}

fn report(score: &Score, bars: &Bars, i: Issue) -> IssueReport {
    IssueReport {
        rule: i.rule,
        severity: i.severity,
        at: Place::new(score, bars, i.measure, i.offset),
        message: i.message,
        events: i.events,
        notes: i.notes,
    }
}

fn spans(
    score: &Score,
    bars: &Bars,
    slices: &[Slice],
    readings: &[Vec<Reading>],
    keys: &[Option<Key>],
) -> Vec<ChordSpan> {
    let mut out: Vec<ChordSpan> = Vec::new();
    for (i, s) in slices.iter().enumerate() {
        let Some(best) = readings[i].first() else {
            continue;
        };
        if let Some(last) = out.last_mut()
            && last.slices.end == i
            && last.symbol == best.symbol
            && slices[i - 1].end == s.start
        {
            last.slices.end = i + 1;
            last.duration += s.duration();
            continue;
        }
        out.push(ChordSpan {
            at: Place::new(score, bars, s.measure, s.offset),
            duration: s.duration(),
            symbol: best.symbol.clone(),
            roman: keys[i].map(|k| best.roman(k)),
            key: keys[i],
            alternatives: readings[i][1..].iter().map(|r| r.symbol.clone()).collect(),
            slices: i..i + 1,
        });
    }
    // Applied chords, read from the chord each leads to when it follows at once.
    for j in 1..out.len() {
        let (a, b) = (&out[j - 1], &out[j]);
        if a.slices.end != b.slices.start
            || slices[a.slices.end - 1].end != slices[b.slices.start].start
        {
            continue;
        }
        let (Some(x), Some(y), Some(k)) = (
            readings[a.slices.start].first(),
            readings[b.slices.start].first(),
            a.key,
        ) else {
            continue;
        };
        if b.key == Some(k)
            && let Some(r) = crate::chord::applied(x, y, k)
        {
            out[j - 1].roman = Some(r);
        }
    }
    out
}

impl Analysis {
    /// The chords as harmony spans: a `replace_harmony` over the bars analyzed, so
    /// applying it replaces whatever harmony those bars had. Each span has its symbol,
    /// its Roman numeral and key when there is one, and the notes it explains (those
    /// its reading does not call extra). Points between those of the harmony grid,
    /// which only unusual tuplets make, are moved to the nearest grid point, and a
    /// span that comes to nothing is left out. A span already in the score with the
    /// same times and symbol is kept, with its ID and everything written on it; the
    /// analysis only fills in a Roman numeral and notes it lacks. `None` when no bars
    /// were analyzed.
    pub fn harmony_command(&self, score: &Score) -> Option<Command> {
        let bars = Bars::of(score);
        let count = score.measure_count();
        let range = self.range.start.min(count)..self.range.end.min(count);
        if range.is_empty() {
            return None;
        }
        // A time as a bar index and an offset on the grid, the start of the next bar
        // rather than the end of one; the end of the score is (count, 0).
        let point = |t: Fraction| -> (usize, Fraction) {
            let i = bars.starts.partition_point(|s| *s <= t).saturating_sub(1);
            if i >= count {
                return (count, Fraction::ZERO);
            }
            let grid = Fraction::from_int(HARMONY_GRID);
            let ticks = ((t - bars.starts[i]) * grid + Fraction::new(1, 2)).floor();
            let offset = Fraction::new(ticks, HARMONY_GRID);
            if offset >= score.measure_length(i) {
                (i + 1, Fraction::ZERO)
            } else {
                (i, offset)
            }
        };
        let time_ref = |(i, offset): (usize, Fraction)| match score.measure_id_at(i) {
            Some(id) => TimeRef {
                measure: MeasureRef::Id { id },
                beat: Some(beat_text(bars.times[i], offset)),
            },
            None => TimeRef {
                measure: MeasureRef::Number {
                    number: score.measure_number(count - 1) + 1,
                },
                beat: None,
            },
        };
        let existing: Vec<_> = score
            .harmony_spans()
            .into_iter()
            .filter_map(|(id, h)| {
                let s = score.measure_index(h.start.measure)?;
                let e = score.measure_index(h.end.measure)?;
                let end = if h.end.offset >= score.measure_length(e) {
                    (e + 1, Fraction::ZERO)
                } else {
                    (e, h.end.offset)
                };
                Some(((s, h.start.offset), end, id, h.harmony.clone()))
            })
            .collect();
        let mut spans = Vec::new();
        for c in &self.chords {
            let covered = &self.slices[c.slices.clone()];
            let (Some(first), Some(last)) = (covered.first(), covered.last()) else {
                continue;
            };
            let (from, to) = (point(first.start), point(last.start + last.duration));
            if from >= to || symbol_problem("chord symbol", &c.symbol).is_some() {
                continue;
            }
            let mut notes: Vec<NoteId> = Vec::new();
            for slice in covered {
                let extra = slice.readings.first().map_or(&[][..], |r| &r.extra[..]);
                for n in &slice.notes {
                    if !extra.contains(&PitchName::of(n.pitch)) && !notes.contains(&n.note) {
                        notes.push(n.note);
                    }
                }
            }
            let roman = c
                .roman
                .clone()
                .filter(|r| symbol_problem("Roman numeral", r).is_none());
            let key = c.key.filter(|_| roman.is_some()).and_then(|k| {
                (-2..=2).contains(&k.tonic.alter).then_some(KeyName {
                    step: k.tonic.step,
                    alter: k.tonic.alter,
                    mode: k.mode,
                })
            });
            let roman = roman.filter(|_| key.is_some());
            let kept = existing
                .iter()
                .find(|(s, e, _, h)| *s == from && *e == to && h.symbol == c.symbol);
            let (id, harmony) = match kept {
                Some((_, _, id, h)) => {
                    let mut h = h.clone();
                    if h.roman.is_none() {
                        (h.roman, h.key) = (roman, key);
                    }
                    if h.notes.is_empty() {
                        h.notes = notes;
                    }
                    (Some(*id), h)
                }
                None => (
                    None,
                    Harmony {
                        symbol: c.symbol.clone(),
                        roman,
                        key,
                        notes,
                        ..Default::default()
                    },
                ),
            };
            spans.push(HarmonySpanSpec {
                id,
                from: time_ref(from),
                to: time_ref(to),
                harmony,
            });
        }
        Some(Command::ReplaceHarmony {
            from: MeasureRef::Id {
                id: score.measure_id_at(range.start)?,
            },
            count: range.len() as u32,
            spans,
        })
    }

    /// The analysis in words and short lines, for reading aloud or in a terminal.
    /// With `slices`, every slice is listed too.
    pub fn text(&self, slices: bool) -> String {
        let mut s = String::new();
        let bars = if self.bars.0 == self.bars.1 {
            format!("bar {}", self.bars.0)
        } else {
            format!("bars {}–{}", self.bars.0, self.bars.1)
        };
        let _ = writeln!(s, "Analysis of {bars}.");
        match self.key.split_first() {
            None => {
                let _ = writeln!(s, "Nothing sounds, so there is no key or chord to find.");
                return s;
            }
            Some((best, others)) => {
                let sig = if best.matches_signature {
                    ", which matches the key signature"
                } else {
                    ""
                };
                let _ = write!(s, "Key: {} (fit {:.2}{sig}).", best.key, best.fit);
                let closer: Vec<String> = others
                    .iter()
                    .filter(|e| e.fit > best.fit)
                    .map(|e| format!("{} ({:.2})", e.key, e.fit))
                    .collect();
                if best.matches_signature && !closer.is_empty() {
                    let _ = write!(
                        s,
                        " The signature breaks a near tie with {}.",
                        closer.join(" and ")
                    );
                }
                let others: Vec<_> = others
                    .iter()
                    .filter(|e| !(best.matches_signature && e.fit > best.fit))
                    .collect();
                if !others.is_empty() {
                    let others: Vec<String> = others
                        .iter()
                        .map(|e| format!("{} ({:.2})", e.key, e.fit))
                        .collect();
                    let _ = write!(s, " Next: {}.", others.join(", "));
                }
                let _ = writeln!(s);
            }
        }
        if self.regions.len() > 1 {
            let parts: Vec<String> = self
                .regions
                .iter()
                .map(|r| {
                    if r.first_bar == r.last_bar {
                        format!("bar {} {}", r.first_bar, r.key)
                    } else {
                        format!("bars {}–{} {}", r.first_bar, r.last_bar, r.key)
                    }
                })
                .collect();
            let _ = writeln!(s, "Key regions: {}.", parts.join("; "));
        }
        let _ = writeln!(s, "\nChords ({}):", self.chords.len());
        for c in &self.chords {
            let roman = c.roman.as_deref().unwrap_or("");
            let mut line = format!("  {:<16} {:<10} {:<8}", c.at.words(), c.symbol, roman);
            if !c.alternatives.is_empty() {
                line.push_str(&format!(" or {}", c.alternatives.join(", ")));
            }
            let _ = writeln!(s, "{}", line.trim_end());
        }
        if self.issues.is_empty() {
            let _ = writeln!(s, "\nChecks: nothing found.");
        } else {
            let _ = writeln!(s, "\nChecks ({}):", self.issues.len());
            for i in &self.issues {
                let severity = match i.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                    Severity::Info => "note",
                };
                let ids: Vec<String> = i.events.iter().map(|e| e.to_string()).collect();
                let _ = writeln!(
                    s,
                    "  {}: {severity} [{}] {} ({})",
                    i.at.words(),
                    i.rule.id(),
                    i.message,
                    ids.join(" ")
                );
            }
        }
        if slices {
            let _ = writeln!(s, "\nSlices ({}):", self.slices.len());
            for sl in &self.slices {
                let pitches: Vec<String> = sl
                    .notes
                    .iter()
                    .map(|n| {
                        let held = if n.attacked { "" } else { " (held)" };
                        format!("{}{held}", n.pitch)
                    })
                    .collect();
                let reading = sl.readings.first().map_or("-", |r| r.symbol.as_str());
                let _ = writeln!(
                    s,
                    "  {:<16} {:<8} {:<10} {}",
                    sl.at.words(),
                    sl.duration.to_string(),
                    reading,
                    pitches.join(" ")
                );
            }
        }
        s
    }
}
