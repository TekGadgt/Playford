# PTF: Playford Text Format (draft 2)

Status: **agreed design**, implemented in `playford-io` (whole documents, chunks, clef changes and slurs). See DESIGN §5 for the requirements.

PTF with full IDs is Playford's native file format (`.ptf`).

PTF is a compact text form of Playford's semantic model. Models read and write it, people use it for test fixtures and CLI input, and it gives readable diffs. It converts to and from the model without loss.

## Example

```
ptf 1
title "Minuet in G"
composer "Anon."

part vln "Violin" clefs treble
part pno "Piano" clefs treble bass

global 0-3: | pickup 1/4 time 3/4 key G major | | | |

vln 0-3:   | D5:4 | G5:4 A5:8 B5:8 C6:4 | B5:2~ B5:8 r:8 | [3:2/8 A5:8 G5:8 F#5:8] G5:2 |
pno.1 0-3: | r:4 | <G4 B4 D5>:2. | <G4 B4 D5>:2 r:4 | R |
pno.2 0-3: | r:4 | G3:2. | R | R |
```

## Design decisions in this draft

1. **Absolute pitches**, written the same way as in commands: `C4` is middle C, `F#5`, `Bb3`, `E##4`, `Abb2`. No relative octaves, so a chunk never depends on the note before it.
2. **Every event states its value** after a colon: `C5:4` is a quarter note, `C5:4.` a dotted quarter, `C5:2..` double-dotted half. Values: `breve 1 2 4 8 16 32 64 128`. There is no carry-over from the previous note. This costs some tokens, but no event's meaning depends on another's, which matters when models edit chunks.
3. **Chords** in angle brackets: `<C4 E4 G4>:2`. Notes in a chord are listed low to high.
4. **Rests:** `r:4` is a filler rest (Playford may regroup it). `r!:4` is an explicit rest, kept exactly as written. `R` is a filler rest for the whole bar.
5. **Ties:** `~` after an event ties all its notes to the next event: `C5:2~ C5:8`. In a chord, `~` after a single note ties just that note: `<C4~ E4>:2`. A tie goes to the note in the very next event of the voice with the same spelling, or else the same sounding pitch, and a note can end only one tie. When IDs are written and a tie's target is not the one that rule picks (after a respelling, say), the target is written out: `F#4:1~n22`.
6. **Tuplets** in square brackets with `actual:normal/unit`: `[3:2/8 C5:8 D5:8 E5:8]` is a triplet of eighths. Inside, values are written values.
7. **Bar lines are explicit and checked.** Every line starts and ends with `|`. The parser checks each bar's total against its length and reports every bar that doesn't add up, with its bar number, the total and the expected length.
8. **`global` lines are the only source of time signatures, key signatures and measure kinds.** A global line has one cell per bar; a cell states only what changes at that bar, and an empty cell changes nothing: `global 1-8: | time 4/4 key D major | | | | time 3/4 | | key Bb major | |`. A long piece may use several global lines for different ranges.
    - **Tempo marks** go in global cells too: `tempo 4=120`, `tempo 4.=60 "Andante"` (the beat's value, `=`, beats a minute from 1 to 1000, then any text). A mark lasts until the next one; a score with none plays at quarter = 120. A tempo is a mark, not a signature: a document or chunk starting mid-score does not restate it, and a chunk states every tempo mark in the bars of its global lines, so a mark it leaves out is removed. Tempo marks are not restored after a chunk's end the way its meters and keys are.
    - **Inline echoes type-check a bar.** A music line may restate the time or key at the start of a bar: `| {time 3/4} D5:4 E5:2 |`. An echo never changes anything: it must match the signature in force at that bar (from the document's global lines, or, when a chunk is applied to a score, from the score itself), or it is an error naming both places. It lets a writer, human or model, state what it believes the bar is, so a misreading shows up as an error instead of wrong music.
    - Playford writes global lines only; it does not write echoes.
    - **Clef changes are inline**, because a clef belongs to one staff, and they may come anywhere in a bar, between any two events, including inside a tuplet: `| D4:4 {clef tenor} E4:4 F4:2 |` (a bassoon moving into tenor clef on beat 2). Time and key echoes may only open a bar. A clef change applies to every voice of its staff from that point (DESIGN §3.8), so it can be written in any voice's line that has an event starting there; lines that write a clef at the same place must agree. Playford writes each change once, in the lowest such voice. A clef that restates the clef in force changes nothing, and a clef cannot end a bar (put it at the start of the next). The staff's opening clef is the one on its part line.
9. **One line per staff and voice, per range of bars.** The header names the part, optionally the staff and voice, and the bar range: `vln 1-8:`, `pno.2 5-8:` (staff 2), `pno.1/v2 5-8:` (staff 1, voice 2). A document may contain any subset of parts and bars, which is how models work in chunks. A long piece is written as several lines for the same staff (`vln 1-8:`, then `vln 9-16:`).
10. **IDs are optional** and written with `@`. When IDs are present, the document describes edits to an existing score; when they are absent, it describes new music.
    - Events: `D5:4@e41`. Chords also name each note: `<G4@n43 B4@n44>:2@e42`. A single note writes only its event ID (DESIGN §5); on input, it keeps the note ID the event already has.
    - Measures: an `@m7` in the global cell. Parts: `part vln "Violin" @p1`. Tuplets: `[3:2/8@t9 ...]`.
    - A **full-ID mode** (for saving files) also writes single notes' IDs (`D5:4@e41n45`) and staff IDs (`clefs treble@s2 bass@s3`), plus a `next-id` header so IDs are never reused after loading.
11. **Slurs** (DESIGN §3.7): `(` after an event's value starts a slur there and `)` ends one: `C5:4( D5:8 E5:8 F5:4)`. After a note inside a chord, the mark puts that end on that note alone, as for a slur over a melody's top notes: `<C4 E4 G4(>:4 <D4 F4 A4>:4 <E4 G4 C5)>:2`. Marks go after any tie and before any ID: `B4:2~( B4:8)@e12`.
    - Without IDs, marks pair like brackets within one staff and voice, in order; an event's marks are read in note order, then the event's own. Slurs may nest and overlap: `C5:4( D5:4( E5:4) F5:4)`.
    - A mark may carry its slur's ID, `(sp5` and `)sp5`; marks with an ID pair with each other and not by bracket order. This is how a slur reaches another voice or staff of the same part (from the right hand into the left), and how overlapping slurs that brackets cannot express are written. Playford writes IDs on every mark when it writes IDs, and otherwise only on slurs that bracket pairing would get wrong.
    - A slur goes from an earlier note or chord to a later one in the same part; a rest cannot carry a mark, and no two slurs join the same ends.
12. **Voices other than 1 may be absent** from a bar. In a line for voice 2 or higher, an empty bar (`| |`) means the voice is not used there; `R` means it is used and rests for the whole bar. Voice 1 is always present.
13. **Native files** are PTF with full IDs. Loading one checks the whole score with the validator; filler rests are regrouped the way Playford groups them, so hand-written files need not get rest grouping exactly right.
14. **Parts** are declared once: `part cl "Clarinet" instrument "clarinet-bb" clefs treble transpose 1/2`. The instrument is free text; an ID, name or alias from Playford's instrument table (`playford instruments`) gives the part that instrument's ranges for checks and generation, and a part with no recognized instrument is matched by its name ("Violin II" is a violin). A document states its clefs and transposition; they are not taken from the table.

15. **Harmony lines** (DESIGN §3.9) hold harmony spans, one cell per bar like global lines: `harmony 1-3: | {key G major} G=I:2 C=IV:2 | D7=V7:1{fn dominant} | ~:2 G=I:4{cad authentic} r:4 |`.
    - A span is a chord symbol, optionally `=` and a Roman numeral, then `:` and its length in this bar: a note value (`2`, `4.`) or a fraction of a whole note (`3/8`, at most 16 whole notes, on the harmony grid of DESIGN §3.9); Playford writes lengths over 8 whole notes as a span and `~` pieces. Symbols and numerals have no spaces and none of `: = | { } ~ % " @ [ ]`; they may hold parentheses and signs such as ø and ° (`Cm(maj7)`, `viiø7`, `I(add9)`).
    - `~:2` goes on with the span before it: later in the bar, or past the bar line into the next bar, or into the next harmony line when it starts at the next bar. `r:4` is time with no harmony. An empty cell has no harmony; any other cell adds up to the bar's length.
    - `{key G major}` between spans sets the key of the spans after it in the line, until the next one; `{key none}` clears it. Each line starts with no key, so Playford writes the key at the start of each line.
    - Braces right after a span's length hold its other attributes, in any order: `fn tonic|predominant|dominant|other`, `cad authentic|half|plagal|deceptive`, `conf 0-100`, `why "reason"`, and `notes n12 n14` (the notes it explains; with edit IDs, a one-note event's note is named by the event, `e22`). Then its ID: `G=I:2{fn tonic}@a31`.
    - Harmony lines do not make bars: every bar they name must exist. Notes a span names that the document does not have are dropped.
    - **In chunks**, a harmony line replaces every span in its bars (`replace_harmony`): spans that cross the edges are cut back to the outside, except that a span written with its ID from the chunk's first bar (or to its last) keeps its part outside. A chunk without harmony lines leaves harmony alone.

16. **Check groups.** `groups pno | vln vla vc` says which parts the voice-leading checks compare together (DESIGN §6): parts' aliases, with `|` between groups, each part in at most one group. A part in no group follows the default: a score of up to eight parts is one texture, a larger one is checked by instrument family. A document has at most one `groups` line. Playford writes it after the part lines, and only when it writes every part; a chunk with a `groups` line replaces the score's groups (`set_check_groups`), and one without leaves them alone. MusicXML has no place for it, so it is not exported.
17. **Paper.** `paper a4` says the score is engraved on A4 pages; `paper letter` (US Letter) is the default and goes unsaid when Playford writes a file. It is part of the score, saved and undone with it, and travels in MusicXML as the page layout. `paper` is a reserved word, so it cannot be a part's alias.

## Grammar

```
document   = header* line*
header     = "ptf" INT
           | "title" STRING | "composer" STRING | "paper" ("letter" | "a4") | "next-id" INT
           | "part" ALIAS STRING part-opt* id?
           | "groups" ALIAS+ ("|" ALIAS+)*
part-opt   = "instrument" STRING | "clefs" (CLEF id?)+ | "transpose" SIGNED "/" SIGNED
line       = global-line | harmony-line | music-line
global-line = "global" range ":" "|" (cell "|")+
cell       = ("new"? id? attr*)          ; may be empty; "new" only in chunks
attr       = "time" INT "/" INT | "key" key | "tempo" VALUE "=" INT STRING?
           | "pickup" FRACTION | "irregular" FRACTION | "free" FRACTION | "regular"
key        = NOTE-NAME ("major" | "minor")? | INT ("#" | "b") | "0"
harmony-line = "harmony" range ":" "|" (hcell "|")+
hcell      = ("{" "key" (NOTE-NAME ("major" | "minor") | "none") "}" | hspan | "~" ":" LENGTH | "r" ":" LENGTH)*
hspan      = SYMBOL ("=" SYMBOL)? ":" LENGTH hattrs? id?
hattrs     = "{" ("fn" WORD | "cad" WORD | "conf" INT | "why" STRING | "notes" ("n" INT | "e" INT)*)* "}"
LENGTH     = VALUE "."* | INT "/" INT
music-line = ALIAS ("." INT)? ("/v" INT)? range ":" "|" (bar "|")+
range      = INT ("-" INT)?
bar        = echo* ("R" id? | (item | clef)*)   ; empty only in voices 2-4; R after a clef echo only
echo       = "{" ("time" INT "/" INT | "key" key) "}" | clef
clef       = "{" "clef" CLEF "}"
item       = event | tuplet
tuplet     = "[" INT ":" INT "/" VALUE "."* id? (event | clef)+ "]"
event      = (pitch | chord | "r" | "r!") ":" VALUE "."* tie? slur* id?
chord      = "<" (pitch tie? slur* id?)+ ">"
pitch      = LETTER ACCIDENTAL? OCTAVE    ; C4 = middle C; # ## b bb
tie        = "~" ("n" INT)?               ; optional explicit target note
slur       = ("(" | ")") ("sp" INT)?      ; slur start or end, optionally with its ID
VALUE      = "breve" | "1" | "2" | "4" | "8" | "16" | "32" | "64" | "128"
CLEF       = "treble" | "bass" | "alto" | "tenor" | "treble8vb" | "percussion"
id         = "@" ("p" | "m" | "e" | "n" | "t" | "a") INT ("n" INT)?
comment    = "%" to end of line
```

Key names map to signatures: `key D major` is 2 sharps, `key c minor` is 3 flats. A key written as a count (`key 3b`) has no mode.

## How documents are used

- **Whole scores:** parse into a new `Score`, or write one out (with or without IDs).
- **Chunks:** a model receives some parts and bars (written with edit IDs, plus computed facts) and returns PTF for some parts and bars. `ptf::chunk` checks the chunk against the score and turns it into one transaction: first the commands for its structural changes (below), then a `replace_bars` command per music line (plus `set_metadata` if the title, composer or paper changed). It runs like any other edit, usually as a preview, so it is validated, undoable and diffable.
    - Each music line replaces those bars of that staff and voice. Events and tuplets that keep their `@` IDs are edited in place, and a kept event's notes keep their IDs by pitch; events without IDs are new; events in the replaced bars whose IDs are missing are removed. An event with the ID of one elsewhere in the score (another staff, voice or bar) is moved here and leaves a rest where it was; tuplet members cannot move. When lines take events from each other, the line an event is taken from is replaced after the line that takes it.
    - **Structural changes** become ordinary commands that run before the music, in the same transaction:
        - **Inserted bars.** The word `new` in a global cell marks a bar the chunk inserts before the bar that had that number (`global 5-6: | new | |` inserts a bar 5, and the old bar 5 becomes bar 6). Bar numbers in a chunk are always as the chunk reads, after its insertions. A new bar has no ID yet; every other bar with an ID must have the one the score gives it (a mismatch usually means the chunk is out of date). Bars cannot be inserted before a pickup. Runs of new bars become `insert_measures`.
        - **Bars past the end** need no mark: they are added (`insert_measures` at the end) in the last bar's time signature unless their cells say otherwise. They must follow on from the end of the score, with no gap.
        - **New parts.** A part declared by a name the score lacks is added (`add_part`) with the staves and clefs it declares, before the next part the chunk declares that the score has, or at the end. A part declared with an ID the score lacks is an error, and a new part's staves cannot have IDs.
        - **Time signatures, keys and bar kinds** in global cells that differ from the score become `set_time_signature`, `set_key_signature` and `set_measure_kind`. A change lasts to the end of the chunk: after the chunk's last bar the score's own time and key are restated, so music after the chunk keeps its meter and key. A chunk cannot make a bar a pickup or turn the pickup into a full bar, except that a chunk building the bars of a score that has none may start with a pickup (bar 0, `pickup` in its cell). Echoes are checked against the bars as the chunk leaves them.
        - **Bars whose length changes.** The chunk's own lines in those bars are rewritten from scratch, so their old events are removed first and IDs written for them make new events. Music in those bars that the chunk does not give is rebarred as by `set_time_signature`; if that would push it into more bars, the chunk is refused, so a new meter never moves music the chunk does not show.
    - A whole document (`ptf::parse` and loading) refuses `new`: it only marks a change to an existing score.
    - A chunk states every clef change in the bars where it has a staff's voice-1 line: those bars' clef changes are replaced by the chunk's (two `replace_clefs` commands, one clearing the bars before the music is replaced and one setting the chunk's clefs after). A chunk's first bar restates the clef in force when it is not the staff's opening clef, so the reader knows it; that restatement changes nothing.
    - Slur marks pair within the chunk as in a document, and the chunk states every slur with an end in its music lines (one `replace_slurs` command after the music). A mark whose ID the score has names that slur, so its other end may lie outside the chunk; an ID the score does not have only pairs two marks into a new slur. A slur with an end in the chunk's lines that the chunk does not mark is removed. Chunks written with edit IDs mark each such slur's ends with its ID.
    - Ties may reach past the chunk into the next bar, and ties into the chunk survive when their target keeps its ID and pitch.
    - Errors from running the transaction point at the line of the chunk they came from.
- **Errors** carry line and column plus the musical position, in the same structured form as command errors, so they can go back to a model in a repair loop.

## Decided

1. Every event states its value; no carry-over. Accuracy is worth the tokens.
2. Global lines are the single source of time, key and measure kind; inline echoes only type-check them; clef changes are inline.
3. PTF with full IDs is the native file format.
