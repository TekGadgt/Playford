# PTF: Playford Text Format (draft 2)

Status: **agreed design**; implementation in progress in `playford-io`. See DESIGN §5 for the requirements.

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
    - **Inline echoes type-check a bar.** A music line may restate the time or key at the start of a bar: `| {time 3/4} D5:4 E5:2 |`. An echo never changes anything: it must match the signature in force at that bar (from the document's global lines, or, when a chunk is applied to a score, from the score itself), or it is an error naming both places. It lets a writer, human or model, state what it believes the bar is, so a misreading shows up as an error instead of wrong music.
    - Playford writes global lines only; it does not write echoes.
    - **Clef changes are inline**, because a clef belongs to one staff, and they may come anywhere in a bar, between any two events: `| D4:4 {clef tenor} E4:4 F4:2 |` (a bassoon moving into tenor clef on beat 2). Time and key echoes may only open a bar. Mid-staff clef changes are not in the model yet; until they are, an inline clef is accepted only at the start of a bar and only where it restates the staff's clef.
9. **One line per staff and voice, per range of bars.** The header names the part, optionally the staff and voice, and the bar range: `vln 1-8:`, `pno.2 5-8:` (staff 2), `pno.1/v2 5-8:` (staff 1, voice 2). A document may contain any subset of parts and bars, which is how models work in chunks. A long piece is written as several lines for the same staff (`vln 1-8:`, then `vln 9-16:`).
10. **IDs are optional** and written with `@`. When IDs are present, the document describes edits to an existing score; when they are absent, it describes new music.
    - Events: `D5:4@e41`. Chords also name each note: `<G4@n43 B4@n44>:2@e42`. A single note writes only its event ID (DESIGN §5); on input, it keeps the note ID the event already has.
    - Measures: an `@m7` in the global cell. Parts: `part vln "Violin" @p1`. Tuplets: `[3:2/8@t9 ...]`.
    - A **full-ID mode** (for saving files) also writes single notes' IDs (`D5:4@e41n45`) and staff IDs (`clefs treble@s2 bass@s3`), plus a `next-id` header so IDs are never reused after loading.
11. **Voices other than 1 may be absent** from a bar. In a line for voice 2 or higher, an empty bar (`| |`) means the voice is not used there; `R` means it is used and rests for the whole bar. Voice 1 is always present.
12. **Native files** are PTF with full IDs. Loading one checks the whole score with the validator; filler rests are regrouped the way Playford groups them, so hand-written files need not get rest grouping exactly right.

## Grammar

```
document   = header* line*
header     = "ptf" INT
           | "title" STRING | "composer" STRING | "next-id" INT
           | "part" ALIAS STRING part-opt* id?
part-opt   = "instrument" STRING | "clefs" (CLEF id?)+ | "transpose" SIGNED "/" SIGNED
line       = global-line | music-line
global-line = "global" range ":" "|" (cell "|")+
cell       = (id? attr*)                 ; may be empty
attr       = "time" INT "/" INT | "key" key
           | "pickup" FRACTION | "irregular" FRACTION | "free" FRACTION | "regular"
key        = NOTE-NAME ("major" | "minor")? | INT ("#" | "b") | "0"
music-line = ALIAS ("." INT)? ("/v" INT)? range ":" "|" (bar "|")+
range      = INT ("-" INT)?
bar        = echo* ("R" id? | (item | clef)*)   ; empty only in voices 2-4
echo       = "{" ("time" INT "/" INT | "key" key) "}" | clef
clef       = "{" "clef" CLEF "}"
item       = event | tuplet
tuplet     = "[" INT ":" INT "/" VALUE "."* id? event+ "]"
event      = (pitch | chord | "r" | "r!") ":" VALUE "."* tie? id?
chord      = "<" (pitch tie? id?)+ ">"
pitch      = LETTER ACCIDENTAL? OCTAVE    ; C4 = middle C; # ## b bb
tie        = "~" ("n" INT)?               ; optional explicit target note
VALUE      = "breve" | "1" | "2" | "4" | "8" | "16" | "32" | "64" | "128"
CLEF       = "treble" | "bass" | "alto" | "tenor" | "treble8vb" | "percussion"
id         = "@" ("p" | "m" | "e" | "n" | "t") INT ("n" INT)?
comment    = "%" to end of line
```

Key names map to signatures: `key D major` is 2 sharps, `key c minor` is 3 flats. A key written as a count (`key 3b`) has no mode.

## How documents are used

- **Whole scores:** parse into a new `Score`, or write one out (with or without IDs).
- **Chunks:** a model receives some parts and bars (with IDs, plus computed facts) and returns PTF for some parts and bars. Applying a chunk replaces the content of those staves, voices and bars. It runs as a transaction of ordinary commands, as a preview, so it is validated, undoable and diffable like any other edit. Events that keep their `@e` IDs are edited in place; events without IDs are new; events in the replaced range whose IDs are missing are removed.
- **Errors** carry line and column plus the musical position, in the same structured form as command errors, so they can go back to a model in a repair loop.

## Decided

1. Every event states its value; no carry-over. Accuracy is worth the tokens.
2. Global lines are the single source of time, key and measure kind; inline echoes only type-check them; clef changes are inline.
3. PTF with full IDs is the native file format.
