//! Music the model writes itself: voicings (DESIGN §7.2, realization "checked by the
//! deterministic voice-leading rules") and suggested bars (§7.4). The model answers
//! with PTF music lines for the staves being written, and Playford turns them into
//! notes, keeping them to those staves and bars.
//!
//! Over bars that exist, the staves are cleared first, so a staff or voice the model
//! leaves out rests, and then the model's lines are applied as a chunk; new bars are
//! added by the chunk itself. The lines carry no IDs: they are new music. Everything
//! else the chunk needs (part lines with their IDs, global lines) is written by
//! Playford around them, so the model writes only music.

use std::fmt::Write as _;
use std::ops::Range;

use playford_core::{Document, PartId, Score, Transaction};
use playford_io::ptf::{self, IdMode, PtfError, WriteOptions};

/// A part being written, as the model names it.
pub(crate) struct Alias {
    pub alias: String,
    pub part: PartId,
    pub name: String,
    pub staves: usize,
}

/// What Playford writes around the model's music.
pub(crate) struct Sheet {
    /// Part lines and global lines for the bars, with IDs.
    header: String,
    header_lines: usize,
    pub aliases: Vec<Alias>,
    /// Over bars that exist, a chunk that clears every voice of the staves being
    /// written; `None` when the bars are new.
    clear: Option<String>,
    /// How many bars the music adds.
    added: usize,
    /// The bars written, as numbered once the music is in.
    first: i64,
    last: i64,
}

/// The `ptf` and `part` lines (and with `global`, the global lines) of the parts in
/// some bars, with IDs, and the parts' aliases.
fn header_of(
    score: &Score,
    parts: &[PartId],
    range: &Range<usize>,
    global: bool,
) -> (String, Vec<Alias>) {
    let text = ptf::write(
        score,
        &WriteOptions {
            ids: IdMode::Edit,
            parts: Some(parts.to_vec()),
            measures: Some(range.clone()),
            ..WriteOptions::default()
        },
    );
    let mut header = String::new();
    let mut aliases = Vec::new();
    for line in text.lines() {
        let word = line.split_whitespace().next().unwrap_or("");
        if !(matches!(word, "ptf" | "part") || (global && word == "global")) {
            continue;
        }
        header.push_str(line);
        header.push('\n');
        if word == "part" {
            let mut w = line.split_whitespace();
            let alias = w.nth(1).unwrap_or("").to_string();
            let name = line.split('"').nth(1).unwrap_or("").to_string();
            if let Some(p) = score
                .parts()
                .find(|p| p.name == name && parts.contains(&p.id))
            {
                aliases.push(Alias {
                    alias,
                    part: p.id,
                    name,
                    staves: p.staves.len(),
                });
            }
        }
    }
    (header, aliases)
}

impl Sheet {
    /// For writing the parts' music over bars that exist.
    pub(crate) fn new(score: &Score, parts: &[PartId], range: &Range<usize>) -> Sheet {
        let (header, aliases) = header_of(score, parts, range, true);
        let (first, last) = (
            score.measure_number(range.start),
            score.measure_number(range.end - 1),
        );
        let mut clear = header.clone();
        for a in &aliases {
            for staff in 1..=a.staves {
                let _ = writeln!(
                    clear,
                    "{}.{staff} {first}-{last}: |{}",
                    a.alias,
                    " R |".repeat(range.len())
                );
                for voice in 2..=4 {
                    let _ = writeln!(
                        clear,
                        "{}.{staff}/v{voice} {first}-{last}: |{}",
                        a.alias,
                        " |".repeat(range.len())
                    );
                }
            }
        }
        Sheet {
            header_lines: header.lines().count(),
            header,
            aliases,
            clear: Some(clear),
            added: 0,
            first,
            last,
        }
    }

    /// For writing `count` new bars after the bar at index `after`, which the music
    /// adds; the other parts rest in them.
    pub(crate) fn adding(score: &Score, parts: &[PartId], after: usize, count: usize) -> Sheet {
        let (mut header, aliases) = header_of(score, parts, &(after..after + 1), false);
        let first = score.measure_number(after) + 1;
        let last = first + count as i64 - 1;
        // Past the end, bars simply follow on; before other bars they are new.
        let cell = if after + 1 == score.measure_count() {
            " |"
        } else {
            " new |"
        };
        let _ = writeln!(header, "global {first}-{last}: |{}", cell.repeat(count));
        Sheet {
            header_lines: header.lines().count(),
            header,
            aliases,
            clear: None,
            added: count,
            first,
            last,
        }
    }

    /// The music lines the model must write, as an example: "pno.1 1-4:".
    pub(crate) fn line_heads(&self) -> Vec<String> {
        let mut out = Vec::new();
        for a in &self.aliases {
            for staff in 1..=a.staves {
                let head = if a.staves == 1 {
                    a.alias.clone()
                } else {
                    format!("{}.{staff}", a.alias)
                };
                out.push(format!("{head} {}-{}:", self.first, self.last));
            }
        }
        out
    }

    /// The model's music as a transaction, or what is wrong with it.
    pub(crate) fn music(&self, score: &Score, music: &str) -> Result<Transaction, String> {
        let mut problems = Vec::new();
        let mut lines = String::new();
        for (n, line) in music.lines().enumerate() {
            let t = line.trim();
            if t.is_empty() {
                lines.push('\n');
                continue;
            }
            if let Some(p) = self.head_problem(t) {
                problems.push(format!("music line {}: {p}", n + 1));
            }
            // IDs name music already in the score: an event ID would move it here
            // from another part, a slur or tie ID reach into it.
            if t.contains('@') || t.contains("(sp") || t.contains(")sp") || t.contains("~n") {
                problems.push(format!(
                    "music line {}: write new music without IDs (no @, slur IDs or tie targets)",
                    n + 1
                ));
            }
            lines.push_str(line);
            lines.push('\n');
        }
        if music.trim().is_empty() {
            problems.push("music is empty; write the notes of the parts being voiced".into());
        }
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        let fail = |e: Vec<PtfError>| -> String {
            e.iter()
                .map(|e| self.place(e))
                .collect::<Vec<_>>()
                .join("; ")
        };
        let mut scratch = Document::scratch(score, 0);
        let mut commands = Vec::new();
        if let Some(clear) = &self.clear {
            let clear = ptf::chunk(score, clear)
                .map_err(|e| format!("Playford could not clear the staves: {}", fail(e)))?;
            scratch
                .apply(&clear.transaction)
                .map_err(|e| format!("Playford could not clear the staves: {}", e.message))?;
            commands = clear.transaction.commands;
        }
        let text = format!("{}{lines}", self.header);
        let written = ptf::chunk(scratch.score(), &text).map_err(fail)?;
        scratch
            .apply(&written.transaction)
            .map_err(|e| format!("the music does not fit the score: {}", e.message))?;
        if scratch.score().measure_count() != score.measure_count() + self.added {
            return Err(format!(
                "the music adds bars; write only bars {} to {}",
                self.first, self.last
            ));
        }
        // Whatever the lines said, nothing outside these staves and bars may change.
        let changed = if self.added == 0 {
            self.outside(scratch.score()) != self.outside(score)
        } else {
            // New bars: without them, the score must be as it was.
            let mut without = Document::scratch(scratch.score(), 0);
            without
                .apply(&Transaction::single(
                    playford_core::Command::RemoveMeasures {
                        from: playford_core::MeasureRef::Number { number: self.first },
                        count: self.added as u32,
                    },
                ))
                .map_err(|e| format!("the music does not fit the score: {}", e.message))?;
            everything(without.score()) != everything(score)
        };
        if changed {
            return Err(format!(
                "the music changes something outside the parts being written or outside bars {} to {}; write only those",
                self.first, self.last
            ));
        }
        commands.extend(written.transaction.commands);
        Ok(Transaction {
            label: "Write the voicing".into(),
            commands,
        })
    }

    /// Everything but the bars being written, with every ID: the other parts whole,
    /// and the written parts' bars before and after.
    fn outside(&self, score: &Score) -> String {
        let written: Vec<PartId> = self.aliases.iter().map(|a| a.part).collect();
        let others: Vec<PartId> = score
            .parts()
            .map(|p| p.id)
            .filter(|p| !written.contains(p))
            .collect();
        let count = score.measure_count();
        let start = score.measure_index_for_number(self.first).unwrap_or(0);
        let end = score
            .measure_index_for_number(self.last)
            .map_or(count, |i| i + 1);
        let write = |parts: Vec<PartId>, measures: Range<usize>| {
            if parts.is_empty() || measures.is_empty() {
                return String::new();
            }
            ptf::write(
                score,
                &WriteOptions {
                    ids: IdMode::Full,
                    parts: Some(parts),
                    measures: Some(measures),
                    ..WriteOptions::default()
                },
            )
            .lines()
            .filter(|l| !l.starts_with("next-id"))
            .collect::<Vec<_>>()
            .join("\n")
        };
        [
            write(others, 0..count),
            write(written.clone(), 0..start),
            write(written, end..count),
        ]
        .join("\n")
    }

    /// The parts in words for a prompt: "`pno` is Piano (2 staves, comfortable range
    /// A0–C8 sounding)", joined with semicolons.
    pub(crate) fn part_words(&self, score: &Score) -> String {
        self.aliases
            .iter()
            .map(|a| {
                let range = playford_theory::instrument::of(score, a.part)
                    .map(|r| {
                        format!(
                            ", comfortable range {}–{} sounding",
                            midi_name(r.comfortable.0),
                            midi_name(r.comfortable.1)
                        )
                    })
                    .unwrap_or_default();
                let staves = if a.staves == 1 {
                    "one staff".to_string()
                } else {
                    format!("{} staves", a.staves)
                };
                format!("`{}` is {} ({staves}{range})", a.alias, a.name)
            })
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The bars written, as numbered once the music is in.
    pub(crate) fn bars(&self) -> (i64, i64) {
        (self.first, self.last)
    }

    /// What is wrong with a music line's head, if anything: it must name a part being
    /// written and stay in the bars.
    fn head_problem(&self, line: &str) -> Option<String> {
        let Some((head, _)) = line.split_once(':') else {
            return Some(
                "a music line starts with its staff and bars, then a colon: \"pno.1 1-4: | ... |\""
                    .into(),
            );
        };
        let first = head.split_whitespace().next().unwrap_or("");
        if matches!(
            first,
            "ptf"
                | "title"
                | "composer"
                | "next-id"
                | "paper"
                | "part"
                | "global"
                | "harmony"
                | "groups"
        ) {
            return Some(format!(
                "music holds only music lines, not {first} lines; Playford writes the part and global lines around them"
            ));
        }
        let mut words = head.split_whitespace();
        let (Some(staff), Some(bars), None) = (words.next(), words.next(), words.next()) else {
            return Some(format!(
                "{:?} is not a music line's head; music holds only music lines, such as {:?}",
                head.trim(),
                self.line_heads().first().cloned().unwrap_or_default()
            ));
        };
        let alias = staff.split(['.', '/']).next().unwrap_or("");
        if !self.aliases.iter().any(|a| a.alias == alias) {
            let names: Vec<String> = self
                .aliases
                .iter()
                .map(|a| format!("{} ({})", a.alias, a.name))
                .collect();
            return Some(format!(
                "{alias:?} is not one of the parts being voiced; write only {}",
                names.join(", ")
            ));
        }
        let (a, b) = match bars.split_once('-') {
            Some((a, b)) => (a.parse::<i64>().ok(), b.parse::<i64>().ok()),
            None => (bars.parse().ok(), bars.parse().ok()),
        };
        match (a, b) {
            (Some(a), Some(b)) if a >= self.first && b <= self.last => None,
            (Some(_), Some(_)) => Some(format!(
                "bars {bars} reach outside bars {} to {}",
                self.first, self.last
            )),
            _ => Some(format!("{bars:?} is not a bar range such as 1-4")),
        }
    }

    /// An error with its line counted in the model's music, not in the chunk.
    fn place(&self, e: &PtfError) -> String {
        let mut text = match (e.line, e.column) {
            (Some(l), Some(c)) if l > self.header_lines => {
                format!(
                    "music line {}, column {c}: {}",
                    l - self.header_lines,
                    e.message
                )
            }
            (Some(l), None) if l > self.header_lines => {
                format!("music line {}: {}", l - self.header_lines, e.message)
            }
            _ => e.message.clone(),
        };
        if let Some(h) = &e.hint {
            let _ = write!(text, " ({h})");
        }
        text
    }
}

/// A MIDI key as a pitch name: 60 is C4.
fn midi_name(m: i32) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
    ];
    format!(
        "{}{}",
        NAMES[m.rem_euclid(12) as usize],
        m.div_euclid(12) - 1
    )
}

/// The whole score with every ID, but for the ID counter.
fn everything(score: &Score) -> String {
    ptf::write(
        score,
        &WriteOptions {
            ids: IdMode::Full,
            ..WriteOptions::default()
        },
    )
    .lines()
    .filter(|l| !l.starts_with("next-id"))
    .collect::<Vec<_>>()
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUO: &str = "ptf 1\npart vln \"Violin\"\npart pno \"Piano\" clefs treble bass\n\
                       global 1-2: | time 4/4 key C major | |\n\
                       vln 1-2: | E5:1 | D5:1 |\n";

    #[test]
    fn music_with_ids_is_refused_and_nothing_else_may_change() {
        let doc = playford_io::ptf::load(DUO).unwrap();
        let s = doc.score();
        let piano = s.parts().nth(1).unwrap().id;
        let sheet = Sheet::new(s, &[piano], &(0..1));
        let ok = sheet.music(s, "piano.1 1: | C4:1 |\npiano.2 1: | C3:1 |");
        assert!(ok.is_ok(), "{ok:?}");
        // The violin's E5, moved into the piano by its ID.
        let violin = s.parts().next().unwrap().staves[0];
        let m = s.measure_id_at(0).unwrap();
        let e = s.voice(violin, m, 1).unwrap()[0];
        let moved = sheet.music(s, &format!("piano.1 1: | E5:1@e{} |", e.raw()));
        assert!(moved.unwrap_err().contains("without IDs"));
        for bad in ["piano.1 1: | C4:1~n3 |", "piano.1 1: | C4:1(sp4 |"] {
            assert!(
                sheet.music(s, bad).unwrap_err().contains("without IDs"),
                "{bad}"
            );
        }
        // Bar 2 of the piano and the violin are outside.
        let mut after = Document::scratch(s, 0);
        after
            .apply(&Transaction::single(playford_core::Command::DeleteEvent {
                event: playford_core::EventRef::Event { event: e },
            }))
            .unwrap();
        assert_ne!(sheet.outside(after.score()), sheet.outside(s));
        assert_eq!(sheet.outside(s), sheet.outside(&s.clone()));
    }
}
