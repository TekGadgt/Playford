//! Everything the engine works out about some bars, in one value: the key and key
//! regions, the chord at each change, the slices underneath, and what the checks
//! found. It serializes as JSON for tools and models, and [`Analysis::text`] says it
//! for people.

use std::fmt::Write;
use std::ops::Range;

use playford_core::{EventId, Fraction, MeasureId, NoteId, Score, beat_text};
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
            rules: Rules::all(),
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

    let regions: Vec<Region> = key::regions_in(&info, &slices, bars.clone());
    let region_key = |measure: usize| {
        regions
            .iter()
            .find(|r| (r.first..=r.last).contains(&measure))
            .map(|r| r.key)
    };
    let readings: Vec<Vec<Reading>> = slices
        .iter()
        .map(|s| identify(&s.names(), PitchName::of(s.bass().pitch), opts.readings))
        .collect();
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
    }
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
    out
}

impl Analysis {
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
