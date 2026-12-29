//! Text to [`Ast`]. Checks syntax only; [`super::load`] checks the music.

use playford_core::{
    BaseValue, Cadence, Clef, Fraction, HarmonicFunction, Harmony, KeyName, KeySignature, MAX_DOTS,
    MAX_MEASURES, Mode, NoteId, NoteValue, SpelledPitch, Tempo, TimeSignature, Transposition,
    on_harmony_grid, symbol_problem, text_problem,
};

use super::ast::*;
use super::lex::{Tok, Token, lex_line_in};
use super::{MAX_DOCUMENT_BYTES, MAX_ERRORS, MAX_ID, PtfError};

/// Words that cannot be part aliases, because they start other kinds of line.
pub(crate) const RESERVED: [&str; 9] = [
    "ptf", "title", "composer", "paper", "next-id", "part", "global", "harmony", "groups",
];

/// Parses a PTF document. Every line is checked; all syntax errors are returned (up to a
/// limit), not just the first.
pub fn parse(text: &str) -> Result<Ast, Vec<PtfError>> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(vec![PtfError::general(format!(
            "the document is {} bytes; the limit is {MAX_DOCUMENT_BYTES}",
            text.len()
        ))]);
    }
    let mut ast = Ast::default();
    let mut errors = Vec::new();
    let mut seen_content = false;
    for (i, raw) in text.lines().enumerate() {
        if errors.len() >= MAX_ERRORS {
            break;
        }
        let line = i + 1;
        let harmony = raw
            .trim_start()
            .strip_prefix("harmony")
            .is_some_and(|r| r.starts_with(char::is_whitespace));
        let toks = match lex_line_in(raw, line, harmony) {
            Ok(t) => t,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        if toks.is_empty() {
            continue;
        }
        let mut p = Parser {
            toks: &toks,
            i: 0,
            line,
            end_col: raw.chars().count() + 1,
            max_id: 0,
        };
        let r = p.line(&mut ast, seen_content);
        ast.max_id = ast.max_id.max(p.max_id);
        if let Err(e) = r {
            errors.push(e);
        }
        seen_content = true;
    }
    if errors.is_empty() {
        Ok(ast)
    } else {
        Err(errors)
    }
}

struct Parser<'a> {
    toks: &'a [Token],
    i: usize,
    line: usize,
    end_col: usize,
    max_id: u64,
}

type R<T> = Result<T, PtfError>;

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|t| &t.tok)
    }

    fn peek_word(&self) -> Option<&str> {
        match self.peek() {
            Some(Tok::Word(w)) => Some(w),
            _ => None,
        }
    }

    fn col(&self) -> usize {
        self.toks.get(self.i).map_or(self.end_col, |t| t.col)
    }

    fn span(&self) -> Span {
        Span {
            line: self.line,
            col: self.col(),
        }
    }

    fn err(&self, msg: impl Into<String>) -> PtfError {
        PtfError::at(self.line, self.col(), msg)
    }

    fn found(&self) -> String {
        self.peek()
            .map_or_else(|| "the end of the line".into(), Tok::describe)
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, t: Tok, what: &str) -> R<()> {
        if self.eat(&t) {
            Ok(())
        } else {
            Err(self.err(format!("expected {what}, found {}", self.found())))
        }
    }

    fn word(&mut self, what: &str) -> R<(String, Span)> {
        let span = self.span();
        match self.peek() {
            Some(Tok::Word(w)) => {
                let w = w.clone();
                self.i += 1;
                Ok((w, span))
            }
            _ => Err(self.err(format!("expected {what}, found {}", self.found()))),
        }
    }

    fn string(&mut self, what: &str) -> R<String> {
        match self.peek() {
            Some(Tok::Str(s)) => {
                let s = s.clone();
                self.i += 1;
                Ok(s)
            }
            _ => Err(self
                .err(format!("expected {what}, found {}", self.found()))
                .hint("strings are written in double quotes")),
        }
    }

    fn end(&self) -> R<()> {
        if self.i < self.toks.len() {
            Err(self.err(format!(
                "unexpected {} at the end of the line",
                self.found()
            )))
        } else {
            Ok(())
        }
    }

    /// Parses `@` and an ID word if present. `kinds` are the letters allowed; returns
    /// the kind, the number and, for `e41n45`, the note number.
    fn id(&mut self, kinds: &str, allow_note: bool) -> R<Option<(char, u64, Option<u64>)>> {
        if !self.eat(&Tok::At) {
            return Ok(None);
        }
        let (w, span) = self.word("an ID such as e12")?;
        let bad = || {
            let list: Vec<String> = kinds.chars().map(|k| format!("{k}12")).collect();
            PtfError::at(span.line, span.col, format!("{w:?} is not an ID here"))
                .hint(format!("IDs here look like {}", list.join(" or ")))
        };
        let mut chars = w.chars();
        let kind = chars
            .next()
            .filter(|k| kinds.contains(*k))
            .ok_or_else(bad)?;
        let rest: &str = chars.as_str();
        let (main, note) = match rest.split_once('n') {
            Some((m, n)) if allow_note && kind == 'e' => (m, Some(n)),
            _ => (rest, None),
        };
        let num = |s: &str| -> R<u64> {
            s.parse()
                .ok()
                .filter(|v| (1..=MAX_ID).contains(v))
                .ok_or_else(bad)
        };
        let main = num(main)?;
        let note = note.map(num).transpose()?;
        self.max_id = self.max_id.max(main).max(note.unwrap_or(0));
        Ok(Some((kind, main, note)))
    }

    fn line(&mut self, ast: &mut Ast, seen_content: bool) -> R<()> {
        let (first, span) = match self.peek() {
            Some(Tok::Word(w)) => (w.clone(), self.span()),
            _ => {
                return Err(self
                    .err(format!("a line cannot start with {}", self.found()))
                    .hint("lines start with a keyword (part, global, ...) or a part alias"));
            }
        };
        match first.as_str() {
            "ptf" => {
                self.i += 1;
                let (v, _) = self.word("a version number")?;
                if seen_content {
                    return Err(PtfError::at(
                        span.line,
                        span.col,
                        "\"ptf\" must be the first line",
                    ));
                }
                if v != "1" {
                    return Err(PtfError::at(
                        span.line,
                        span.col,
                        format!("PTF version {v} is not supported; this is version 1"),
                    ));
                }
                self.end()
            }
            "title" | "composer" => {
                self.i += 1;
                let s = self.string("a string")?;
                self.end()?;
                let slot = if first == "title" {
                    &mut ast.title
                } else {
                    &mut ast.composer
                };
                if slot.is_some() {
                    return Err(PtfError::at(
                        span.line,
                        span.col,
                        format!("{first} is given twice"),
                    ));
                }
                *slot = Some(s);
                Ok(())
            }
            "paper" => {
                self.i += 1;
                let (w, s) = self.word("letter or a4")?;
                let paper = playford_core::Paper::parse(&w).ok_or_else(|| {
                    PtfError::at(
                        s.line,
                        s.col,
                        format!("{w:?} is not a paper; use letter or a4"),
                    )
                })?;
                self.end()?;
                if ast.paper.is_some() {
                    return Err(PtfError::at(span.line, span.col, "paper is given twice"));
                }
                ast.paper = Some(paper);
                Ok(())
            }
            "next-id" => {
                self.i += 1;
                let (w, s) = self.word("a number")?;
                let n: u64 = w
                    .parse()
                    .ok()
                    .filter(|n| (1..=MAX_ID).contains(n))
                    .ok_or_else(|| {
                        PtfError::at(s.line, s.col, format!("{w:?} is not a valid next ID"))
                    })?;
                self.end()?;
                ast.next_id = Some(n);
                Ok(())
            }
            "groups" => {
                self.i += 1;
                if ast.groups.is_some() {
                    return Err(PtfError::at(span.line, span.col, "groups is given twice"));
                }
                let mut groups = vec![Vec::new()];
                while self.i < self.toks.len() {
                    if self.peek() == Some(&Tok::Bar) {
                        self.i += 1;
                        groups.push(Vec::new());
                        continue;
                    }
                    let (alias, s) = self.word("a part alias, or | between groups")?;
                    groups.last_mut().expect("never empty").push((alias, s));
                }
                if groups.iter().any(Vec::is_empty) {
                    return Err(PtfError::at(
                        span.line,
                        span.col,
                        "a group of the groups line names no parts",
                    )
                    .hint(
                        "write the parts' aliases with | between groups: groups pno | vln vla vc",
                    ));
                }
                ast.groups = Some((groups, span));
                Ok(())
            }
            "part" => {
                self.i += 1;
                let decl = self.part(span)?;
                ast.parts.push(decl);
                Ok(())
            }
            "global" => {
                self.i += 1;
                let g = self.global(span)?;
                ast.globals.push(g);
                Ok(())
            }
            "harmony" => {
                self.i += 1;
                let h = self.harmony(span)?;
                ast.harmony.push(h);
                Ok(())
            }
            _ => {
                let m = self.music(span)?;
                ast.lines.push(m);
                Ok(())
            }
        }
    }

    fn part(&mut self, span: Span) -> R<PartDecl> {
        let (alias, aspan) = self.word("a part alias, such as vln")?;
        check_alias(&alias, aspan)?;
        let name = self.string("the part's name in quotes, such as \"Violin\"")?;
        let mut decl = PartDecl {
            alias,
            name,
            instrument: None,
            clefs: Vec::new(),
            transposition: Transposition::default(),
            id: None,
            span,
        };
        let mut have_clefs = false;
        let mut have_transpose = false;
        while self.i < self.toks.len() {
            if self.peek() == Some(&Tok::At) {
                if decl.id.is_some() {
                    return Err(self.err("the part's ID is given twice"));
                }
                decl.id = self.id("p", false)?.map(|x| x.1);
                continue;
            }
            let (opt, ospan) =
                self.word("a part option (instrument, clefs, transpose) or an ID")?;
            match opt.as_str() {
                "instrument" if decl.instrument.is_none() => {
                    decl.instrument = Some(self.string("the instrument name in quotes")?);
                }
                "clefs" if !have_clefs => {
                    have_clefs = true;
                    while let Some(w) = self.peek_word() {
                        let Some(c) = clef_from_name(w) else { break };
                        self.i += 1;
                        // An "@" right after a clef is the staff's ID, unless it is
                        // the part's ID.
                        let mut sid = None;
                        if self.peek() == Some(&Tok::At)
                            && let Some(Tok::Word(w)) = self.toks.get(self.i + 1).map(|t| &t.tok)
                            && w.starts_with('s')
                        {
                            sid = self.id("s", false)?.map(|x| x.1);
                        }
                        decl.clefs.push((c, sid));
                    }
                    if decl.clefs.is_empty() {
                        return Err(self
                            .err(format!("expected a clef, found {}", self.found()))
                            .hint(
                                "clefs are treble, bass, alto, tenor, treble8vb and percussion",
                            ));
                    }
                    if decl.clefs.len() > 4 {
                        return Err(PtfError::at(
                            ospan.line,
                            ospan.col,
                            "a part has at most 4 staves",
                        ));
                    }
                }
                "transpose" if !have_transpose => {
                    have_transpose = true;
                    let (w, ws) = self.word("an interval such as 1/2 (staff steps / semitones)")?;
                    let parsed = w.split_once('/').and_then(|(d, c)| {
                        Some(Transposition {
                            diatonic: d.parse().ok()?,
                            chromatic: c.parse().ok()?,
                        })
                    });
                    decl.transposition = parsed.ok_or_else(|| {
                        PtfError::at(ws.line, ws.col, format!("{w:?} is not a transposition"))
                            .hint("write staff steps / semitones, e.g. 1/2 for a B-flat clarinet")
                    })?;
                }
                "instrument" | "clefs" | "transpose" => {
                    return Err(PtfError::at(
                        ospan.line,
                        ospan.col,
                        format!("{opt} is given twice"),
                    ));
                }
                _ => {
                    return Err(PtfError::at(
                        ospan.line,
                        ospan.col,
                        format!("unknown part option {opt:?}"),
                    )
                    .hint("part options are instrument, clefs and transpose"));
                }
            }
        }
        if decl.clefs.is_empty() {
            decl.clefs.push((Clef::Treble, None));
        }
        Ok(decl)
    }

    fn range(&mut self) -> R<(i64, i64, Span)> {
        let (w, s) = self.word("a bar range, such as 1-8")?;
        let bad = || {
            PtfError::at(s.line, s.col, format!("{w:?} is not a bar range"))
                .hint("write one bar number or two joined by -, such as 5 or 1-8")
        };
        let num = |x: &str| -> Option<i64> {
            x.parse::<i64>()
                .ok()
                .filter(|n| (0..=MAX_MEASURES as i64).contains(n))
        };
        let (a, b) = match w.split_once('-') {
            Some((a, b)) => (num(a).ok_or_else(bad)?, num(b).ok_or_else(bad)?),
            None => {
                let n = num(&w).ok_or_else(bad)?;
                (n, n)
            }
        };
        if b < a {
            return Err(bad());
        }
        Ok((a, b, s))
    }

    /// The `range: |` part shared by global and music lines; returns the first and last
    /// bar numbers.
    fn range_open(&mut self) -> R<(i64, i64, Span)> {
        let r = self.range()?;
        self.expect(Tok::Colon, "\":\" after the bar range")?;
        self.expect(Tok::Bar, "\"|\" to open the first bar")?;
        Ok(r)
    }

    fn check_count(&self, first: i64, last: i64, got: usize, span: Span) -> R<()> {
        let want = (last - first + 1) as usize;
        if got != want {
            return Err(PtfError::at(
                span.line,
                span.col,
                format!("the range {first}-{last} has {want} bar(s), but the line has {got}"),
            )
            .bar(first));
        }
        Ok(())
    }

    fn global(&mut self, span: Span) -> R<GlobalLine> {
        let (first, last, rspan) = self.range_open()?;
        let mut cells = Vec::new();
        while self.i < self.toks.len() {
            cells.push(self.cell(first + cells.len() as i64)?);
        }
        self.check_count(first, last, cells.len(), rspan)?;
        Ok(GlobalLine { first, cells, span })
    }

    fn harmony(&mut self, span: Span) -> R<HarmonyLine> {
        let (first, last, rspan) = self.range_open()?;
        let mut bars = Vec::new();
        while self.i < self.toks.len() {
            let bar = first + bars.len() as i64;
            bars.push(self.harmony_bar(bar)?);
        }
        self.check_count(first, last, bars.len(), rspan)?;
        Ok(HarmonyLine { first, bars, span })
    }

    /// A span's length: a note value (`2`, `4.`) or a fraction of a whole note (`3/8`).
    fn harmony_length(&mut self, bar: i64) -> R<Fraction> {
        self.expect(Tok::Colon, "\":\" and a length")?;
        let (w, ws) = self.word("a length, such as 2, 4. or 3/8")?;
        if let Some(v) = parse_value(&w) {
            return Ok(v.length());
        }
        w.parse::<Fraction>()
            .ok()
            .filter(|f| {
                *f > Fraction::ZERO
                    && *f <= Fraction::from_int(super::MAX_BAR_LENGTH)
                    && on_harmony_grid(*f)
            })
            .ok_or_else(|| {
                PtfError::at(ws.line, ws.col, format!("{w:?} is not a length"))
                    .hint("write a note value (1, 2, 4., 8) or a fraction of a whole note (3/8)")
                    .bar(bar)
            })
    }

    fn harmony_bar(&mut self, bar: i64) -> R<HarmonyBar> {
        let mut out = HarmonyBar {
            items: Vec::new(),
            span: self.span(),
        };
        loop {
            let s = self.span();
            match self.peek() {
                None => {
                    return Err(self
                        .err("this bar is not closed")
                        .hint("every bar ends with \"|\"")
                        .bar(bar));
                }
                Some(Tok::Bar) => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(Tok::LBrace) => {
                    self.i += 1;
                    let (w, ws) = self.word("key")?;
                    if w != "key" {
                        return Err(PtfError::at(
                            ws.line,
                            ws.col,
                            format!("expected key, found {w:?}"),
                        )
                        .hint("between spans, braces set the key: {key G major} or {key none}")
                        .bar(bar));
                    }
                    let (tonic, ts) = self.word("a key such as G major, or none")?;
                    let key = if tonic == "none" {
                        None
                    } else {
                        let (mode, _) = self.word("major or minor")?;
                        Some(
                            format!("{tonic} {mode}")
                                .parse::<KeyName>()
                                .map_err(|e| PtfError::at(ts.line, ts.col, e).bar(bar))?,
                        )
                    };
                    self.expect(Tok::RBrace, "\"}\"")?;
                    out.items.push(HarmonyItem::Key(key, s));
                }
                Some(Tok::Tilde) => {
                    self.i += 1;
                    let len = self.harmony_length(bar)?;
                    out.items.push(HarmonyItem::Continue(len, s));
                }
                _ => {
                    let (w, ws) = self.word("a chord symbol, r, ~ or \"|\"")?;
                    if w == "r" {
                        let len = self.harmony_length(bar)?;
                        out.items.push(HarmonyItem::Rest(len, s));
                        continue;
                    }
                    let (symbol, roman) = match w.split_once('=') {
                        Some((a, b)) => (a.to_string(), Some(b.to_string())),
                        None => (w.clone(), None),
                    };
                    let bad = |m: String| PtfError::at(ws.line, ws.col, m).bar(bar);
                    if let Some(p) = symbol_problem("chord symbol", &symbol) {
                        return Err(bad(p));
                    }
                    if let Some(p) = roman
                        .as_deref()
                        .and_then(|r| symbol_problem("Roman numeral", r))
                    {
                        return Err(bad(p));
                    }
                    let length = self.harmony_length(bar)?;
                    let mut harmony = Harmony {
                        symbol,
                        roman,
                        ..Harmony::default()
                    };
                    let mut note_events = Vec::new();
                    if self.peek() == Some(&Tok::LBrace)
                        && !matches!(self.toks.get(self.i + 1).map(|t| &t.tok), Some(Tok::Word(w)) if w == "key")
                    {
                        self.i += 1;
                        self.harmony_attrs(&mut harmony, &mut note_events, bar)?;
                    }
                    let id = self.id("a", false)?.map(|x| x.1);
                    out.items.push(HarmonyItem::Chord(ChordAst {
                        harmony,
                        note_events,
                        length,
                        id,
                        span: s,
                    }));
                }
            }
        }
    }

    /// `fn dominant cad authentic conf 80 why "..." notes n12 n14 }`, after the `{`.
    fn harmony_attrs(&mut self, h: &mut Harmony, events: &mut Vec<u64>, bar: i64) -> R<()> {
        loop {
            if self.eat(&Tok::RBrace) {
                return Ok(());
            }
            let (w, ws) = self.word("fn, cad, conf, why, notes or \"}\"")?;
            let twice = || PtfError::at(ws.line, ws.col, format!("{w} is given twice")).bar(bar);
            match w.as_str() {
                "fn" => {
                    let (v, vs) = self.word("tonic, predominant, dominant or other")?;
                    if h.function.is_some() {
                        return Err(twice());
                    }
                    h.function = Some(HarmonicFunction::from_name(&v).ok_or_else(|| {
                        PtfError::at(vs.line, vs.col, format!("{v:?} is not a function"))
                            .hint("functions are tonic, predominant, dominant and other")
                            .bar(bar)
                    })?);
                }
                "cad" => {
                    let (v, vs) = self.word("authentic, half, plagal or deceptive")?;
                    if h.cadence.is_some() {
                        return Err(twice());
                    }
                    h.cadence = Some(Cadence::from_name(&v).ok_or_else(|| {
                        PtfError::at(vs.line, vs.col, format!("{v:?} is not a cadence"))
                            .hint("cadences are authentic, half, plagal and deceptive")
                            .bar(bar)
                    })?);
                }
                "conf" => {
                    let (v, vs) = self.word("a confidence from 0 to 100")?;
                    if h.confidence.is_some() {
                        return Err(twice());
                    }
                    h.confidence =
                        Some(v.parse::<u8>().ok().filter(|c| *c <= 100).ok_or_else(|| {
                            PtfError::at(
                                vs.line,
                                vs.col,
                                format!("{v:?} is not a confidence from 0 to 100"),
                            )
                            .bar(bar)
                        })?);
                }
                "why" => {
                    if h.rationale.is_some() {
                        return Err(twice());
                    }
                    let r = self.string("a reason in quotes")?;
                    if let Some(p) = text_problem("reason", &r) {
                        return Err(PtfError::at(ws.line, ws.col, p).bar(bar));
                    }
                    h.rationale = Some(r);
                }
                "notes" => {
                    while let Some(Tok::Word(n)) = self.peek() {
                        let n = n.clone();
                        let ns = self.span();
                        let (kind, rest) = n.split_at(n.chars().next().map_or(0, char::len_utf8));
                        let id = rest
                            .parse::<u64>()
                            .ok()
                            .filter(|v| (1..=MAX_ID).contains(v) && (kind == "n" || kind == "e"))
                            .ok_or_else(|| {
                                PtfError::at(ns.line, ns.col, format!("{n:?} is not a note ID"))
                                    .hint("notes are named by note ID (n12), or by the ID of a one-note event (e12)")
                                    .bar(bar)
                            })?;
                        self.max_id = self.max_id.max(id);
                        if kind == "n" {
                            h.notes.push(NoteId(id));
                        } else {
                            events.push(id);
                        }
                        self.i += 1;
                    }
                }
                _ => {
                    return Err(PtfError::at(
                        ws.line,
                        ws.col,
                        format!("{w:?} is not a harmony attribute"),
                    )
                    .hint("attributes are fn, cad, conf, why and notes")
                    .bar(bar));
                }
            }
        }
    }

    fn cell(&mut self, bar: i64) -> R<Cell> {
        let mut c = Cell {
            span: self.span(),
            ..Cell::default()
        };
        loop {
            match self.peek() {
                None => {
                    return Err(self
                        .err("this bar is not closed")
                        .hint("every bar ends with \"|\"")
                        .bar(bar));
                }
                Some(Tok::Bar) => {
                    self.i += 1;
                    return Ok(c);
                }
                Some(Tok::At) => {
                    if c.id.is_some() {
                        return Err(self.err("the measure's ID is given twice").bar(bar));
                    }
                    c.id = self.id("m", false)?.map(|x| x.1);
                }
                _ => {
                    let (w, ws) = self.word(
                        "time, key, tempo, pickup, irregular, free, regular, new or a measure ID",
                    )?;
                    let twice = || {
                        PtfError::at(ws.line, ws.col, format!("{w} is given twice in this bar"))
                            .bar(bar)
                    };
                    match w.as_str() {
                        "new" => {
                            if c.new {
                                return Err(twice());
                            }
                            c.new = true;
                        }
                        "time" => {
                            if c.time.is_some() {
                                return Err(twice());
                            }
                            c.time = Some(self.time()?);
                        }
                        "key" => {
                            if c.key.is_some() {
                                return Err(twice());
                            }
                            c.key = Some(self.key()?);
                        }
                        "tempo" => {
                            if c.tempo.is_some() {
                                return Err(twice());
                            }
                            c.tempo = Some(self.tempo()?);
                        }
                        "regular" | "pickup" | "irregular" | "free" => {
                            if c.kind.is_some() {
                                return Err(PtfError::at(
                                    ws.line,
                                    ws.col,
                                    "the bar's kind is given twice",
                                )
                                .bar(bar));
                            }
                            c.kind = Some(match w.as_str() {
                                "regular" => KindDecl::Regular,
                                "pickup" => KindDecl::Pickup(self.length()?),
                                "irregular" => KindDecl::Irregular(self.length()?),
                                _ => KindDecl::Free(self.length()?),
                            });
                        }
                        _ => {
                            return Err(PtfError::at(
                                ws.line,
                                ws.col,
                                format!("unknown word {w:?} in a global line"),
                            )
                            .hint(
                                "global cells hold time, key, tempo, pickup, irregular, free, regular and new",
                            )
                            .bar(bar));
                        }
                    }
                }
            }
        }
    }

    fn length(&mut self) -> R<Fraction> {
        let (w, s) = self.word("a length in whole notes, such as 1/4")?;
        w.parse::<Fraction>()
            .ok()
            .filter(|f| *f > Fraction::ZERO)
            .ok_or_else(|| {
                PtfError::at(s.line, s.col, format!("{w:?} is not a length"))
                    .hint("lengths are fractions of a whole note, such as 1/4 or 5/8")
            })
    }

    /// `4=120`, `4.=60 "Allegro"`: a metronome mark, then any text.
    fn tempo(&mut self) -> R<Tempo> {
        let (w, s) = self.word("a metronome mark, such as 4=120")?;
        let bad = || {
            PtfError::at(s.line, s.col, format!("{w:?} is not a metronome mark"))
                .hint("write the beat's value, =, and beats a minute, such as 4=120 or 4.=60")
        };
        let (beat, count) = w.split_once('=').ok_or_else(bad)?;
        let beat = parse_value(beat).ok_or_else(bad)?;
        let per_minute: u16 = count.parse().map_err(|_| bad())?;
        let mut tempo = Tempo::new(beat, per_minute);
        if let Some(Tok::Str(_)) = self.peek() {
            tempo.text = Some(self.string("the tempo's text")?);
        }
        tempo.check().map_err(|m| PtfError::at(s.line, s.col, m))?;
        Ok(tempo)
    }

    fn time(&mut self) -> R<TimeSignature> {
        let (w, s) = self.word("a time signature, such as 3/4")?;
        let t = w
            .split_once('/')
            .and_then(|(n, d)| Some(TimeSignature::new(n.parse().ok()?, d.parse().ok()?)))
            .ok_or_else(|| PtfError::at(s.line, s.col, format!("{w:?} is not a time signature")))?;
        t.check().map_err(|m| PtfError::at(s.line, s.col, m))?;
        Ok(t)
    }

    fn key(&mut self) -> R<KeySignature> {
        let (w, s) = self.word("a key, such as G major, e minor or 2#")?;
        let bad = |m: String| {
            PtfError::at(s.line, s.col, m)
                .hint("keys look like \"G major\", \"c# minor\", \"3b\", \"2#\" or \"0\"")
        };
        if w == "0" {
            return Ok(KeySignature::new(0, None));
        }
        if let Some(n) = w.strip_suffix('#').and_then(|n| n.parse::<i8>().ok()) {
            return check_key(KeySignature::new(n, None)).map_err(bad);
        }
        if let Some(n) = w.strip_suffix('b').and_then(|n| n.parse::<i8>().ok()) {
            return check_key(KeySignature::new(-n, None)).map_err(bad);
        }
        let tonic = parse_tonic(&w).ok_or_else(|| bad(format!("{w:?} is not a key")))?;
        let (m, _) = self.word("major or minor after the key's note name")?;
        let mode = match m.to_ascii_lowercase().as_str() {
            "major" => Mode::Major,
            "minor" => Mode::Minor,
            _ => return Err(bad(format!("expected major or minor, found {m:?}"))),
        };
        let fifths = tonic + if mode == Mode::Minor { -3 } else { 0 };
        if !(-7..=7).contains(&fifths) {
            return Err(bad(format!(
                "{w} {m} has no key signature (it would need {} {})",
                fifths.abs(),
                if fifths > 0 { "sharps" } else { "flats" }
            )));
        }
        Ok(KeySignature::new(fifths as i8, Some(mode)))
    }

    fn music(&mut self, span: Span) -> R<MusicLine> {
        let (spec, sspan) = self.word("a part alias")?;
        let (alias, staff, voice) = parse_spec(&spec, sspan)?;
        let (first, last, rspan) = self.range_open()?;
        let mut bars = Vec::new();
        while self.i < self.toks.len() {
            bars.push(self.bar(first + bars.len() as i64)?);
        }
        self.check_count(first, last, bars.len(), rspan)?;
        Ok(MusicLine {
            alias,
            staff,
            voice,
            first,
            bars,
            span,
        })
    }

    fn bar(&mut self, bar: i64) -> R<Bar> {
        let span = self.span();
        let mut echoes = Vec::new();
        let mut items = Vec::new();
        let mut rest = None;
        loop {
            match self.peek() {
                None => {
                    return Err(self
                        .err("this bar is not closed")
                        .hint("every bar ends with \"|\"")
                        .bar(bar));
                }
                Some(Tok::Bar) => {
                    self.i += 1;
                    break;
                }
                _ if rest.is_some() => {
                    return Err(self
                        .err(format!("unexpected {} after R", self.found()))
                        .hint("R fills the whole bar; nothing else can go in it")
                        .bar(bar));
                }
                Some(Tok::LBrace) => {
                    let bspan = self.span();
                    self.i += 1;
                    let (w, ws) = self.word("time, key or clef")?;
                    let started = !items.is_empty();
                    let echo = match w.as_str() {
                        "time" | "key" if started => {
                            return Err(PtfError::at(
                                bspan.line,
                                bspan.col,
                                format!("a {w} echo must open the bar"),
                            )
                            .hint("time and key can only change at a bar line")
                            .bar(bar));
                        }
                        "time" => Echo::Time(self.time()?, bspan),
                        "key" => Echo::Key(self.key()?, bspan),
                        "clef" => Echo::Clef(self.clef_name_word()?, bspan),
                        _ => {
                            return Err(PtfError::at(
                                ws.line,
                                ws.col,
                                format!("unknown word {w:?} in braces"),
                            )
                            .hint("braces hold {time ...}, {key ...} or {clef ...}")
                            .bar(bar));
                        }
                    };
                    self.expect(Tok::RBrace, "\"}\"")?;
                    match echo {
                        Echo::Clef(c, s) if started => items.push(Item::Clef(c, s)),
                        e => echoes.push(e),
                    }
                }
                Some(Tok::Word(w)) if w == "R" => {
                    if !items.is_empty() {
                        return Err(self
                            .err("R must be the only thing in its bar")
                            .hint("R fills the whole bar with rests")
                            .bar(bar));
                    }
                    let rspan = self.span();
                    self.i += 1;
                    let id = self.id("e", false)?.map(|x| x.1);
                    rest = Some((id, rspan));
                }
                Some(Tok::LBrack) => items.push(Item::Tuplet(self.tuplet(bar)?)),
                _ => items.push(Item::Event(self.event(bar)?)),
            }
        }
        let content = match rest {
            Some((id, s)) => BarContent::Rest(id, s),
            None if items.is_empty() => BarContent::Empty,
            None => BarContent::Items(items),
        };
        Ok(Bar {
            echoes,
            content,
            span,
        })
    }

    /// The clef name after `{clef`.
    fn clef_name_word(&mut self) -> R<Clef> {
        let (c, cs) = self.word("a clef")?;
        clef_from_name(&c).ok_or_else(|| {
            PtfError::at(cs.line, cs.col, format!("{c:?} is not a clef"))
                .hint("clefs are treble, bass, alto, tenor, treble8vb and percussion")
        })
    }

    fn tuplet(&mut self, bar: i64) -> R<TupletAst> {
        let span = self.span();
        self.i += 1; // [
        let (a, aspan) = self.word("the tuplet's ratio, such as 3:2/8")?;
        self.expect(Tok::Colon, "\":\" in the tuplet's ratio, such as 3:2/8")?;
        let (nu, nspan) = self.word("the tuplet's ratio, such as 3:2/8")?;
        let bad = |s: Span, w: &str| {
            PtfError::at(
                s.line,
                s.col,
                format!("{w:?} is not part of a tuplet ratio"),
            )
            .hint("tuplets open with actual:normal/unit, such as [3:2/8 for a triplet of eighths")
            .bar(bar)
        };
        let actual: u8 = a.parse().map_err(|_| bad(aspan, &a))?;
        let (n, u) = nu.split_once('/').ok_or_else(|| bad(nspan, &nu))?;
        let normal: u8 = n.parse().map_err(|_| bad(nspan, &nu))?;
        let unit = parse_value(u).ok_or_else(|| bad(nspan, &nu))?;
        let id = self.id("t", false)?.map(|x| x.1);
        let mut events = Vec::new();
        let mut clefs = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::RBrack) => {
                    self.i += 1;
                    break;
                }
                None | Some(Tok::Bar) => {
                    return Err(
                        PtfError::at(span.line, span.col, "this tuplet is never closed")
                            .hint("a tuplet ends with \"]\" in the same bar")
                            .bar(bar),
                    );
                }
                Some(Tok::LBrack) => {
                    return Err(self
                        .err("tuplets inside tuplets are not supported yet")
                        .bar(bar));
                }
                Some(Tok::LBrace) => {
                    let cspan = self.span();
                    self.i += 1;
                    let (w, ws) = self.word("clef")?;
                    if w != "clef" {
                        return Err(PtfError::at(
                            ws.line,
                            ws.col,
                            format!("only a clef change can go inside a tuplet, not {w:?}"),
                        )
                        .bar(bar));
                    }
                    let clef = self.clef_name_word()?;
                    self.expect(Tok::RBrace, "\"}\"")?;
                    clefs.push((events.len(), clef, cspan));
                }
                _ => events.push(self.event(bar)?),
            }
        }
        if events.is_empty() {
            return Err(PtfError::at(span.line, span.col, "this tuplet is empty").bar(bar));
        }
        Ok(TupletAst {
            actual,
            normal,
            unit,
            id,
            events,
            clefs,
            span,
        })
    }

    /// `~`, optionally followed by an explicit target note ID (`~n22`).
    fn tie(&mut self) -> R<(bool, Option<u64>)> {
        if !self.eat(&Tok::Tilde) {
            return Ok((false, None));
        }
        let target = match self.peek_word() {
            Some(w)
                if w.starts_with('n')
                    && w.len() > 1
                    && w[1..].bytes().all(|b| b.is_ascii_digit()) =>
            {
                let span = self.span();
                let n = w[1..]
                    .parse::<u64>()
                    .ok()
                    .filter(|v| (1..=MAX_ID).contains(v))
                    .ok_or_else(|| {
                        PtfError::at(span.line, span.col, format!("{w:?} is not a note ID"))
                    })?;
                self.i += 1;
                Some(n)
            }
            _ => None,
        };
        Ok((true, target))
    }

    /// Slur marks: `(` and `)`, each optionally followed by the slur's ID (`(sp5`).
    fn slurs(&mut self) -> R<Vec<SlurMark>> {
        let mut out = Vec::new();
        loop {
            let span = self.span();
            let open = match self.peek() {
                Some(Tok::LParen) => true,
                Some(Tok::RParen) => false,
                _ => return Ok(out),
            };
            self.i += 1;
            let id = match self.peek_word() {
                Some(w) if w.starts_with("sp") && w.len() > 2 => {
                    let ws = self.span();
                    let n = w[2..]
                        .parse::<u64>()
                        .ok()
                        .filter(|v| (1..=MAX_ID).contains(v))
                        .ok_or_else(|| {
                            PtfError::at(ws.line, ws.col, format!("{w:?} is not a slur ID"))
                        })?;
                    self.i += 1;
                    self.max_id = self.max_id.max(n);
                    Some(n)
                }
                _ => None,
            };
            out.push(SlurMark { open, id, span });
        }
    }

    fn note(&mut self, bar: i64) -> R<NoteAst> {
        let (w, s) = self.word("a pitch")?;
        let pitch = parse_pitch(&w, s, bar)?;
        let (tie, tie_to) = self.tie()?;
        let slurs = self.slurs()?;
        let id = self.id("n", false)?.map(|x| x.1);
        Ok(NoteAst {
            pitch,
            slurs,
            tie,
            tie_to,
            id,
            span: s,
        })
    }

    fn event(&mut self, bar: i64) -> R<EventAst> {
        let span = self.span();
        let body = match self.peek() {
            Some(Tok::Lt) => {
                self.i += 1;
                let mut notes = Vec::new();
                while !self.eat(&Tok::Gt) {
                    if !matches!(self.peek(), Some(Tok::Word(_))) {
                        return Err(self
                            .err(format!(
                                "expected a pitch or \">\" in the chord, found {}",
                                self.found()
                            ))
                            .bar(bar));
                    }
                    notes.push(self.note(bar)?);
                }
                if notes.is_empty() {
                    return Err(PtfError::at(span.line, span.col, "this chord is empty").bar(bar));
                }
                EventBody::Chord(notes)
            }
            Some(Tok::Word(w)) if w == "r" || w == "r!" => {
                let explicit = w == "r!";
                self.i += 1;
                EventBody::Rest { explicit }
            }
            Some(Tok::Word(_)) => {
                let (w, s) = self.word("a pitch")?;
                EventBody::Note(NoteAst {
                    pitch: parse_pitch(&w, s, bar)?,
                    slurs: Vec::new(),
                    tie: false,
                    tie_to: None,
                    id: None,
                    span: s,
                })
            }
            _ => {
                return Err(self
                    .err(format!(
                        "expected a note, chord, rest or \"|\", found {}",
                        self.found()
                    ))
                    .bar(bar));
            }
        };
        if !self.eat(&Tok::Colon) {
            return Err(self
                .err(format!(
                    "expected \":\" and a value, found {}",
                    self.found()
                ))
                .hint("every event states its value, such as C5:4 for a quarter note")
                .bar(bar));
        }
        let (v, vs) = self.word("a value such as 4 or 8.")?;
        let value = parse_value(&v).ok_or_else(|| {
            PtfError::at(vs.line, vs.col, format!("{v:?} is not a note value"))
                .hint("values are breve 1 2 4 8 16 32 64 128, with up to 3 dots: 4. is a dotted quarter")
                .bar(bar)
        })?;
        let at = self.span();
        let (tie, tie_to) = self.tie()?;
        if tie_to.is_some() && matches!(body, EventBody::Chord(_)) {
            return Err(PtfError::at(
                at.line,
                at.col,
                "a chord's tie targets go after each note, inside the < >",
            )
            .bar(bar));
        }
        let slurs = self.slurs()?;
        let mut id = None;
        let is_note = matches!(body, EventBody::Note(_));
        let mut body = body;
        if let Some((_, e, n)) = self.id("e", is_note)? {
            id = Some(e);
            if let (EventBody::Note(note), Some(n)) = (&mut body, n) {
                note.id = Some(n);
            }
        }
        if tie && matches!(body, EventBody::Rest { .. }) {
            return Err(PtfError::at(at.line, at.col, "a rest cannot be tied").bar(bar));
        }
        if let (Some(m), EventBody::Rest { .. }) = (slurs.first(), &body) {
            return Err(PtfError::at(
                m.span.line,
                m.span.col,
                "a slur cannot start or end on a rest",
            )
            .bar(bar));
        }
        Ok(EventAst {
            body,
            value,
            tie,
            tie_to,
            slurs,
            id,
            span,
        })
    }
}

fn check_alias(alias: &str, s: Span) -> R<()> {
    let ok = alias
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && alias.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok || RESERVED.contains(&alias) || alias == "R" || alias == "r" {
        return Err(
            PtfError::at(s.line, s.col, format!("{alias:?} cannot be a part alias"))
                .hint("aliases are a letter followed by letters, digits or _, and not a keyword"),
        );
    }
    Ok(())
}

/// `pno.2/v3` → ("pno", 2, 3).
fn parse_spec(spec: &str, s: Span) -> R<(String, usize, u8)> {
    let bad = || {
        PtfError::at(
            s.line,
            s.col,
            format!("{spec:?} does not name a part, staff and voice"),
        )
        .hint("write the part alias, then .N for staff N and /vN for voice N: vln, pno.2, pno.1/v2")
    };
    let (left, voice) = match spec.split_once('/') {
        Some((l, v)) => {
            let n: u8 = v
                .strip_prefix('v')
                .and_then(|n| n.parse().ok())
                .ok_or_else(bad)?;
            (l, n)
        }
        None => (spec, 1),
    };
    let (alias, staff) = match left.split_once('.') {
        Some((a, n)) => (
            a,
            n.parse::<usize>()
                .ok()
                .filter(|n| *n >= 1)
                .ok_or_else(bad)?,
        ),
        None => (left, 1),
    };
    check_alias(alias, s).map_err(|_| bad())?;
    if !(1..=playford_core::MAX_VOICES).contains(&voice) {
        return Err(PtfError::at(
            s.line,
            s.col,
            format!(
                "voice {voice} is out of range 1 to {}",
                playford_core::MAX_VOICES
            ),
        ));
    }
    Ok((alias.to_string(), staff, voice))
}

fn parse_pitch(w: &str, s: Span, bar: i64) -> R<SpelledPitch> {
    let p: SpelledPitch = w.parse().map_err(|_| {
        PtfError::at(s.line, s.col, format!("{w:?} is not a pitch"))
            .hint("pitches are a letter, # or b signs and an octave: C4 is middle C, F#5, Bb3")
            .bar(bar)
    })?;
    p.check()
        .map_err(|m| PtfError::at(s.line, s.col, m).bar(bar))?;
    Ok(p)
}

fn check_key(k: KeySignature) -> Result<KeySignature, String> {
    k.check().map(|_| k)
}

/// The number of fifths from C of a major key with this tonic, e.g. "Bb" → -2.
fn parse_tonic(w: &str) -> Option<i32> {
    let mut chars = w.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let base = match letter {
        'F' => -1,
        'C' => 0,
        'G' => 1,
        'D' => 2,
        'A' => 3,
        'E' => 4,
        'B' => 5,
        _ => return None,
    };
    let mut alter = 0i32;
    for c in chars {
        match c {
            '#' | '♯' => alter += 1,
            'b' | '♭' => alter -= 1,
            _ => return None,
        }
        if alter.abs() > 2 {
            return None;
        }
    }
    Some(base + 7 * alter)
}

pub(crate) fn clef_from_name(w: &str) -> Option<Clef> {
    Some(match w {
        "treble" => Clef::Treble,
        "bass" => Clef::Bass,
        "alto" => Clef::Alto,
        "tenor" => Clef::Tenor,
        "treble8vb" => Clef::Treble8vb,
        "percussion" => Clef::Percussion,
        _ => return None,
    })
}

/// The PTF word for a clef, as in `clefs treble bass`.
pub fn clef_name(c: Clef) -> &'static str {
    match c {
        Clef::Treble => "treble",
        Clef::Bass => "bass",
        Clef::Alto => "alto",
        Clef::Tenor => "tenor",
        Clef::Treble8vb => "treble8vb",
        Clef::Percussion => "percussion",
    }
}

pub(crate) fn base_name(b: BaseValue) -> &'static str {
    match b {
        BaseValue::Breve => "breve",
        BaseValue::Whole => "1",
        BaseValue::Half => "2",
        BaseValue::Quarter => "4",
        BaseValue::Eighth => "8",
        BaseValue::Sixteenth => "16",
        BaseValue::ThirtySecond => "32",
        BaseValue::SixtyFourth => "64",
        BaseValue::OneHundredTwentyEighth => "128",
    }
}

pub(crate) fn value_text(v: NoteValue) -> String {
    format!("{}{}", base_name(v.base), ".".repeat(v.dots as usize))
}

pub(crate) fn parse_value(w: &str) -> Option<NoteValue> {
    let base_txt = w.trim_end_matches('.');
    let dots = w.len() - base_txt.len();
    if dots > MAX_DOTS as usize {
        return None;
    }
    let base = BaseValue::ALL
        .into_iter()
        .find(|b| base_name(*b) == base_txt)?;
    let v = NoteValue::new(base, dots as u8);
    v.check().ok()?;
    Some(v)
}

/// "G major", "e minor" style name for a key with a mode, or a count ("2#", "3b", "0").
pub(crate) fn key_text(k: KeySignature) -> String {
    const MAJOR: [&str; 15] = [
        "Cb", "Gb", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#",
    ];
    const MINOR: [&str; 15] = [
        "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E", "B", "F#", "C#", "G#", "D#", "A#",
    ];
    let i = (k.fifths + 7) as usize;
    match k.mode {
        Some(Mode::Major) => format!("{} major", MAJOR[i]),
        Some(Mode::Minor) => format!("{} minor", MINOR[i]),
        None if k.fifths > 0 => format!("{}#", k.fifths),
        None if k.fifths < 0 => format!("{}b", -k.fifths),
        None => "0".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        for fifths in -7..=7 {
            for mode in [None, Some(Mode::Major), Some(Mode::Minor)] {
                let k = KeySignature::new(fifths, mode);
                let text = format!("global 1: | key {} |", key_text(k));
                let ast = parse(&text).unwrap();
                assert_eq!(ast.globals[0].cells[0].key, Some(k), "{text}");
            }
        }
    }

    #[test]
    fn values_round_trip() {
        for b in BaseValue::ALL {
            for dots in 0..=MAX_DOTS {
                let v = NoteValue::new(b, dots);
                if v.check().is_ok() {
                    assert_eq!(parse_value(&value_text(v)), Some(v));
                }
            }
        }
        assert_eq!(parse_value("4...."), None);
        assert_eq!(parse_value("3"), None);
    }

    #[test]
    fn reports_every_bad_line() {
        let errs =
            parse("part vln \"Violin\"\nvln 1: | C4:3 |\nvln 2: | C4 |\nglobal 1: | time 3/5 |")
                .unwrap_err();
        assert_eq!(errs.len(), 3);
        assert_eq!(errs[0].line, Some(2));
        assert_eq!(errs[1].line, Some(3));
        assert_eq!(errs[2].line, Some(4));
    }
}
