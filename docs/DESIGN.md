# Playford: Design

Playford is an open-source desktop notation editor (scorewriter) written in Rust. AI analysis, AI generation and accessibility are core features, not add-ons. It is also a complete editor for people who want to write most of their music by hand.

The guiding rule: **the human editor and AI agents use the same core, through the same API.** Anything a person can do with the mouse, keyboard or voice, an AI can do through the same commands, and the reverse.

Status: M1 complete; M2 in progress (§10). Not yet supported: nested tuplets. Last updated 2026-12-27.

---

## 1. Decisions so far

| Topic | Decision |
|---|---|
| Language | Rust |
| License | Open source. The crates so far (core, theory, io, ai, cli) are **MIT OR Apache-2.0**. The GUI app's license is decided when GUI work starts (see §11). |
| Platforms | The editor is native desktop only: no Electron, Tauri or other webview wrapper. The engine (core, theory, io, and `playford-session` for the text both the CLI and the browser show) also compiles to WebAssembly (`playford-wasm`, M3) for a "Try it" demo on playford.app; that crate is engine bindings only, and the name `playford-web` is kept for a possible web version of the GUI. |
| Interop | No Smoosic compatibility needed. MusicXML and MIDI cover interchange. |
| AI providers | Anthropic and OpenAI first, through a provider adapter trait; other providers added later as adapters. |
| Sequencing | Core and AI come first (M1, M2), then the engine in the browser for the website (M3), then GUI editing, rendering and playback (M4). |
| Events | One pitched event type with one or more notes, instead of separate Note and Chord types (see §3.1). |
| AI features | Modular: each feature is a plug-in built from shared pipeline stages (see §7.1). |
| Networking | Blocking HTTP for now (no async runtime), behind the `Provider` trait and a small transport layer so an async client can replace it for the GUI without touching features. |
| MCP | Our own small server over stdio (initialize, tools/list, tools/call), with the protocol kept apart from the tools so `rmcp` can replace it later. Built before our own AI plumbing, so outside agents can use Playford early. |
| Annotations | A general annotation layer in the score, saved in PTF; harmony spans are its first kind. Lyrics and other kinds come later through the same layer. |
| Default models | Mid-to-top tier per provider (Opus for Anthropic, its equivalent for OpenAI), configurable, with a per-run token cap that stops repair loops. |
| Local models | Through the OpenAI adapter with a custom endpoint (Ollama, llama.cpp), in M2. |

---

## 2. Core principles

1. **Every change is a command.** Examples: `set_duration`, `transpose_range`, `add_part`. Mouse, keyboard, voice and AI all issue the same commands. Nothing changes the score any other way.
2. **Every musical object has a stable ID.** Notes, chords, rests, measures, parts and annotations each get one. Analysis results, selection, screen-reader focus and AI edits all point to the same IDs.
3. **Commands leave the score valid or fail with a reason.** Bars always add up. A failed command returns a structured error that a human can read and a model can act on, and the score is untouched.
4. **Undo is built in from the start.** An AI edit is applied as a preview that the user accepts or rejects. Accepting it counts as one undo step.
5. **The core has no UI.** Everything can be tested from the command line. The GUI toolkit is a later, replaceable choice.

---

## 3. Data model

### 3.1 Structure

```
Score
 ├─ metadata (title, composer, …)
 ├─ Parts[]            (instrument, transposition, range)
 │   └─ Staves[]
 │       └─ Measures[] (shared measure grid across the score)
 │           └─ Voices[]
 │               └─ Events[]  (Rest | Pitched), each with a stable ID
 │                   └─ Notes[]  (Pitched only: 1 or more, each with its own stable ID)
 ├─ Global timeline    (time signatures, key signatures, tempo, rehearsal marks)
 └─ Annotation layers  (harmony layer, analysis results, comments), attached by ID or time span
```

A single note and a chord are the same type: a **pitched event** holding one or more notes. Duration, tuplet, stem, articulations and beaming belong to the event. Pitch, tie, accidental and notehead belong to each note. Adding a pitch to a note, or removing one from a chord, never replaces the event, so IDs held by analysis, ties, selection and AI edits stay valid. Removing the last note of an event turns it into a rest, which is then regrouped with its neighbours (§3.5).

The meaning of the music (the semantic model) is stored separately from where things appear on the page (the layout model). Analysis and AI only ever look at the semantic model.

### 3.2 Pitch

Pitch is stored as a **spelled pitch**: step (A–G), alteration (with room for double sharps and flats, and microtones later) and octave. It is never stored as a MIDI number. Spelling carries harmonic meaning: an augmented sixth and a dominant seventh can sound the same on a keyboard but are different chords. MIDI numbers are computed from the spelled pitch when needed.

### 3.3 Duration and time

Durations and positions are **exact fractions**, such as `3/8` or `1/12` for a triplet eighth note. Floats are never used. Tuplets are stored explicitly, both as the ratio and as the group they belong to. "Does this bar add up?" is then an exact check.

### 3.4 Stable IDs

IDs are opaque `u64` newtypes issued by a per-score counter and saved in the file. An ID is never reused within a score. Commands that create objects return the new IDs.

### 3.5 Bar validity without painful entry

The rule is that **empty space in a bar is rests**. Entering a note replaces part of a rest, and deleting a note leaves a rest behind. Every bar is therefore always full. The exceptions are explicit and marked on the measure:

- pickup bars (anacrusis)
- cadenzas or free-time bars
- deliberately irregular bars

Rests that Playford fills in are **filler**: after every edit they are regrouped by the meter's conventions. An empty bar gets one rest when a single value fits it; otherwise rests do not cross a beat, except a rest filling half the bar in meters with an even number of beats, four or more (4/4, 12/8); a whole beat gets one rest (dotted in compound meters); and within a beat each rest starts on a multiple of its own length. A pickup bar is counted from the end of a full bar. Rests a user or model writes on purpose are **explicit** and kept exactly as written; rests inside tuplets are left alone. A filler rest that comes out unchanged keeps its ID. A bar that holds only rests is a semantic fact; drawing it as a single bar rest (for example in 5/4) is the renderer's job.

The validator checks every invariant after each transaction. Property tests run random command sequences and assert that the score never ends up invalid.

### 3.6 Rebarring

Changing the time signature re-flows the music in regular bars into bars of the new length. Each staff and voice is flattened into one timeline and cut at the new bar lines. A note that crosses a bar line becomes tied notes (the first piece keeps the event's and notes' IDs; the last takes over any tie the note already had); explicit rests are split; filler rests are remade. Tuplets move as whole blocks; a change that would make one cross a bar line is refused. The range keeps its measure IDs and its number of bars, adding bars at its end only when the music needs more; empty bars are never invented or deleted. Key changes move to the bar where their old position now falls, or the next bar if it falls mid-bar. Pickup, irregular and free bars keep their length.

`write_event` and `set_duration` take a `split_at_barlines` option that uses the same splitting to continue a long note into the following bars as tied notes.

`insert_time` and `delete_time` re-flow music the same way after moving it (§10). Tied pieces are never merged back into one note when a later change lets them fit in one value: a tie may be written on purpose, so merging will be its own command, planned alongside fast entry.

### 3.7 Spanners (slurs first)

A spanner is a mark stretched between two points in the music: slurs first, later hairpins, ottava lines, pedal markings and trill lines. Ties are not spanners: a tie belongs to one note and always goes to the same pitch in the very next event.

- **Record.** A spanner has its own ID, a kind, and two ends. Each end is an event, optionally narrowed to one note of it. A slur over a bassoon line names events; a slur over the top of a chord progression on piano names the top notes, so the slur is drawn over the melody and not around the whole chords. This matches MusicXML, where slur ends sit on individual notes.
- **Between is derived, not stored.** The spanner covers everything on its staff from the start end to the stop end in time. Notes inserted or deleted inside it need no update.
- **Ends may be in different voices** of a staff, or on different staves of the same part (a slur from the right hand into the left). Not across parts.
- **Rules.** Both ends are notes or chords, and the start comes before the end, so a slur covers at least two events. Deleting an end event, or turning it into a rest, moves that end to the nearest remaining note or chord inside the slur in the same staff and voice, or removes the slur if none is left. Removing an anchored note keeps the slur, anchored to the event. Splitting an end event into tied pieces (rebarring, or a note continued over a bar line) keeps the start on the first piece and moves the end to the last. Slurs may nest and overlap, but no two slurs join the same ends. These rules are restored once at the end of each transaction.
- **Commands.** `add_slur` (ends given as events or notes, or as events plus a pitch), `remove_slur`, and `replace_slurs`, which states every slur with an end in some bars of some staves and voices (how PTF chunks apply them).
- **PTF.** `(` and `)` after an event's value mark event ends; after a note inside `< >`, note ends: `C5:4( D5:8 E5:8 F5:4)`, `<C4 E4 G4(>:4 <D4 F4 A4>:4 <E4 G4 C5)>:2`. Without IDs, marks pair like brackets within a staff and voice; a mark may carry the slur's ID (`(sp5`, `)sp5`), which pairs ends in different voices or staves and overlaps brackets cannot express. Details in `crates/playford-cli/docs/PTF.md`.
- **MusicXML.** Each end becomes a `<slur>` on its note (the chord's first note for an event end), numbered so that slurs of a part that overlap in time get different numbers.

### 3.8 Clef changes

A staff's opening clef belongs to the staff. Clef changes after it belong to the staff too, not to a voice, and are placed in time: a measure and an offset in it. A change applies to every voice of the staff from that point.

- **Where.** A change must sit where some voice of the staff has an event starting, since that is where it is drawn. It is never at the very start of the score (that is the opening clef), and it never restates the clef already in force.
- **Kept valid after every edit.** If the event it stood before is lengthened, deleted or moved, the change moves forward to the next event start in the bar, or to the start of the next bar; at the end of the score it goes. A change already at the place it moves to wins. A change that comes to restate the clef in force is dropped. Rests are regrouped freely, so tying a clef to an event (a filler rest's ID changes when it is regrouped) would lose it.
- **Structural edits.** Rebarring moves changes with the music, by time. Removing measures keeps the clef in force for the music after them, by adding a change at the start of the next bar if needed; removing the first bars can make it the opening clef.
- **Commands.** `set_clef` (at the start of the score it sets the opening clef), `remove_clef`, and `replace_clefs` (every change in a range of bars of a staff, for PTF chunks). The semantic diff reports clef changes added, removed and changed.

### 3.9 Annotations (harmony spans first)

An annotation is information about the music rather than music: harmony spans first, later lyrics and other kinds. Annotations have their own IDs (`a12`) and are kept in one table by kind; a new kind is a new variant with its own anchoring rules, its own commands and its own PTF lines.

- **Harmony spans** (§7.2) are placed in time across the whole score, not on a staff: a start and an end, each a measure and an offset in it (an end at a bar line belongs to the bar before it). They do not overlap. A span holds a chord symbol (`G7/B`, required), and optionally a Roman numeral (`V65`), the key it is read in (`G major`), a function (tonic, predominant, dominant, other), a cadence (authentic, half, plagal, deceptive), a confidence from 0 to 100, a short rationale, and the IDs of the notes it explains. Starts and ends lie on a fine grid (107,520 points per whole note, which every note value, dotted value and common tuplet falls on), so the lengths PTF writes stay small enough to read back. Symbols and numerals hold only the characters PTF's harmony lines read as one word. The symbol and numeral are text to the core; `playford-theory` reads them (for the voicer, MusicXML and the checks that a claimed chord is sounding).
- **Kept valid after every edit.** Spans are placed in time, so editing notes never moves them. Rebarring and inserting or deleting time in the whole score move them with the music, by time; inserting or deleting time in one voice does not. Removing measures cuts spans back to the bars that remain, or removes them. Inserting measures inside a span lengthens it. A span whose start or end falls past the end of its bar (after a bar is shortened) is cut back, spans left with no length are removed, a span that comes to overlap a later one is cut back to where the later one starts, and note IDs that no longer exist are dropped. These rules are restored once at the end of each transaction.
- **Commands.** `add_harmony` (refused if it would overlap a span), `set_harmony` (changes a span's content, keeping its place), `remove_annotation`, and `replace_harmony` (every span in a range of bars, for PTF chunks and AI output: spans that cross the range's edges are cut back to the outside, and new spans must lie inside it). Points are a bar and a beat; an end may be beat 1 of the bar after the last. The semantic diff and spoken diffs report spans added, removed and changed.
- **PTF.** Harmony lines, one cell per bar like global lines: `harmony 1-2: | {key G major} G=I:2 C=IV:2 | D7=V7:2 G=I:2 |`. Details in `crates/playford-cli/docs/PTF.md`.

---

## 4. Commands

### 4.1 Commands are data

Commands form one serializable Rust enum (`serde`). From that enum, `schemars` generates a JSON Schema, and that schema **is** the set of AI tool definitions. Because the UI and the AI use the same list, they cannot drift apart.

### 4.2 Addressing

A command can refer to notes in two ways:

- **by ID**, which is what the UI and screen reader use
- **by musical position**, such as `{part: "Violin I", measure: 12, beat: "3"}`, which is what a model naturally writes

Positions are resolved to IDs before the command runs. If a position is ambiguous or out of range, the command fails with an error explaining why.

Event and note IDs are interchangeable where the meaning is clear. A pitch command given the event ID of a one-note event acts on that note; given the event ID of a chord, it fails and asks for a note ID or pitch. A duration command given a note ID acts on the note's event.

### 4.3 Errors

A command either succeeds or returns a structured error with these fields:

- `code`, for code that reacts to the error
- `message`, a plain-language explanation
- `location`, the IDs or musical position involved
- `hint`, optional, for example "bar 12 has 1/8 left; use a shorter duration or split the note"

These errors go back to the model as-is during AI repair loops (see §7).

### 4.4 Transactions, undo and preview

- A **transaction** is a list of commands that succeeds or fails as a whole.
- The score is built from persistent data structures (for example the `im` crate), so taking a snapshot costs almost nothing. Undo and redo keep a stack of snapshots. No inverse commands are needed.
- Lengthening a note may only consume following rests by default; if notes are in the way the command fails with a hint. An `overwrite` flag gives the usual scorewriter behaviour of replacing them.
- An **AI preview** runs a transaction on a forked snapshot. The core computes a semantic diff between the current score and the fork: notes added, removed or changed, by ID. The UI shows the diff, and screen readers announce it. Accepting the preview swaps the fork in as one undo step.
- The **semantic diff** lists parts, measures, tuplets and events added, removed or changed, by ID, with before and after snapshots of each changed event and a readable position ("bar 3, beat 2"). Filler rests are invisible to it, so deleting a note is one removal and regrouping rests is no change. Positions are compared by measure ID and offset, so inserting a bar does not make later music look moved. Diffs serialize to JSON with their own schema, for models. Rejecting it throws the fork away.
- Several **candidate previews** can be open against the same score at once, for features that offer alternatives (§7.4). Accepting one discards the others. A preview whose base score has changed since it was made is out of date and cannot be accepted.

### 4.5 Fast note entry (editor, M4)

The editor will have a keyboard-driven entry mode for fast writing, comparable to the caret-based "speedy" and chord-input modes found in established scorewriters:

- A **caret** sits at a position (staff, voice, offset). The user picks a value with a key, then types letter names (A–G) or plays a MIDI keyboard. Each note is written at the caret, and the caret moves on by the note's length, crossing bar lines.
- The octave is the one nearest the previous note, with keys to shift it up or down.
- **Chord mode** adds pitches to the event just written instead of moving on: by letter, by MIDI key, or by interval ("add a third above").
- Single keys for accidentals, dots, ties, rests, tuplets and voice changes. A setting picks **overwrite** (the default) or **insert**, which pushes later music along and re-flows it into bars (needs rebarring, §10).
- **MIDI step entry:** pitches come from the MIDI keyboard and values from the computer keyboard. Spelling a MIDI note as a pitch uses the key and the harmonic context from the theory engine.

Every keystroke becomes ordinary commands. The caret and the input state (current value, voice, octave, chord mode) belong to the editing session: they are not part of the score and not in undo. Each entered note is one undo step. Each entry is announced with its verbal description (§8); caret entry is the main way to write music without seeing the screen, so it is built on the core's navigation operations.

What the core needs for this, built in M1: a caret type and "position after this event" navigation across bar lines (done: `Caret` sits at a staff, voice, bar and offset, steps forward and back by a length across bar lines, and finds the event sounding at it); commands that return the IDs they create (done); and inserting time, for insert mode (done: `insert_time` in one voice).

---

## 5. Text format (working name: PTF)

The text format is a compact, readable notation for the semantic model. It sits somewhere between ABC and LilyPond and converts both ways without loss. It serves three purposes:

1. it is what AI models read and write
2. it lets humans write test fixtures and CLI input
3. it gives readable diffs of scores

Requirements:

- One part and one range of measures can be written out on its own, so models can work in chunks.
- Note IDs are written only for chords; a single note shows just its event ID, which keeps melodic lines short.
- Bar lines are explicit and checked: the parser reports bars that don't add up, with their positions.
- IDs are optional. Output can include them (for edits) or leave them out (for generation).
- The grammar is small enough to describe fully in a system prompt.

MusicXML import and export and MIDI export (via `midly`) live in `playford-io` as separate converters. Playford's native file format is PTF with full IDs (`crates/playford-cli/docs/PTF.md`).

---

## 6. Music theory engine (`playford-theory`)

The engine is deterministic and does not use AI. It provides:

- the pitch-class content of every slice of time across all staves
- chord identification, with alternative readings ranked
- key and region estimates
- voice-leading checks: parallel fifths and octaves, voice crossing, spacing, unresolved tendency tones
- instrument range and playability data per instrument (the instrument table lives in `playford-core`'s `instrument` module, since `add_part` uses it for default staves and transposition; the engine uses its ranges)

Models are unreliable at counting pitches across staves. This engine therefore works out the **facts**, and the model does the **interpretation**. The same checks also grade what the model generates.

How it works (M2 phase B):

- **Slices.** A new slice starts wherever any note in any staff starts or stops, and at every bar line. Each sounding note keeps its note and event IDs, its concert pitch, whether it is struck there or held (tied notes are held), and its place in its chord. A **line** is one voice of one staff, or one place in that voice's chords counted from the top.
- **Chords** are read from the score's spelling, so C–E–G♯ is C augmented and C–E–A♭ is A♭ augmented over C. Every sounding name is tried as the root of 20 templates (triads, sixths, sevenths, sus chords, add9 and ninths). A reading scores for the tones it explains, loses for missing essential tones (a missing fifth costs little), unexplained notes and respellings, and gains for a root in the bass; once a reading explains every note, readings that do not are dropped. Absent roots are not tried. Readings give a symbol (`D7/F#`), the inversion, missing and extra tones, and a Roman numeral in the key of their region (`V65`, `bVI`, `viiø7`; in minor, the raised seventh is `vii°` without a sharp) An **applied chord** (a chromatic dominant, or a leading-tone chord, that moves at once to the diatonic chord it points to, other than the tonic) is read in that chord's key: A7 then Dm in C is `V7/ii`, F♯°7 then G is `vii°7/V`; spoken, the slash is "of". Only the plain resolution counts: an applied chord that moves elsewhere (a deceptive move, say) keeps its plain numeral, since telling what it was meant to do is a reading of intent better left to the model (§7.2).
- **Keys** are Krumhansl–Kessler profile correlations of how long each pitch class sounds, less a penalty for time spent on notes the signature writes plain but the key does not have (minor having both forms of its sixth and seventh). Without it a bare melody that dwells on its tonic triad's third and fifth fits the wrong key: G major's B and D make B minor, its C naturals notwithstanding. Accidentals the composer wrote cost nothing, so an applied chord's leading tone or a Picardy third does not count against the key. There is also a small bonus in the ranking for the key the signature names (only that key when the signature says major or minor, or either relative when it does not; the text says when the bonus decided a near tie). **Regions** come from bar-by-bar fits (each bar with half the weight of its neighbours) and a best path with a cost for each change of key, so a passing secondary dominant does not make a region but four bars in the dominant do; a region is at least two bars long, so a single chord is not a key of its own; and a region of at most two bars with no key signature of its own, whose chords all belong to the key around it (diatonic or applied), is a tonicization and is folded back into that key. The constants were tuned on small test pieces and will need tuning on real music.
- **Checks** (`playford analyze --rules`): parallel fifths and octaves (including in contrary motion), direct fifths and octaves in the outer lines, voice crossing, spacing over an octave between upper lines, an unresolved leading tone in an outer line of a dominant chord, an unresolved chordal seventh, augmented melodic intervals, leaps over an octave, and notes outside the instrument's range or comfortable range. Chamber music, up to an octet, is one texture: every part's lines are checked against every other, and the outer lines are the highest and lowest sounding (a soloist over a piano is the top line, the piano's right hand an inner one; a wind quintet's horn is checked with the woodwinds). A score of more than eight parts is checked by sections of one instrument family, since doublings across families are orchestration. A score can name its own groups instead (`set_check_groups`, PTF's `groups` line), for groupings neither default fits, such as a piano trio whose piano accompanies a violin-and-cello duo; parts it leaves out follow the default. A note only has to resolve once the harmony moves to another root. Every check can be turned off. Hints about lines that are awkward rather than wrong (a leap of a seventh or a diminished octave, `awkward_leap`) are off unless asked for (`--on`), and come back as information, not warnings.

Follow-ups:

- **Arpeggiated textures.** Readings over a window (a beat or a bar), where a single slice holds only one or two notes. Harmonic analysis (§7.2) is where the model reads such textures and separates chord tones from passing notes; windowed readings give it candidates to choose from and let the validator check its claims there, and they give `playford analyze` an answer without AI.
- **Key-change sensitivity.** How readily regions change key (`CHANGE_COST`, `REGION_BONUS` and `NEIGHBOUR` in `key.rs`) was tuned on three small pieces. Tune it against a corpus of analyzed music, and consider making it an option, since a model or a user may want a finer or a coarser reading.
- **Minor.** Per-bar regions in minor that tell the harmonic from the natural form.

---

## 7. AI features

Every AI feature works the same way: the model receives the relevant part of the score (text format plus computed facts) and returns annotations, commands or, for import, a new score. Commands always arrive as a preview transaction, never as a direct change. The features below are separate, but they are all built from the same parts.

| | Harmonic analysis | Harmonic generation | Part / full-score generation | Suggest a few measures | PDF import |
|---|---|---|---|---|---|
| Input | Existing music | Existing music and/or a harmony skeleton | **A user prompt**, plus optional existing material | Score so far, cursor position | PDF or images of a printed score |
| Prompt | Generic system prompt | Generic system prompt; no user prompt required | User prompt required | Generic system prompt; optional hint ("more energetic") | Generic system prompt |
| Output | Harmony layer (annotations) | Harmony layer, optionally realized as voiced chords | New notes: melody, rhythm, texture, orchestration | 2–4 measures, offered as 2–3 alternatives | A new score, with low-confidence spots flagged |
| Scope | Selection or whole score | Selected measures or whole score | One measure, a range, one part, or a full score | After the cursor or at the end of the score | Whole document, page by page |

### 7.1 Feature architecture

AI features are **modular by design**. Each feature is a plug-in to `playford-ai`, built from shared pipeline stages. Adding a feature should mean writing a new combination of stages and a prompt, not a new pipeline.

A feature declares:

- **inputs:** which part of the score it reads (selection, range, whole score, context before the cursor) and any external input such as images
- **context builders:** which facts it needs from the theory engine (slices, candidate chords, key regions, ranges)
- **prompt:** a system prompt template plus an optional user prompt
- **output kind:** annotations, a command transaction, several candidate transactions, or a new score
- **checks:** which validators run on the output (parser and bar totals, ranges, plan conformance, voice leading)
- **repair policy:** how many repair rounds, and what to do when they run out

The shared stages are: gather context → call the provider → parse → validate → repair → preview. Features are listed in a registry, so the CLI, the MCP server and later the GUI can list them and run them without code specific to each one. User-defined features, such as a custom prompt over an existing pipeline, can come later through the same registry.

### 7.2 Harmony layer (shared by analysis and harmonic generation)

The harmony layer is an annotation layer of **harmony spans**. Each span has:

- a time span, given as start and end positions and optionally the IDs of the notes involved
- a chord symbol and a Roman numeral relative to the current key
- its function (tonic, predominant, dominant, …), the key or region, and cadence markers
- a confidence value and a short rationale (for analysis)

**Harmonic analysis** goes from the score to the harmony layer:

1. The theory engine slices the score and finds candidate chords.
2. The model receives the text format (with any chord symbols already in the score taken out, so they do not sway its reading), the slices and the candidates. It chooses readings, separates chord tones from non-chord tones, places modulations and cadences, and explains its choices.
3. The result is validated against the slices; for example, a claimed chord must match pitches that are actually sounding. It is then stored as annotations, which can be read as text and are announced to screen readers.

**Harmonic generation** goes from the score (and constraints) to the harmony layer, and optionally on to notes:

1. **Progression:** the model proposes harmony spans for the target measures. It works from any existing melody or bass, the key and the style setting, using a generic system prompt. No user prompt is needed.
2. **Realization (optional):** the harmony is voiced into the chosen staves, such as a piano accompaniment or SATB parts. Realization can use the model, the deterministic voicer, or the model checked by the deterministic voice-leading rules.
3. Output is a preview transaction (annotations plus any notes).

**Ensemble harmonization** generalizes realization from the voicer's fixed shapes (a keyboard or four SATB voices) to any ensemble: a solo instrument with piano, a wind or brass quintet, a string trio, a band. It sits between harmonic generation and part and full-score generation (§7.3), which need the same machinery with more freedom.

1. **Instruments know their ranges.** Each part's instrument (or its name) maps to a comfortable and an extreme range at concert pitch, from a built-in table of common instruments; a part may override it. Transposition is already in the model.
2. **The voicer writes any number of voices.** A texture is a list of lines, each a staff and voice with a **role** (bass, inner, top, or fixed: music already there, such as the melody) and a range. A keyboard staff can hold several voices as chords. The costs generalize: with fewer than four sounding voices, tones are left out in order (fifth first, never the third or a seventh); with more, doublings follow priorities (root, then fifth; never the leading tone or a seventh), the bass may be doubled at the octave, unisons are allowed, and spacing keeps wide gaps at the bottom.
3. **Fixed lines are part of the search.** The melody's notes are given, not chosen: candidates must fit around them, and motion against them is scored and checked (parallels, crossing, doubling the melody's leading tone), so the accompaniment no longer crosses or doubles it carelessly.
4. **Parts come and go.** A line can rest for some spans (tacet), so the number of voices changes over the piece, and entries and exits are scored as motion.
5. **The model arranges; the voicer realizes.** The model's answer gains a plan: which part takes which role in each passage, where parts rest, and how dense the texture is, along with the chords. The deterministic voicer turns that into notes within the ranges that pass the voice-leading rules, and failures go back for repair as before. Rhythmic patterns other than held chords (repeated, broken, Alberti) are written by the voicer; with `realize: "model"` the model writes the voicing itself, in any texture, and the same rules check it: what they find goes back for repair once, and what the model keeps is reported.

Analysis and generation share the harmony-span types, the theory engine, the validation and most of the prompt scaffolding. They differ in direction: analysis reads notes and produces harmony; generation produces harmony and, optionally, notes.

### 7.3 Part and full-score generation

This feature writes new music from a **user prompt**, for example: "a 16-bar Irish-style jig for fiddle and guitar in D," or "write a cello countermelody under bars 9–24," or "a 3-minute string quartet slow movement in ABA form." It is a separate feature from harmonic generation: it creates melody, rhythm, texture, orchestration and form, not just chords.

**Scopes:**

- **Measure or range:** fill or replace selected measures in the existing parts.
- **Part:** add or rewrite one part against the existing parts (a countermelody, bass line, drum part or descant).
- **Full score:** create the instrumentation, form and all parts from nothing.

**Pipeline** (plan, then realize, validate and repair):

1. **Plan.** The model turns the prompt into a structured **score plan**: instrumentation, form and sections, length, meter, tempo, key scheme and a section-by-section harmonic outline. The harmonic outline uses the same harmony-span types as §7.2. For partial scopes, the plan is limited to the target region and takes in the existing context. The user can see and edit the plan before notes are written (optional step).
2. **Realize.** The model writes text-format music in chunks, one section at a time (all its parts in one answer, so they fit each other; one part at a time remains an option for large ensembles). Each chunk receives the plan, the previous bars and the parts that already exist at that point, so voices fit together. Each chunk is small enough that the model can get bar arithmetic right.
3. **Validate.** For each chunk, the parser and the command validator check syntax and bar totals, the theory engine checks instrument ranges and playability, and generated harmony is compared with the planned outline. Style-dependent checks, such as voice leading, are configurable.
4. **Repair.** Structured errors go back to the model with the chunk. Repair attempts are limited, and if a chunk still fails, the user gets a clear message instead of a partial score.
5. **Preview.** The whole result is one preview transaction. The user accepts or rejects it as a unit. Later, per-part or per-section accepting can be added.

**Reuse:** the plan's harmonic outline is a harmony layer. Generated music can therefore be checked by the analysis engine afterwards: "does what was written match what was planned?"

### 7.4 Suggest a few measures

A writer's-block helper. It reads the whole score so far and offers 2–4 measures that continue the music from the cursor or the end of the score, in the existing parts and style. No user prompt is needed; an optional hint such as "more energetic" or "move toward the relative minor" can steer it.

- It reuses the generation pipeline of §7.3 at the measure-or-range scope, with a continuation prompt and context focused on the material just before the insertion point (motifs, harmonic rhythm, texture).
- It returns **2–3 alternatives** as candidate previews (§4.4). The user auditions them and accepts one or none.
- The harmony layer and theory engine supply the current key, harmonic direction and instrument ranges, so the suggestions fit what is already there.

### 7.5 PDF import (optical music recognition)

AI-assisted import of printed or scanned scores into an editable score. Reading notation from images is error-prone for both classic OMR software and vision models, so the design assumes errors and puts review first.

1. **Recognize.** Each page is read with a vision-capable model and transcribed into the text format, one system or page at a time. A classic OMR engine may be added as a first pass whose output the model corrects (see §11).
2. **Validate and repair.** Bar totals, part consistency across systems, and key and time signatures give strong signals for errors. Bars that don't add up go back to the model with the page image in a repair loop.
3. **Flag uncertainty.** Spots the model is unsure about, and bars it could not repair, are stored in an **import-review annotation layer**, attached by ID.
4. **Review.** The result opens as a new score. The user steps through flagged spots next to the source image, with screen-reader descriptions of each one, and fixes them with normal commands.

### 7.6 Provider abstraction (`playford-ai`)

- A `Provider` trait covers chat with tool use, structured (JSON) output, streaming (not yet; the trait is blocking for now) and **image and PDF input** (needed for §7.5).
- Anthropic and OpenAI adapters come first. Differences in tool-calling formats are hidden behind the trait.
- Prompts, tool schemas (generated from the command enum) and the generate→validate→repair loop do not depend on the provider.
- API keys come from the OS keychain or environment, never from score files.
- Every AI interaction is logged locally (prompt, response, resulting transaction) for debugging and to reproduce results.

### 7.7 External agents (MCP)

`playford` (the CLI package) can also run as an MCP server and expose the command set, the text format and the registered AI features. Any MCP-capable agent can then work on a score through the same validated API. This also makes it easy to test AI workflows before the GUI exists.

---

## 8. Accessibility

The concrete AI-assisted features are still being worked out with people who would use them. The **foundations** are decided now, because they are expensive to add later:

- **Describing any selection in words is a core function** in `playford-core`: the score, a range of bars on some staves, an event, a note, or a caret. It does not depend on rendering. Pitches and values are spelled out in words ("C sharp 5, dotted quarter"), because screen readers do not all read ♯ and ♭ well; transposing parts are described at written pitch unless concert pitch is asked for. A full description puts the place first: "Bar 12, beat 3, Violin I: C sharp 5, dotted quarter, tied". When stepping through the music, a brief description says what the event is first and then only what changed (part, staff, voice, bar, and the beat unless the step was to the very next event): "D 5, quarter, bar 13". Two verbosity levels for now, brief and full, in an options struct that custom terms (British note names, say) and more levels can join later. Each description is also available taken apart, as JSON with IDs, for code and models.
- **Every structure can be navigated without a visual display.** Next and previous event, voice, staff, part and bar, the start and end of a bar and of the score, are all core operations on IDs; filler rests are stops like any event, because that is where the next note is written. Moving to another staff, part or voice lands on the event sounding at the same moment. Rehearsal marks will join when the model has them.
- **AI previews have spoken diffs.** A pending AI edit can be summarized in words before it is accepted (done: `describe_diff` says briefly what kinds of things change, how many, in which bars and parts, and in full adds a sentence per change, at written pitch unless concert is asked for; `--words [brief|full]` on `run` and `apply`, and `changes` in the shell).
- **Descriptions of bars come a bar at a time.** A full description of bars is a list of pieces, one a bar (`describe_bar_chunks`); the CLI prints a bar to a line, so a reader can go line by line or stop between bars. As JSON each bar is its own piece at either verbosity (`describe_bar_pieces`), tagged with its bar number, measure ID, start in whole notes and start in seconds at the score's tempo marks (`Score::bar_starts`, quarter = 120 with none), so playback can read along and a brief reading can still go a bar at a time. `describe --full` with no bars reads the whole score this way. Chord symbols are said with their quality in words ("D minor 7", not "D m7").
- **The GUI reads by focus, not by what is in view.** As far as we know (still to be checked with blind musicians), screen reader users move a cursor and the view follows it; speaking whatever scrolls into view would be noise. The GUI will build on the core's descriptions and navigation:
  - moving the cursor says briefly where it lands, as the shell does now;
  - a "read what is on screen" command describes the visible bars (a range, so no new core work);
  - **say all** reads on from the cursor a bar at a time, scrolling the view along; any key stops it and leaves the cursor where reading stopped. It uses the per-bar pieces above.
- **The GUI toolkit must support AccessKit**, Rust's cross-platform accessibility layer. This is a hard requirement.

Candidate AI-assisted features to discuss with users:

- asking questions about the score in plain language ("what's the cello doing around bar 40?")
- entering and editing by voice, mapped to the same commands
- talking-score style audio descriptions
- summaries of dense passages
- braille music export
- adjustable verbosity and custom terminology for descriptions: octaves said only after a leap (as braille music marks them), harmony on or off, reading one part at a time or every part a bar at a time
- how Roman numerals should be spoken. Their case (major or minor) is lost in speech, so "vi" and "VI" would sound alike. For now the number is said in words and the quality after it, as a chord symbol says it: "vi" is "six minor", "VI" is "six", "vii°7" is "seven diminished 7", "ii65" is "two minor 6 5", "V7/V" is "five 7 of five". Whether this suits blind musicians, or they would rather hear "minor six" or the letters, is to be checked with them; it is one function (`numeral_words`) to change.

---

## 9. Crate layout

```
playford/
├─ crates/
│  ├─ playford-core     model, IDs, commands, validation, transactions, undo, descriptions, navigation
│  ├─ playford-theory   pitch-class slicing, chord ID, key estimation, voice-leading and range checks
│  ├─ playford-io       text format (PTF), MusicXML import/export, MIDI export, native file format
│  ├─ playford-session  a score being worked on, and what Playford says about it: errors, diffs, descriptions, moving, voicing, undo (shared by the CLI and the wasm crate)
│  ├─ playford-wasm     (M3) the engine as WebAssembly, for the website's demo; not published
│  ├─ playford-ai       Provider trait and adapters, prompts, tool schemas, analysis/generation pipelines
│  ├─ playford-cli      CLI and MCP server (the package is named `playford`, for `cargo install playford`)
│  ├─ playford-render   (M4) engraving and layout
│  ├─ playford-audio    (M4) playback
│  └─ playford-app      (M4) desktop GUI
└─ docs/
```

`playford-core` depends on nothing else in the workspace. Each crate may only depend on crates listed above it. `playford-wasm` depends only on core, theory, io and session: never on ai (network, keys) or cli (files). Text both it and the CLI print lives in `playford-session`, not in the CLI; `playford-session` does no file, network or terminal access, so it compiles to WebAssembly too.

---

## 10. Milestones

**M1: Core.** Data model, IDs, command enum and validation, transactions and undo with snapshots, semantic diff, text-format parser and writer, verbal descriptions and navigation, and a CLI to load, run commands, print and save. Property tests check that the score always stays valid.

Done so far: model, IDs, commands and schema, validation, transactions, undo, previews, property tests, tuplets (create, remove, and editing inside them; nested tuplets are not supported yet), rest normalization (§3.5), rebarring (§3.6), the semantic diff (§4.4), and PTF (`crates/playford-cli/docs/PTF.md`): parsing, loading and writing whole documents with or without IDs, and saving and loading the native file format losslessly, and applying chunks to an existing score as a transaction of `replace_bars` commands; the CLI (`playford new/show/run/apply/check/describe/export/schema`, and `playford shell` for interactive editing with undo and previews, and for reading and moving through a score); **clef changes** anywhere in a staff, including mid-bar and inside tuplets (§3.8), in commands, PTF, chunks and MusicXML; **slurs** (§3.7), including slurs over single notes of chords and across voices and staves of a part, in commands, PTF, chunks and MusicXML; **MusicXML export**, brought forward from M2 so scores can be checked in other notation programs before Playford can draw them (export covers everything the model holds and writes written pitch for transposing parts, with accidentals and simple beaming by beat worked out for the reader; its output is checked against the MusicXML 4.0 schema; it cannot carry the difference between explicit and filler rests, or IDs); and **MusicXML import** (`playford import`), which reports everything musical it could not keep with its part, bar and line, and with `--strict` refuses any loss (the rules are in `playford-io`'s `musicxml` module docs). Import is tested by a property that any score exported and imported again is unchanged, by damaged files that must never crash it, and against a corpus of real files kept outside the repository (every one of the 166 files in the LilyPond MusicXML test suite imports, with its losses reported). Import follow-ups: compressed `.mxl` files, timewise files, and the notation features the loss reports rank highest (lyrics, articulations and technical marks, dynamics and hairpins, grace notes, repeats and endings; dynamics, articulations, ornaments and grace notes are planned for M5), each added to the model with its PTF syntax so PTF always holds everything the model does. **Swing** (noted 2026-12-27): the model has no swing yet, so a swung style can only say so in a tempo mark's words (`compose` wrote "Hornpipe, with a lilt (swung eighths)"), which MusicXML export writes as text that no player acts on, and MIDI export plays straight. To add: swing as a playback setting on tempo marks (the note value swung and the ratio, as in MusicXML 4.0's `<sound><swing>`), with its PTF syntax, MusicXML export and import, and MIDI export playing it; then `compose` can set it instead of writing it in words. **Verbal descriptions and navigation** (§8): descriptions of the score, bars, events, notes and carets in words and as JSON, navigation by ID, and the caret for fast entry (§4.5), with `playford describe` and reading and moving commands in `playford shell`; a property checks on random scores that stepping visits every event of every voice in order, that moves to another staff or voice land on the event sounding at that moment, and that every description succeeds. **Insert and delete time** (`insert_time`, `delete_time`): add or remove a stretch of time at a point in one voice or in the whole score, moving the music after it and re-flowing it through the bars the way rebarring does, so notes that come to cross a bar line become tied notes. The bar grid stays put (time signatures, keys and bar kinds keep their bars); inserted time that pushes music past the end adds bars, and deleted time leaves rests at the end. A point or span that would cut through a note, chord, explicit rest or tuplet is refused with a hint, and tuplets may not come to cross a bar line. In the whole score, clef changes move with the music. Tied pieces are not merged back when they come to fit in one value, as in rebarring (§3.6). **Structural changes in PTF chunks** (`crates/playford-cli/docs/PTF.md`): a chunk may insert bars (`new` in a global cell) and add bars past the end, add parts, change time signatures, keys and bar kinds (each change lasting to the chunk's end), and move events between staves, voices and bars by their IDs; these become ordinary commands (`insert_measures`, `add_part`, `set_time_signature`, `set_key_signature`, `set_measure_kind`, and moves in `replace_bars`) that run before the music in the same transaction. A property checks that random structural chunks are refused or apply cleanly, leaving the bars outside the chunk unchanged.

M1 is complete.

**M2: Theory and AI.** The theory engine; MIDI export; the provider trait with Anthropic and OpenAI adapters; the feature registry; harmonic analysis; harmonic generation; part and full-score generation; suggest a few measures; and the MCP server. All of it can be used from the CLI. PDF import (§7.5) comes after M4. In order:

- **A. Foundations.** An instrument table (ranges, comfortable ranges, transposition, default clefs, General MIDI program), named by `add_part` (done: 51 instruments and voices, matched by ID, name or alias and, failing that, by part name; `add_part` and `playford new` take staves and transposition from it; `playford instruments` lists it); tempo in global cells (`tempo 4=120`) with its command, description and MusicXML (done: `set_tempo`, marks at the start of a bar with optional text, carried through removing bars and rebarring, in PTF, chunks, descriptions, diffs and MusicXML both ways); MIDI export (done: `playford export -o x.mid` or `--format midi` writes a format 1 file with a conductor track of time, key and tempo, and one track and channel per part with its General MIDI program, notes at concert pitch with ties joined; no dynamics yet, so every note has the same velocity); spoken diffs of previews (§8, done). Each instrument also has its sound in MusicXML's standard list (`strings.violin`): MusicXML export writes it and a `midi-instrument` with the General MIDI program and the MIDI export's channel, for a part whose instrument the table knows, so other programs recognize and play the instrument; import uses the sound for an instrument name the table does not know. Phase A is complete.
- **B. Theory engine** (§6): slices with event IDs, chord identification with ranked readings, key and region estimates, voice-leading checks (common-practice rules by default, each one can be turned off) and range checks, shown by `playford analyze` as text or JSON (done: `playford analyze` with `--bars`, `--off`, `--slices`, `--json` and `--rules`; tested on pieces with known answers, by a property that every note of any score sounds in slices for exactly its length, on the 166-file MusicXML suite, and for speed, 2,000 bars of four parts in about a tenth of a second). Phase B is complete. When its output pipe closes early (`playford analyze x.ptf | head`), the CLI exits quietly.
- **C. Annotation layer**, with harmony spans as its first kind (§7.2): IDs, commands, PTF syntax, descriptions and diffs; and a deterministic voicer that realizes spans in chosen staves. (Done so far: the annotation model with harmony spans (§3.9), `add_harmony`, `set_harmony`, `remove_annotation` and `replace_harmony`, spans kept valid through every edit (rebarring and whole-score time move them, removing bars cuts them back), the validator, the semantic diff and spoken diffs, and harmony lines in PTF, in whole documents, saving and chunks. Tested by unit tests and by the random-edit properties, which now add and replace harmony: every edit leaves the score valid and undoable, saving and loading is lossless, and writing and applying a chunk changes nothing. MusicXML chord symbols both ways: each span's symbol becomes a `<harmony>` above the top part, at written pitch for a transposing part, with N.C. where harmony stops, and import reads them from any part, reporting kinds Playford cannot hold; checked against the MusicXML 4.0 schema with every quality, and by the round-trip property. Descriptions say the harmony: each bar names its spans and where they start (with roman numeral, key and function in full descriptions), ranges and the score give counts. `playford analyze --write` saves the engine's chords as spans over the bars analyzed (with `-o` and `--dry-run`), each with its Roman numeral, key and the notes it explains; a span already there with the same times and symbol is kept with everything written on it, so writing again changes nothing. Points off the grid (unusual tuplets) move to the nearest grid point. Tested by a property that the chords of any score can be written and rewriting is a no-op. Since the engine reads slice by slice, passing notes give spans of their own (Gadd9 for a passing A); windowed readings (§6 follow-ups) and the model's analysis (§7.2) are what will merge them. The deterministic voicer (`playford_theory::voice`, `playford voice`): four voices, searched as a whole progression for the cheapest path (motion, parallel and direct fifths and octaves, overlaps, unresolved sevenths and leading tones, tones left out, doublings, ranges), with weights that follow the rules turned off; realized as one chord held for each span, tied over bar lines, as a keyboard part (three voices above the bass), as two staves of two voices, or as four one-staff parts. Chord changes go on sixteenths; spans that move are counted, and symbols it cannot read are left as rests and listed. It refuses a staff with music in a voice it does not write. The checks run on the result. Its pieces (candidates, costs, the search, the texture and the realization) are separate, so that a model's voicings can be scored and checked by the same code (§7.2). Tested on a cadence and a progression whose four-voice realization the checks pass, and by a property that the harmony of any score can be voiced into a piano either way. Phase C is complete.)
  - Voicer follow-ups, in order: (1) harmonizing a melody: keep the top line as written and voice the rest below it, with the melody's notes between chord changes treated as passing tones; refuse a melody staff with more than one voice. (2) Harmony across a full score: more than four voices, doubling and spreading the voices over the parts of an ensemble by instrument range. (3) Rhythmic patterns (repeated chords, broken chords, Alberti bass); the model can be more inventive than these (§7.2). (4) Instrument ranges for four-part textures instead of choir ranges, and a span's notes set to the notes voiced for it (they are dropped now, since the notes they named are replaced).
- **D. MCP server** (§7.7): commands, PTF chunks, descriptions, navigation, previews and theory facts (done: `playford mcp`, our own stdio server speaking protocol versions 2024-11-05 to 2025-11-25, with `initialize`, `ping`, `tools/list` and `tools/call`; the protocol module knows nothing of scores and serves any `Server`, so `rmcp` can replace it by implementing its handler over that trait. Fourteen tools: `guide` (a workflow, the PTF format, the command schema, the checks, the instruments), `new_score`, `show_score`, `describe`, `navigate`, `edit`, `apply_chunk`, `previews`, `undo`, `check_score`, `analyze` (and writing chords), `voice`, `export` and `import_musicxml`. Scores stay open for the session with their undo history and previews; every change is saved at once, previews when accepted, and a file changed on disk is read again. Since undo ends with the session, each file is copied as it was to a backup folder before its first save in a session (kept 30 days), and the tools that rewrite files are marked destructive. Files are confined to the `--root` folder (no `..`, no symlinks out, fixed extensions), and every write goes through a handle opened on that folder (`cap-std`), so a folder swapped for a link between the check and the write cannot send it outside. A panicking tool returns an error instead of ending the session. Tested by driving the binary over stdio. Not yet: MCP resources and prompts, and the AI features, which come with phase E.)
- **E. AI plumbing** (§7.6): the `Provider` trait, Anthropic and OpenAI adapters (with custom endpoints for local models), keys from the environment or keychain, local logs, mock and record-and-replay providers so tests never call an API, the feature registry and pipeline stages, and `playford ai list/run`. Features are also exposed over MCP. The AI-facing PTF guide and tool descriptions state that a tempo's beat is a note value independent of the meter, with a 6/8 example (`4.=60`, not `4=60`), so a model does not read it as the meter's beat. (Done: `playford-ai` has a provider-neutral request and response (text, images, PDFs, tool calls and results, an optional output schema, effort) and a blocking `Provider` trait. The Anthropic adapter uses the official Rust SDK (`anthropic`, async, run on a runtime of its own behind the blocking trait), defaults to `claude-opus-5-6` with effort set explicitly, and turns on server-side refusal fallbacks (`fallbacks: "default"`); provider-specific blocks such as thinking come back as opaque parts and are sent back unchanged, and conversations only ever grow, as the model's history check requires. The OpenAI adapter speaks Chat Completions over `ureq`, defaults to `gpt-6.2-sol`, and with `--base-url` talks to local OpenAI-compatible servers (no key needed, no OpenAI-only parameters); it retries 429 and 5xx answers. Keys come from `PLAYFORD_*_API_KEY` or the provider's own variable, then a per-user settings file of `NAME=VALUE` lines (`env` in the user's configuration folder, or `PLAYFORD_ENV_FILE`; only Playford's own variables, never read from the current folder), then the system keychain (`playford ai login/logout`); for Claude the SDK also finds `ant auth login` profiles. A provider's keys go only to that provider: a custom base URL needs the provider named, gets only `PLAYFORD_BASE_URL_API_KEY`, and gets it over plain HTTP only on this machine. Every call and every run's outcome is a JSON line in a file per day under the local data folder (`PLAYFORD_LOG_DIR`, `PLAYFORD_LOG=off`), readable only by the user and kept 30 days (`PLAYFORD_LOG_DAYS`); logs and cassettes are never written through a link or a hard link, and a file found readable by others is made private; keys are never logged. `--record` and `--replay` (or `PLAYFORD_RECORD`/`PLAYFORD_REPLAY`) save and answer from cassettes; a scripted provider serves unit tests. A `Session` keeps each run to a token budget (200,000 by default), logs, and turns a request for JSON into generate → validate → repair, sending a bad answer back with what was wrong up to twice and retrying answers the provider rejected against the schema. The feature registry started with one feature, `ask` (a question about the score or some bars, answered with the score's description, its PTF and Playford's analysis as context, under a shared preamble that explains PTF and the tempo rule). `playford ai list/ask/run/login/logout/status`; a feature that proposes a change only previews it unless `--apply`, or saves it with `--proposal` for `playford run`. MCP gains `ai_features` and `ai_run` (changes as previews unless `apply`), offered only with `playford mcp --allow-ai` and kept to a session budget (`--ai-budget`, 1,000,000 tokens by default); `ai_run` is marked open-world. A security review after this phase also bound keys to their providers, made MCP exports refuse to replace files without `overwrite`, checked that links inside the root lead to files of the expected kind, bounded file reads before parsing, made MusicXML import linear (line numbers came from a rescan of the file per note), and escaped file names in CLI output. Model text is stripped of control characters before it reaches a terminal. Tested with the SDK's mock transport, a local HTTP server, cassettes and the scripted provider; no test calls a real API or reads the keychain. Both adapters stream their replies (Claude's through the SDK's stream accumulator, OpenAI's as server-sent events gathered into one reply, with time limits on connecting and on the reply starting rather than on the whole call), so long answers are not cut off. `--verbose` (`-v`) on `playford ai ask` and `ai run` shows a run as it happens, on standard error: each call, the model's thinking (summarized, for Claude: asked for only then, since it changes what is shown, not what is billed; reasoning, for local servers that stream it) and its answer as they stream in, the tokens of each call, and every answer sent back for repair with why. Model text is escaped for the terminal as everywhere else. The provider trait gained `complete_watched` for this; replayed runs give each answer whole. Not yet: tool-use loops inside features (the types carry tool calls, but no feature uses them), and a prompt cache layout, which matter once features send large scores repeatedly.)
- **F. Features:** harmonic analysis, harmonic generation, ensemble harmonization (§7.2), suggest a few measures, then part and full-score generation. (Done so far: harmonic analysis, the `harmony` feature. The model gets the score's description and its PTF without any chord symbols already written in (so they cannot sway it), the engine's analysis and a table of every slice with its sounding pitches and the engine's best readings, under a system prompt that asks for an analyst's reading in a chosen style (`style`, common practice by default; `notes` for anything it should know): harmonic rhythm rather than a chord per slice, non-chord tones folded into their chord, applied chords by target, modulation versus tonicization, cadences. It answers as JSON, a span per chord in time order, each lasting until the next, with symbol, numeral, key, function, cadence, confidence, a one-sentence reason and an `implied` flag, or `N.C.`. The answer is validated before anything is proposed: bars in range, beats in their bar, spans in order and starting at the first bar, symbols Playford can read, keys, and that every essential tone of each claimed chord sounds inside its span unless it is marked implied; failures go back for repair. Each span's notes are those it explains. The result is one `replace_harmony` over the bars analyzed, shown as a preview with a line per chord and where it differs from the engine, effort high. Tested with the scripted provider and a replayed CLI run. Harmonic generation, the `harmonize` feature: the model gets the score (chord symbols in the target bars taken out), and a table of what already sounds outside the staves being written, at each change, and writes a progression in a chosen style (`style`, `notes`). Its spans use the same format and place checks as analysis; in addition, notes already in the music that sound at a chord's start or for more than half of it must be chord tones unless the span sets `dissonance` (a suspension, appoggiatura or pedal). The chords are then voiced by the deterministic voicer into the target (`into`: a two-staff part, keyboard or `texture: chorale`, or four one-staff parts; by default the one empty two-staff part), and a chord it cannot voice, or one off the sixteenth grid, goes back for repair. The voiced notes are written by default (`voice: false` writes only the symbols); a target with notes in those bars is refused unless `replace: true`, before anything is spent. The result is one transaction, the `replace_harmony` and the voicer's `replace_bars`, and the preview lists what the voice-leading checks find in the voiced staves. Ensemble harmonization, steps 1 to 3: instrument ranges (`playford_theory::instrument`, comfortable and extreme ranges for the common instruments and voices, looked up by a part's instrument or name as players write them); a voicer of any number of voices up to eight (`Texture::for_parts`: a two-staff part takes four voices as a keyboard or chorale, any other part one in its instrument's comfortable range, or by clef when the instrument is unknown; voices ordered low to high by their ranges; voices in one hand never share a pitch); and fixed lines: the other staves' music (by default every staff the texture does not write) is sampled at each chord's start, counts toward the chord's tones and doublings, is followed for parallels, and a line above the middle of the texture is a melody the voices stay under, with the outer-voice and leading-tone rules applied to it rather than to the top written voice. `playford voice`, the `voice` tool and `harmonize` all take any parts. Step 4, tacet lines: a part of the texture can rest for some bars (`--rest "Oboe: 5-8"`, `rests` in the `voice` tool and in `harmonize`, which tells the model who sits out). A chord says which voices rest, its candidates are built over the voices sounding, and the lowest voice sounding takes the bass. A chord held into or out of a rest is split there, and a voice that keeps its pitch across the split is tied. Motion follows each voice to itself, the bass being whatever sounds lowest; a voice that stops on a seventh, or on the leading tone at the top, counts as leaving it unresolved. A voice coming in is scored only on where it sits in its range, since the search does not remember where it last played. Tested on a wind quintet with the bassoon and oboe sitting out, a held chord split by a rest, and by the voicing property with the piano resting for random bars. Resolving a tendency tone comes before the doubling rules: a seventh that falls to the next chord's leading tone is not charged for doubling it (ii7 to V7 with the leading tone in the melody), since the checks flag the unresolved seventh and not the doubling. On a 2,000-bar quintet this took the unresolved sevenths in the voiced parts from 77 to none. Step 5, the model's arrangement: with notes to voice, harmonize's answer has an `arrangement` beside the chords, passages of bars each naming the parts being voiced that sit out there, with a reason, or nothing when every part plays throughout. The prompt asks for rests only where the music gains from them, and reminds the model that the lowest part still playing takes the bass. A passage must lie in the bars harmonized, run forwards, come in order without overlapping, and name only parts being voiced; anything else goes back for repair with the chords. The musician's `rests` stay whatever the plan says, `arrange: false` keeps every part playing but for those, and the report lists the passages. Roles follow from the ranges (the voicer orders the parts low to high), and density from who rests; a plan that assigns roles against the ranges (the horn under the bassoon) is not offered yet. Tested with the scripted provider: a quintet with the oboe resting at the close, each kind of bad plan sent back, the musician's rests kept beside the model's, and no arrangement asked for when only symbols are written. A live run (a flute tune in F, voiced in the other four) showed the voicer reading fixed lines only where chords start; it now follows them between changes too: motion into a chord is from the note the line played just before it (so a melody's leap into the chord counts for direct and parallel fifths and octaves), notes the line reaches later in the chord count as its tones (the melody's seventh on the last beat need not be held below it, and holding it there doubles it), and the melody more than an octave above the top voice at any point costs spacing, as the check does. The bass pays for leaps of a seventh, a tritone or more than an octave, so a chromatic bass (B flat to B) moves by step. Rhythmic patterns: each part can play its chords held (the default), repeated, broken up or down, or as an Alberti figure (low, high, middle, high), in a note value (`--pattern "Piano: alberti 8"`, a pattern alone for every part; `patterns` in the `voice` tool and in `harmonize`, which tells the model). The search is unchanged: patterns only write the chosen voicings out. A broken or Alberti figure needs several voices in one staff (a keyboard's right hand); a one-voice line holds, so the bass stays held under the figure. A figure starts again with each chord, and notes cut by a bar line or the chord's end are shortened, not tied. Voice leading under a figure is judged on the chords it breaks: when a pattern breaks chords, the checks read the same voicings held and say so. Tested on each figure's order, a one-voice line holding, and by the voicing property in every pattern on random scores. Model-written voicings (`realize: "model"`): the model writes the notes itself, in any texture (figures, a moving bass, counter-lines), as PTF music lines for the parts being voiced, beside the chords. Playford writes the part and global lines around them and applies them as a chunk after clearing those staves in those bars, so a staff or voice the model leaves out rests; these go back for repair: a line naming another part, reaching outside the bars, carrying IDs (an event ID would move a note in from another part) or that is not a music line; PTF errors (counted in the model's own lines); notes out of range; a part playing where the musician has it rest; a chord whose essential tones sound nowhere in its span (unless the voiced parts rest through it); and notes at a chord's start or through most of it that are not chord tones without `dissonance`. The result is also refused if anything outside those staves and bars changed. What the voice-leading checks find goes back once; what the model keeps after that is reported with the preview, since a style may break a rule on purpose. There is no arrangement in this mode: the model rests parts by writing rests. Tested with the scripted provider: a clean voicing, parallel fifths sent back and then fixed or kept and reported, each kind of misfit, and the musician's rests. A live run on a bassoon piece came out well. Suggest a few bars, the `suggest` feature (§7.4): the model reads the music around a point (16 bars before it and 4 after) with the engine's analysis, and offers two or three ways to go on (`alternatives`, 1 to 3), each with a title, a sentence on what it does, and PTF music lines in the existing parts (`parts`, all by default). By default the bars are new: `count` of them (1 to 8, default 4) after the last bar or after `after`, added by the chunk itself (as bars past the end, or as `new` bars between others) so they are referred to by number and the other parts rest in them; with bars chosen (`--bars`), it writes into them instead, refusing bars with notes unless `replace: true`. Each suggestion goes through the same checks as a model-written voicing (its own parts and bars, no IDs, bar lengths, ranges, nothing else changed: for new bars, the score without them must be as it was), and suggestions must differ and come in the number asked; what the voice-leading checks find is reported with each, not sent back, since the style is the music's own. An optional `hint` steers it. Features can now offer several changes (`Outcome::alternatives`, and `alternatives` in the feature's description): `playford ai run` shows each one's changes, `--proposal FILE` keeps each in a numbered file for `playford run`, and `--apply --choose N` makes one (refused before anything is spent without `--choose`); MCP's `ai_run` opens a preview for each, or applies the one given as `choose`. Tested with the scripted provider (new bars at the end and between bars, chosen bars, every kind of misfit) and a replayed CLI and MCP run. Part and full-score generation (§7.3), the full-score scope first, the `compose` feature: into a score with no parts (`playford new`), from a `prompt`. The model first writes a score plan (title, summary, parts with an instrument ID from the table and a role, optional check groups, the opening meter, key and tempo, and sections in order, each with its length, character, key, meter or tempo changes and harmonic outline, chords counted within the section). Playford checks the plan by building it: instruments from the table, unique names, at most 128 bars and 32 a section, readable signatures, and the outline as harmony spans on the skeleton; what fails goes back for repair. `stage: "plan"` stops there: the plan comes back in words and as data (`Outcome::data`; `--data FILE` on `ai run` writes it, MCP shows it as JSON), to be edited and passed back as `plan` (`-a plan=@plan.json`: an argument written `name=@FILE` is read from the file), which skips planning; a plan given that does not build is the musician's to fix, so nothing is spent. Then the music, a section at a time with every part in one answer (the design said one part at a time; a section's parts written together fit each other better, and each answer is still small): the model sees the plan, the request and the music so far (16 bars back), and writes PTF music lines, which go through the same checks as suggestions; a planned chord whose essential tones sound nowhere in its span goes back once and is reported after that, as are the voice-leading findings. The result is one change: the empty score's bars removed, one chunk with the parts, bars, signatures and every section's music, and the planned harmony; new parts and bars are named in it by name and number, since their IDs are only known when it runs, and it is checked to make exactly the music that was checked, on a document whose IDs start elsewhere. The CLI's guard on AI changes lets a score with no parts be built (bars, parts, signatures, tempo, title, check groups), since it has no music to lose. Pickups: a plan may give `pickup`, an upbeat's length as a note value ("4", "8", "4."); it is bar 0, before section 1's bar 1 and not counted in its bars, and section 1's chords may start in it (a pickup the outline leaves out has no harmony). For this, a chunk that builds the bars of a score with none may now start with a pickup (`pickup` in bar 0's global cell becomes `set_measure_kind` on the first bar added); a chunk still cannot give a score with bars a pickup. Tested with the scripted provider (an upbeat with its own chord, one without, and the mistakes) and in the chunk tests. A section at a time: `sections` ("1", "2-3", "1,3") writes only those of the plan's sections; the first run builds the whole frame (parts, bars, signatures, the planned harmony) with them, and the report says which are still to write. Run again on that score with the same plan and it goes on: it checks that the score's parts and global lines are what the plan builds (so a score the plan did not build, or whose meters, keys or tempo have changed, is refused with the first difference), and writes the sections asked for, or by default every section still empty, into the bars as they are, so the model sees the music accepted so far; a section with notes is written again only with `replace: true`. Each run is one change, previewed and accepted or rejected as usual, so rejecting a section and running it again is how to get another take. Previews could not do this alone: a preview is the score as it would be, so a second one goes stale when the first is accepted. Tested with the scripted provider (section 1 then the rest, matching a whole run; nothing left; replace; a score the plan did not build) and a replayed CLI run. Still to do for `compose`: movements, with dynamics, articulations and ornaments, in M5. Tested with the scripted provider (the plan stage, a piece in two sections with a key change, every kind of bad plan, a bar that does not add up, a planned chord sent back once and then kept, a plan given) and a replayed CLI run that keeps the plan, edits it and writes from it. The part scope, also `compose`: in a score with parts, `part` names the part to write, over the bars chosen or the whole score, from a `prompt`. A part the score has is rewritten (refused where it has notes unless `replace: true`); a new name adds a part, with its instrument from `instrument` or its name, above `before` or where its instrument goes in the table's score order. The model writes the part's music as PTF music lines, at most 32 bars an answer (a longer stretch is split evenly, in fours, and each answer sees the part's bars written so far), seeing the score 16 bars before and 8 after with the engine's analysis and any harmony lines. Each answer goes through the same checks as other written music, and what the voice-leading checks find involving the part goes back once and is reported after that. The result is one change: for a part the score has, its bars cleared and written; for a new part, a chunk that declares it by name above the part it goes before (so the chunk adds it there) and holds its music, checked to make exactly the music that was checked. The CLI's guard on AI changes now also lets clef changes and slurs through when they stay in the bars, and adding a part. Tested with the scripted provider (a part added between, after its own instrument and at the bottom; bars rewritten; parallel fifths sent back once and kept; each refusal) and a replayed CLI run. The measure-range scope, also `compose`: in a score with parts, with bars chosen and no `part`, the bars are written in the parts the score has (all, or those named in `parts`), from a `prompt`, through the same code: the parts' bars cleared and written, at most 32 bars an answer, refused where they have notes unless `replace: true`, voice leading sent back once. New bars between others remain `suggest`'s. Tested with the scripted provider (every part, the parts named with a line for another sent back, and the refusals). With this, part and full-score generation has its three scopes.)

**M3: The engine in the browser, and the website.** playford.app is a one-page static site built in its own repository (Playford-Website, by a separate agent), with a "Try it" section that runs the real engine. This repository's part is `crates/playford-wasm` (`publish = false`), which needs only core, theory, io and session, so it does not wait for the rest of M2:

- **First, a compile check.** Core, theory and io build for `wasm32-unknown-unknown` unchanged (checked 2026-12-27).
- **A small `wasm-bindgen` API around one in-memory session:** load PTF text (errors readable, with line numbers); show the score as PTF without IDs; describe the score or some bars; analyze; voice the harmony for a part; move (where, next, previous, next bar, previous bar, up, down); undo and redo; export MusicXML and MIDI. Engine bindings only, no interface code.
- **Output matches the CLI word for word.** The text the CLI builds today in `look.rs`, `ops.rs` and `report.rs` and the wasm crate also needs moves to a new crate, `playford-session` (decided 2026-12-27), rather than being copied: errors, diffs, descriptions, moving through a score, voicing and its checks, export bytes, and a `Session` (a document with undo and a reading position) that `playford shell` and the wasm crate both use. File access, previews, MCP and AI stay in the CLI. `playford-session` is published with the other library crates.
- **Tests** compare the WebAssembly API's output with the CLI's on the site's `starter.ptf`, copied in as a fixture. No input may panic: malformed PTF comes back as an error, and input is limited to 1 MiB of PTF text.
- **An optimized package**, with the `.wasm` size reported raw and compressed.
- **Done (2026-12-27):** `playford-session` and `playford-wasm`, with `voice` and `analyze` added to `playford shell` so every step the demo takes has a CLI command that says the same. `crates/playford-wasm/build.sh` builds the package (wasm-bindgen's `web` target, then wasm-opt, at `opt-level = "z"`): 1.23 MB raw, 451 KB gzipped, 352 KB with brotli. The JavaScript uses no `eval`, so a CSP needs only `'wasm-unsafe-eval'`. Expected outputs for the demo's fixtures are checked against the real CLI and against the API, and property tests feed random text, damaged scores and random calls to every method.
- Optional: a VHS recording of the CLI for the README, with the same commands and output as text beside it.

**M4: Desktop app.** Engraving and rendering, GUI editing, fast note entry with chord mode and MIDI step entry (§4.5), playback, and AI previews in the GUI with accept and reject.

**M5: Fuller scores.** Making the system more robust for real pieces, together (decided 2026-12-27; it may move ahead of M4 if engraving needs it first):

- **Dynamics and hairpins, articulations, and ornaments** (trills, turns, mordents, grace notes), each added to the model with its commands, PTF syntax, descriptions and spoken diffs, MusicXML export and import, and MIDI playback where it changes the sound. Until then the AI features are told PTF has none, and mention any that matter in their descriptions.
- **Swing** (see the MusicXML follow-ups in M1): a playback setting on tempo marks.
- **Movements:** a piece in several movements, each with its own title, meter, key and tempo, in the model, PTF and MusicXML, and in `compose` (a plan of movements, each planned and written as now).
- `compose`, `suggest` and `harmonize` learn to write all of these.

---

## 11. Open questions

- **License of the GUI app.** The crates so far are MIT OR Apache-2.0, so the core can be reused widely. The app may stay permissive or take GPL-3.0 or MPL-2.0, to be evaluated when GUI work starts; the engraving choice (Verovio is LGPL) bears on it.
- **GUI toolkit (M4).** It must be native and support AccessKit. Candidates to evaluate: egui (has AccessKit; immediate mode), Slint (has accessibility; declarative), iced (accessibility support is still in progress), or a custom wgpu/vello canvas inside one of these. Notation drawing will be custom in every case, using SMuFL glyphs from the Bravura font (OFL).
- **Engraving.** This is the largest single risk. The options are to write native layout in Rust, or to embed Verovio, a C++ library that is not a webview, as an interim renderer. The decision affects the license.
- **PDF import engine.** PDF import comes after M4. Vision model alone, or a classic OMR engine first? Audiveris, the main open-source OMR engine, is AGPL-3.0 and written in Java; running it as a separate program would affect the license choice less than linking it.
