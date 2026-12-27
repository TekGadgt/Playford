//! Writing MusicXML 4.0 `score-partwise`.

use std::collections::{HashMap, HashSet};
use std::fmt;

use playford_core::{
    BaseValue, Clef, Event, EventId, Fraction, KeySignature, MeasureKind, Mode, NoteId, NoteValue,
    Part, Score, SpelledPitch, StaffId, Step, Tempo, TimeSignature, Transposition, TupletId,
};

/// Largest `divisions` (ticks per quarter note) written. Programs store durations as
/// 32-bit integers, so very fine timing (from many different tuplet ratios) is refused
/// rather than written in a form they would get wrong.
const MAX_DIVISIONS: i64 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportError(pub String);

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ExportError {}

/// The score as a MusicXML 4.0 document.
pub fn export(score: &Score) -> Result<String, ExportError> {
    if score.part_count() == 0 {
        return Err(ExportError(
            "MusicXML needs at least one part; the score has none".into(),
        ));
    }
    if score.measure_count() == 0 {
        return Err(ExportError(
            "MusicXML needs at least one bar; the score has none".into(),
        ));
    }
    let shapes = score.measure_shapes();
    let harmony = super::harmony::marks(score);
    let divisions = divisions(score, &shapes, &harmony)?;
    let mut w = Writer {
        score,
        shapes,
        divisions,
        out: String::new(),
        depth: 0,
        slurs: slur_numbers(score),
        harmony,
    };
    w.document();
    Ok(w.out)
}

/// Ticks per quarter note: the least that makes every duration a whole number.
fn divisions(
    score: &Score,
    shapes: &[(TimeSignature, Fraction)],
    harmony: &[Vec<(Fraction, super::harmony::Mark)>],
) -> Result<i64, ExportError> {
    let too_fine = || {
        ExportError(format!(
            "the score's tuplets need finer timing than MusicXML programs handle \
             (more than {MAX_DIVISIONS} divisions per quarter note)"
        ))
    };
    let mut seen = HashSet::new();
    let mut div: i64 = 1;
    let mut add = |len: Fraction| -> Result<(), ExportError> {
        let quarters = len * Fraction::from_int(4);
        let d = quarters.denom();
        if seen.insert(d) {
            div = lcm(div, d)
                .filter(|&v| v <= MAX_DIVISIONS)
                .ok_or_else(too_fine)?;
        }
        Ok(())
    };
    for (_, len) in shapes {
        add(*len)?;
    }
    for (o, _) in harmony.iter().flatten() {
        add(*o)?;
    }
    for staff in score.staves() {
        for i in 0..score.measure_count() {
            let mid = score.measure_id_at(i).expect("index in range");
            let Some(sm) = score.staff_measure(staff.id, mid) else {
                continue;
            };
            for events in sm.voices.values() {
                for e in events {
                    if let Some(ev) = score.event(*e) {
                        add(score.event_duration(ev))?;
                    }
                }
            }
        }
    }
    Ok(div)
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

fn lcm(a: i64, b: i64) -> Option<i64> {
    (a / gcd(a, b)).checked_mul(b)
}

struct Writer<'a> {
    score: &'a Score,
    shapes: Vec<(TimeSignature, Fraction)>,
    divisions: i64,
    out: String,
    depth: usize,
    /// Slur marks on each event (`None`: its first note) or chord note.
    slurs: SlurMarks,
    /// Chord symbols to write above the top part, by measure.
    harmony: Vec<Vec<(Fraction, super::harmony::Mark)>>,
}

/// For each event (`None`) or chord note: its slur marks, as `start` or `stop` and a number.
type SlurMarks = HashMap<(EventId, Option<NoteId>), Vec<(&'static str, u8)>>;

/// MusicXML slurs are matched by number (1 to 16), so slurs of a part that overlap in
/// time get different numbers. A slur ending where another starts overlaps it. Slurs
/// past 16 at once are left out.
fn slur_numbers(score: &Score) -> SlurMarks {
    let mut by_part: HashMap<playford_core::PartId, Vec<_>> = HashMap::new();
    for sl in score.slurs() {
        let (Some(a), Some(b), Some(loc)) = (
            score.event_time(sl.start.event),
            score.event_time(sl.end.event),
            score.event_loc(sl.start.event),
        ) else {
            continue;
        };
        let part = score.staff(loc.staff).expect("staff exists").part;
        by_part.entry(part).or_default().push((a, b, sl.id, *sl));
    }
    let mut out = SlurMarks::new();
    for slurs in by_part.values_mut() {
        slurs.sort_by_key(|(a, b, id, _)| (*a, *b, *id));
        // The end time each number is busy until.
        let mut busy: Vec<Option<(usize, Fraction)>> = vec![None; 16];
        for (a, b, _, sl) in slurs.iter() {
            let Some(k) = busy.iter().position(|end| end.is_none_or(|e| e < *a)) else {
                continue;
            };
            busy[k] = Some(*b);
            let number = k as u8 + 1;
            out.entry((sl.start.event, sl.start.note))
                .or_default()
                .push(("start", number));
            out.entry((sl.end.event, sl.end.note))
                .or_default()
                .push(("stop", number));
        }
    }
    // Stops before starts on the same note.
    for marks in out.values_mut() {
        marks.sort_by_key(|(kind, n)| (*kind == "start", *n));
    }
    out
}

/// One `<note>` element's worth of decisions made before writing it.
#[derive(Default)]
struct NoteMarks {
    beams: Vec<(u8, &'static str)>,
    tuplet: Option<&'static str>,
}

impl Writer<'_> {
    // --- low-level XML -------------------------------------------------------

    fn line(&mut self, s: &str) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn open(&mut self, tag: &str) {
        self.line(&format!("<{tag}>"));
        self.depth += 1;
    }

    fn close(&mut self, name: &str) {
        self.depth -= 1;
        self.line(&format!("</{name}>"));
    }

    fn leaf(&mut self, name: &str, text: impl fmt::Display) {
        let text = escape(&text.to_string());
        self.line(&format!("<{name}>{text}</{name}>"));
    }

    /// A tempo mark as a direction: any text as words, the metronome mark, and the
    /// playback tempo in quarter notes a minute.
    fn tempo(&mut self, tempo: &Tempo) {
        self.open("direction placement=\"above\"");
        if let Some(text) = &tempo.text {
            self.open("direction-type");
            self.leaf("words", text);
            self.close("direction-type");
        }
        self.open("direction-type");
        self.open("metronome");
        self.leaf("beat-unit", tempo.beat.base.name());
        for _ in 0..tempo.beat.dots {
            self.line("<beat-unit-dot/>");
        }
        self.leaf("per-minute", tempo.per_minute);
        self.close("metronome");
        self.close("direction-type");
        let quarters = tempo.whole_notes_per_minute() * Fraction::from_int(4);
        let rounded = (quarters * Fraction::from_int(100)).floor() as f64 / 100.0;
        self.line(&format!("<sound tempo=\"{rounded}\"/>"));
        self.close("direction");
    }

    fn duration(&self, len: Fraction) -> i64 {
        let ticks = len * Fraction::from_int(4 * self.divisions);
        debug_assert!(ticks.is_integer());
        ticks.numer()
    }

    // --- document -------------------------------------------------------------

    fn document(&mut self) {
        self.out
            .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        self.out.push_str(
            "<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" \
             \"http://www.musicxml.org/dtds/partwise.dtd\">\n",
        );
        self.open("score-partwise version=\"4.0\"");
        let meta = self.score.metadata().clone();
        if let Some(title) = &meta.title {
            self.open("work");
            self.leaf("work-title", title);
            self.close("work");
        }
        self.open("identification");
        if let Some(composer) = &meta.composer {
            self.line(&format!(
                "<creator type=\"composer\">{}</creator>",
                escape(composer)
            ));
        }
        self.open("encoding");
        self.leaf("software", "Playford");
        self.close("encoding");
        self.close("identification");

        let parts: Vec<Part> = self.score.parts().cloned().collect();
        self.open("part-list");
        for (i, part) in parts.iter().enumerate() {
            let pid = part_xml_id(i);
            self.open(&format!("score-part id=\"{pid}\""));
            self.leaf("part-name", &part.name);
            if let Some(instrument) = &part.instrument {
                // The table's sound and General MIDI program, by which other programs
                // recognize the instrument and play it; only for an instrument the table
                // knows by this text, so a file read back gets the same text.
                let known = playford_core::instrument::find(instrument);
                self.open(&format!("score-instrument id=\"{pid}-I1\""));
                self.leaf("instrument-name", instrument);
                if let Some(k) = known {
                    self.leaf("instrument-sound", k.sound);
                }
                self.close("score-instrument");
                if let Some(k) = known {
                    let channel = crate::midi::CHANNELS[i % crate::midi::CHANNELS.len()];
                    self.open(&format!("midi-instrument id=\"{pid}-I1\""));
                    self.leaf("midi-channel", (channel + 1).to_string());
                    self.leaf("midi-program", (k.program + 1).to_string());
                    self.close("midi-instrument");
                }
            }
            self.close("score-part");
        }
        self.close("part-list");

        for (i, part) in parts.iter().enumerate() {
            self.part(i, part);
        }
        self.close("score-partwise");
    }

    fn part(&mut self, index: usize, part: &Part) {
        self.open(&format!("part id=\"{}\"", part_xml_id(index)));
        let staves: Vec<StaffId> = part.staves.iter().copied().collect();
        // Targets of ties: they continue a note and take no accidental.
        let tie_targets: HashSet<NoteId> = staves
            .iter()
            .flat_map(|s| self.staff_events(*s))
            .filter_map(|e| self.score.event(e))
            .flat_map(|ev| ev.notes().filter_map(|n| n.tie_to).collect::<Vec<_>>())
            .collect();
        let mut prev_free = false;
        // The clef in force on each staff at the start of the current bar.
        let mut bar_clefs: Vec<Clef> = staves
            .iter()
            .map(|s| self.score.staff(*s).expect("staff exists").clef)
            .collect();
        for m in 0..self.score.measure_count() {
            let mid = self.score.measure_id_at(m).expect("index in range");
            let measure = self.score.measure(mid).expect("measure exists").clone();
            let number = self.score.measure_number(m);
            let free = matches!(measure.kind, MeasureKind::Free { .. });
            if matches!(measure.kind, MeasureKind::Pickup { .. }) {
                self.open(&format!("measure number=\"{number}\" implicit=\"yes\""));
            } else {
                self.open(&format!("measure number=\"{number}\""));
            }

            // Attributes: everything on the first bar, changes after that.
            let (time, len) = self.shapes[m];
            let key_change = measure.key.filter(|_| m > 0);
            let time_elem = if free {
                (m == 0 || !prev_free).then_some(None)
            } else if m == 0 || measure.time.is_some() || prev_free {
                Some(Some(time))
            } else {
                None
            };
            prev_free = free;
            if m == 0 || key_change.is_some() || time_elem.is_some() {
                self.open("attributes");
                if m == 0 {
                    self.leaf("divisions", self.divisions);
                    let key = self.score.key_signature_at(0);
                    self.key(written_key(key, part.transposition));
                } else if let Some(key) = key_change {
                    self.key(written_key(key, part.transposition));
                }
                match time_elem {
                    Some(Some(t)) => {
                        self.open("time");
                        self.leaf("beats", t.numerator);
                        self.leaf("beat-type", t.denominator);
                        self.close("time");
                    }
                    Some(None) => {
                        self.open("time");
                        self.line("<senza-misura/>");
                        self.close("time");
                    }
                    None => {}
                }
                if m == 0 {
                    if staves.len() > 1 {
                        self.leaf("staves", staves.len());
                    }
                    for (s, sid) in staves.iter().enumerate() {
                        let clef = self.score.staff(*sid).expect("staff exists").clef;
                        self.clef(clef, (staves.len() > 1).then_some(s + 1));
                    }
                    self.transpose(part.transposition);
                }
                self.close("attributes");
            }

            // A tempo mark goes once, above the top part.
            if index == 0
                && let Some(tempo) = measure.tempo.clone()
            {
                self.tempo(&tempo);
            }

            // Music: each voice of each staff, with backups between.
            let key = written_key(self.score.key_signature_at(m), part.transposition);
            let mut first = true;
            for (s, sid) in staves.iter().enumerate() {
                let Some(sm) = self.score.staff_measure(*sid, mid).cloned() else {
                    continue;
                };
                let accidentals = self.accidentals(&sm, key, part.transposition, &tie_targets);
                // Clef changes in this bar, each written in the lowest voice that has an
                // event starting where it is.
                let changes: Vec<(Fraction, Clef)> = self.score.clef_changes(*sid, mid).collect();
                let starts = |v: u8| -> Vec<Fraction> {
                    let mut pos = Fraction::ZERO;
                    let mut out = Vec::new();
                    for e in sm.voices.get(&v).into_iter().flatten() {
                        out.push(pos);
                        pos += self
                            .score
                            .event_duration(self.score.event(*e).expect("event"));
                    }
                    out
                };
                let owners: Vec<Option<u8>> = changes
                    .iter()
                    .map(|(o, _)| sm.voices.keys().copied().find(|v| starts(*v).contains(o)))
                    .collect();
                let start_clef = bar_clefs[s];
                let clef_at = |pos: Fraction| {
                    changes
                        .iter()
                        .take_while(|(o, _)| *o <= pos)
                        .last()
                        .map_or(start_clef, |(_, c)| *c)
                };
                if let Some((_, last)) = changes.last() {
                    bar_clefs[s] = *last;
                }
                for (v, events) in sm.voices.iter() {
                    if !first {
                        self.open("backup");
                        self.leaf("duration", self.duration(len));
                        self.close("backup");
                    }
                    first = false;
                    let voice_number = s * 4 + *v as usize;
                    let events: Vec<EventId> = events.iter().copied().collect();
                    let marks = self.marks(&events, time, &measure.kind);
                    let whole_bar_rest =
                        events.len() == 1 && !matches!(measure.kind, MeasureKind::Pickup { .. });
                    let mut pos = Fraction::ZERO;
                    // Chord symbols go with the top part's first voice.
                    let chords = if index == 0 && s == 0 && *v == 1 {
                        self.harmony[m].clone()
                    } else {
                        Vec::new()
                    };
                    for (e, mark) in events.iter().zip(marks) {
                        let ev = self.score.event(*e).expect("event exists").clone();
                        let dur = self.score.event_duration(&ev);
                        for (o, h) in chords.iter().filter(|(o, _)| *o >= pos && *o < pos + dur) {
                            for l in super::harmony::element(
                                h,
                                self.duration(*o - pos),
                                part.transposition,
                            ) {
                                self.line(&l);
                            }
                        }
                        for ((o, c), owner) in changes.iter().zip(&owners) {
                            if *o == pos && *owner == Some(*v) {
                                self.open("attributes");
                                self.clef(*c, (staves.len() > 1).then_some(s + 1));
                                self.close("attributes");
                            }
                        }
                        let clef = clef_at(pos);
                        pos += self.score.event_duration(&ev);
                        let note = NoteContext {
                            voice: voice_number,
                            staff: (staves.len() > 1).then_some(s + 1),
                            clef,
                            transposition: part.transposition,
                            whole_bar_rest: whole_bar_rest && ev.tuplet.is_none(),
                        };
                        self.event(&ev, &note, &mark, &accidentals, &tie_targets);
                    }
                }
            }
            self.close("measure");
        }
        self.close("part");
    }

    fn staff_events(&self, staff: StaffId) -> Vec<EventId> {
        let mut out = Vec::new();
        for m in 0..self.score.measure_count() {
            let mid = self.score.measure_id_at(m).expect("index in range");
            if let Some(sm) = self.score.staff_measure(staff, mid) {
                out.extend(sm.voices.values().flat_map(|v| v.iter().copied()));
            }
        }
        out
    }

    fn key(&mut self, key: KeySignature) {
        self.open("key");
        self.leaf("fifths", key.fifths);
        if let Some(mode) = key.mode {
            self.leaf(
                "mode",
                match mode {
                    Mode::Major => "major",
                    Mode::Minor => "minor",
                },
            );
        }
        self.close("key");
    }

    fn clef(&mut self, clef: Clef, number: Option<usize>) {
        match number {
            Some(n) => self.open(&format!("clef number=\"{n}\"")),
            None => self.open("clef"),
        }
        let (sign, line, octave) = match clef {
            Clef::Treble => ("G", Some(2), None),
            Clef::Bass => ("F", Some(4), None),
            Clef::Alto => ("C", Some(3), None),
            Clef::Tenor => ("C", Some(4), None),
            Clef::Treble8vb => ("G", Some(2), Some(-1)),
            Clef::Percussion => ("percussion", None, None),
        };
        self.leaf("sign", sign);
        if let Some(line) = line {
            self.leaf("line", line);
        }
        if let Some(octave) = octave {
            self.leaf("clef-octave-change", octave);
        }
        self.close("clef");
    }

    /// MusicXML's `<transpose>` goes from written to sounding pitch: the reverse of the
    /// model's transposition.
    fn transpose(&mut self, t: Transposition) {
        if t == Transposition::default() {
            return;
        }
        let (mut diatonic, mut chromatic) = (-(t.diatonic as i32), -(t.chromatic as i32));
        let octaves = diatonic / 7;
        diatonic -= octaves * 7;
        chromatic -= octaves * 12;
        self.open("transpose");
        self.leaf("diatonic", diatonic);
        self.leaf("chromatic", chromatic);
        if octaves != 0 {
            self.leaf("octave-change", octaves);
        }
        self.close("transpose");
    }

    /// Which written notes of a bar show an accidental, by the usual rule: an
    /// alteration holds for the rest of the bar at that staff position, in every voice;
    /// a note continuing a tie shows none.
    fn accidentals(
        &self,
        sm: &playford_core::StaffMeasure,
        key: KeySignature,
        t: Transposition,
        tie_targets: &HashSet<NoteId>,
    ) -> HashMap<NoteId, i8> {
        let mut timeline: Vec<(Fraction, u8, EventId)> = Vec::new();
        for (v, events) in sm.voices.iter() {
            let mut pos = Fraction::ZERO;
            for e in events {
                timeline.push((pos, *v, *e));
                if let Some(ev) = self.score.event(*e) {
                    pos += self.score.event_duration(ev);
                }
            }
        }
        timeline.sort_by_key(|(pos, v, _)| (*pos, *v));
        let mut state: HashMap<(Step, i8), i8> = HashMap::new();
        let mut out = HashMap::new();
        for (_, _, e) in timeline {
            let Some(ev) = self.score.event(e) else {
                continue;
            };
            for n in ev.notes() {
                if tie_targets.contains(&n.id) {
                    continue;
                }
                let p = written_pitch(n.pitch, t);
                let current = *state
                    .get(&(p.step, p.octave))
                    .unwrap_or(&key_alter(key, p.step));
                if p.alter != current {
                    out.insert(n.id, p.alter);
                    state.insert((p.step, p.octave), p.alter);
                }
            }
        }
        out
    }

    /// Beams and tuplet brackets for each event of one voice in one bar.
    fn marks(&self, events: &[EventId], time: TimeSignature, kind: &MeasureKind) -> Vec<NoteMarks> {
        let evs: Vec<&Event> = events
            .iter()
            .map(|e| self.score.event(*e).expect("event exists"))
            .collect();
        let mut marks: Vec<NoteMarks> = evs.iter().map(|_| NoteMarks::default()).collect();

        // Tuplet brackets.
        for (i, ev) in evs.iter().enumerate() {
            if let Some(t) = ev.tuplet.and_then(|t| self.score.tuplet(t)) {
                if t.events.front() == Some(&ev.id) {
                    marks[i].tuplet = Some("start");
                } else if t.events.back() == Some(&ev.id) {
                    marks[i].tuplet = Some("stop");
                }
            }
        }

        // Beams: notes of an eighth or shorter, grouped by beat (or by tuplet).
        // A pickup's beats are counted back from the end of a full bar.
        let shift = match kind {
            MeasureKind::Pickup { length } if time.bar_length() > *length => {
                time.bar_length() - *length
            }
            _ => Fraction::ZERO,
        };
        let beat = time.beat_length();
        #[derive(PartialEq, Clone, Copy)]
        enum Group {
            Beat(i64),
            Tuplet(TupletId),
        }
        let mut pos = Fraction::ZERO;
        let mut runs: Vec<(Group, Vec<usize>)> = Vec::new();
        let mut last_beamable = false;
        for (i, ev) in evs.iter().enumerate() {
            let group = match ev.tuplet {
                Some(t) => Group::Tuplet(t),
                None => Group::Beat(((pos + shift) / beat).floor()),
            };
            pos += self.score.event_duration(ev);
            if ev.is_rest() || flags(ev.value) == 0 {
                last_beamable = false;
                continue;
            }
            match runs.last_mut() {
                Some((g, members)) if last_beamable && *g == group => members.push(i),
                _ => runs.push((group, vec![i])),
            }
            last_beamable = true;
        }
        for (_, members) in runs.into_iter().filter(|(_, m)| m.len() > 1) {
            let f: Vec<u8> = members.iter().map(|&i| flags(evs[i].value)).collect();
            let n = members.len();
            for level in 1..=*f.iter().max().expect("non-empty") {
                for (k, &i) in members.iter().enumerate() {
                    if f[k] < level {
                        continue;
                    }
                    let prev = k > 0 && f[k - 1] >= level;
                    let next = k + 1 < n && f[k + 1] >= level;
                    let state = match (prev, next) {
                        (true, true) => "continue",
                        (false, true) => "begin",
                        (true, false) => "end",
                        (false, false) if k + 1 < n => "forward hook",
                        (false, false) => "backward hook",
                    };
                    marks[i].beams.push((level, state));
                }
            }
        }
        marks
    }

    fn event(
        &mut self,
        ev: &Event,
        ctx: &NoteContext,
        mark: &NoteMarks,
        accidentals: &HashMap<NoteId, i8>,
        tie_targets: &HashSet<NoteId>,
    ) {
        let duration = self.duration(self.score.event_duration(ev));
        let tuplet = ev.tuplet.and_then(|t| self.score.tuplet(t)).cloned();
        let notes: Vec<Option<&playford_core::Note>> = if ev.is_rest() {
            vec![None]
        } else {
            ev.notes().map(Some).collect()
        };
        for (i, note) in notes.into_iter().enumerate() {
            self.open("note");
            if i > 0 {
                self.line("<chord/>");
            }
            match note {
                None if ctx.whole_bar_rest => self.line("<rest measure=\"yes\"/>"),
                None => self.line("<rest/>"),
                Some(n) => {
                    let p = written_pitch(n.pitch, ctx.transposition);
                    if ctx.clef == Clef::Percussion {
                        self.open("unpitched");
                        self.leaf("display-step", p.step.letter());
                        self.leaf("display-octave", p.octave);
                        self.close("unpitched");
                    } else {
                        self.open("pitch");
                        self.leaf("step", p.step.letter());
                        if p.alter != 0 {
                            self.leaf("alter", p.alter);
                        }
                        self.leaf("octave", p.octave);
                        self.close("pitch");
                    }
                }
            }
            self.leaf("duration", duration);
            let tie_stop = note.is_some_and(|n| tie_targets.contains(&n.id));
            let tie_start = note.is_some_and(|n| n.tie_to.is_some());
            if tie_stop {
                self.line("<tie type=\"stop\"/>");
            }
            if tie_start {
                self.line("<tie type=\"start\"/>");
            }
            self.leaf("voice", ctx.voice);
            self.leaf("type", ev.value.base.name());
            for _ in 0..ev.value.dots {
                self.line("<dot/>");
            }
            if let Some(alter) = note
                .filter(|_| ctx.clef != Clef::Percussion)
                .and_then(|n| accidentals.get(&n.id))
                .and_then(|a| accidental_name(*a))
            {
                self.leaf("accidental", alter);
            }
            if let Some(t) = &tuplet {
                self.open("time-modification");
                self.leaf("actual-notes", t.actual);
                self.leaf("normal-notes", t.normal);
                self.leaf("normal-type", t.unit.base.name());
                for _ in 0..t.unit.dots {
                    self.line("<normal-dot/>");
                }
                self.close("time-modification");
            }
            if let Some(staff) = ctx.staff {
                self.leaf("staff", staff);
            }
            if i == 0 {
                for (level, state) in &mark.beams {
                    self.line(&format!("<beam number=\"{level}\">{state}</beam>"));
                }
            }
            let tuplet_mark = mark.tuplet.filter(|_| i == 0);
            let mut slurs: Vec<(&str, u8)> = Vec::new();
            if let Some(n) = note {
                if i == 0 {
                    slurs.extend(self.slurs.get(&(ev.id, None)).into_iter().flatten());
                }
                slurs.extend(self.slurs.get(&(ev.id, Some(n.id))).into_iter().flatten());
                slurs.sort_by_key(|(kind, n)| (*kind == "start", *n));
            }
            if tie_stop || tie_start || tuplet_mark.is_some() || !slurs.is_empty() {
                self.open("notations");
                if tie_stop {
                    self.line("<tied type=\"stop\"/>");
                }
                if tie_start {
                    self.line("<tied type=\"start\"/>");
                }
                for (kind, number) in slurs {
                    self.line(&format!("<slur type=\"{kind}\" number=\"{number}\"/>"));
                }
                match (tuplet_mark, &tuplet) {
                    (Some("start"), Some(t)) => {
                        self.open("tuplet type=\"start\" bracket=\"yes\"");
                        self.tuplet_portion("tuplet-actual", t.actual, t.unit);
                        self.tuplet_portion("tuplet-normal", t.normal, t.unit);
                        self.close("tuplet");
                    }
                    (Some(kind), _) => self.line(&format!("<tuplet type=\"{kind}\"/>")),
                    (None, _) => {}
                }
                self.close("notations");
            }
            self.close("note");
        }
    }

    fn tuplet_portion(&mut self, name: &str, number: u8, unit: NoteValue) {
        self.open(name);
        self.leaf("tuplet-number", number);
        self.leaf("tuplet-type", unit.base.name());
        for _ in 0..unit.dots {
            self.line("<tuplet-dot/>");
        }
        self.close(name);
    }
}

struct NoteContext {
    voice: usize,
    staff: Option<usize>,
    clef: Clef,
    transposition: Transposition,
    whole_bar_rest: bool,
}

fn part_xml_id(index: usize) -> String {
    format!("P{}", index + 1)
}

/// Number of flags (and so beams) on a note of this value.
fn flags(value: NoteValue) -> u8 {
    match value.base {
        BaseValue::Breve | BaseValue::Whole | BaseValue::Half | BaseValue::Quarter => 0,
        BaseValue::Eighth => 1,
        BaseValue::Sixteenth => 2,
        BaseValue::ThirtySecond => 3,
        BaseValue::SixtyFourth => 4,
        BaseValue::OneHundredTwentyEighth => 5,
    }
}

/// The written pitch of a concert pitch: written = concert + the transposition.
pub(super) fn written_pitch(p: SpelledPitch, t: Transposition) -> SpelledPitch {
    t.written(p)
}

pub(super) fn written_key(k: KeySignature, t: Transposition) -> KeySignature {
    t.written_key(k)
}

/// The alteration a key gives a step: sharps are added in the order F C G D A E B,
/// flats in the reverse order; past seven, the cycle starts again with doubles.
fn key_alter(k: KeySignature, step: Step) -> i8 {
    const SHARPS: [Step; 7] = [
        Step::F,
        Step::C,
        Step::G,
        Step::D,
        Step::A,
        Step::E,
        Step::B,
    ];
    let order = SHARPS.iter().position(|s| *s == step).expect("all steps") as i32;
    let f = k.fifths as i32;
    if f >= 0 {
        ((f - order + 6) / 7) as i8
    } else {
        -(((-f) - (6 - order) + 6) / 7) as i8
    }
}

fn accidental_name(alter: i8) -> Option<&'static str> {
    Some(match alter {
        -2 => "flat-flat",
        -1 => "flat",
        0 => "natural",
        1 => "sharp",
        2 => "double-sharp",
        _ => return None,
    })
}

pub(super) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_alterations_follow_the_circle_of_fifths() {
        let k = |f| KeySignature::new(f, None);
        assert_eq!(key_alter(k(0), Step::F), 0);
        assert_eq!(key_alter(k(1), Step::F), 1);
        assert_eq!(key_alter(k(1), Step::C), 0);
        assert_eq!(key_alter(k(7), Step::B), 1);
        assert_eq!(key_alter(k(8), Step::F), 2);
        assert_eq!(key_alter(k(-1), Step::B), -1);
        assert_eq!(key_alter(k(-1), Step::E), 0);
        assert_eq!(key_alter(k(-7), Step::F), -1);
        assert_eq!(key_alter(k(-8), Step::B), -2);
    }

    #[test]
    fn transposing_instruments_are_written_up() {
        // B-flat clarinet: written a major second above concert.
        let t = Transposition {
            diatonic: 1,
            chromatic: 2,
        };
        let w = written_pitch("Bb3".parse().unwrap(), t);
        assert_eq!((w.step, w.alter, w.octave), (Step::C, 0, 4));
        let w = written_pitch("F#5".parse().unwrap(), t);
        assert_eq!((w.step, w.alter, w.octave), (Step::G, 1, 5));
        assert_eq!(written_key(KeySignature::new(-1, None), t).fifths, 1);
        // Horn in F: written a fifth above.
        let horn = Transposition {
            diatonic: 4,
            chromatic: 7,
        };
        assert_eq!(written_key(KeySignature::new(0, None), horn).fifths, 1);
    }

    #[test]
    fn divisions_are_least_common_multiples() {
        assert_eq!(lcm(4, 6), Some(12));
        assert_eq!(gcd(0, 5), 5);
    }
}
