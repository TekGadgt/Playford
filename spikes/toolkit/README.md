# M4 phase A: the GUI toolkit spike

Throwaway prototypes for choosing the app's toolkit (`docs/DESIGN.md` §10, phase A). This is its own Cargo workspace, outside the main one.

**Decided 2026-12-28: egui** (DESIGN §1). The Slint prototype was removed after the decision; it is in git history (commit bb6ee4e). The egui prototype stays until the screen-reader checks below are done, so testers on Windows and Linux have something to run.

Each prototype does the same work:
- it draws the same score, laid out by `scene/` as Bravura glyph outlines;
- it moves a caret with the same keys, using `playford-core`'s navigation;
- it says each move with the core's brief descriptions, as `playford shell` does.

`scene/` is a crude stand-in for `playford-render`, not a start on it.

## Running

```sh
cd spikes/toolkit
cargo run --release -p spike-egui
SPIKE_BARS=1000 cargo run --release -p spike-egui                   # a longer score (default 200 bars)
SPIKE_BENCH=1 SPIKE_BARS=1000 cargo run --release -p spike-egui     # step 300 notes, print timings, quit
```

**Keys** (the score must have focus; click it):

| Key | Does |
|---|---|
| ← → | previous or next event |
| Cmd/Ctrl + ← → | previous or next bar |
| ↑ ↓ | the staff above or below, at the same moment |
| Home, End | start or end of the bar |
| Cmd/Ctrl + Home, End | start or end of the score |
| W | everything about the current event (the full description) |
| + − | zoom |
| Cmd/Ctrl + L | the command line, which takes `next`, `prev`, `next bar`, `prev bar`, `up`, `down`, `first`, `last` and `where`; Enter runs it and returns to the score |

Clicking a note moves the caret there.

## How each one is built

**egui 0.38 (eframe, wgpu).**
- The score is one mesh: each glyph shape is tessellated once (lyon) and copied to every place it is drawn. It sits inside a `ScrollArea`.
- **Keys:** read from the raw event list. An `EventFilter` keeps the arrow keys from moving focus.
- **Accessibility:** set on raw `accesskit::Node`s.
  - The score is a focusable node with role `Document`, label "Score", and the caret's description as its value.
  - Each move also goes into a second node, with role `Status` and live region "polite", whose label is the description. A screen reader reads that without focus moving.

**Slint 1.19.**
- The score is one `Path` element per glyph (SVG path data) and one `Rectangle` per line, inside a `Flickable`.
- **Keys:** handled by a `FocusScope`.
- **Accessibility:** set through Slint's properties.
  - The score has role `region`, label "Score", and the description as its value.
  - A `text` element with `accessible-live-region: polite` carries each announcement.

**iced 0.14: not built.** iced ships no AccessKit support, neither in 0.14 nor on its main branch.
- Upstream issue #552 is open, and its draft PRs are unmerged.
- Only System76's fork (pop-os/iced) has accessibility.
- Since AccessKit is a hard requirement (DESIGN §8), iced is out unless we depend on that fork.

## Results so far (2026-12-28, macOS, Apple silicon, 120 Hz display)

**Speed:** benchmark mode steps 300 notes, with the view following the caret. Neither prototype skips off-screen glyphs yet; a real renderer would, and both would get faster.

| | egui, 1,000 bars | egui, 5,000 bars | Slint, 1,000 bars | Slint, 5,000 bars |
|---|---|---|---|---|
| Preparing the score (load, layout, mesh or elements) | 22 ms | 289 ms | 20 ms | 282 ms |
| CPU per frame (egui) / render time per frame (Slint) | 3.8 ms | 11.1 ms | 2.7 ms | 10.5 ms |
| Peak memory | 659 MB | 475 MB | 142 MB | 266 MB |

- **egui** rebuilds its 360,000-triangle mesh every frame. That's where its time goes, and culling to the visible bars would remove most of it. Its memory is the GPU buffers for that mesh. They were oddly lower at 5,000 bars than at 1,000; I haven't looked into why, since culling changes the picture anyway.
- **Slint** handles roughly 18,000 elements for 1,000 bars without trouble.

Both are fast enough. Speed doesn't decide this.

**Licenses** (from the research agent's report, with sources):
- egui/eframe and iced are MIT or Apache, and everything they depend on is permissive. egui's bundled default fonts need a notice; the spike leaves out nothing it needs.
- Slint offers GPL-3.0, its own royalty-free license 2.0, or a commercial license. Playford's source can stay MIT/Apache with Slint, but every distributor of a binary has to pick one of Slint's licenses:
  - **Royalty-free** requires an "About Slint" box in the app, or a Slint badge on the download page. It forbids embedded devices and forbids exposing Slint's API, which matters if Playford ever gets plugins.
  - **GPL** is the problem option for the Mac App Store.
  - This applies to you, to anyone who forks Playford, and to any paid build.

**Accessibility as built:**
- **Both prototypes** put the score's node and a live region in the tree. I couldn't hear either: reading another app's accessibility tree from a script needs macOS's assistive-access permission, which this session doesn't have.
- **AccessKit on macOS** announces live regions when the label changes, not the value ([AccessKit #910](https://github.com/AccessKit/accesskit/issues/910), open). Both prototypes announce through the label for that reason.
- **egui**
  - Gives the raw AccessKit node, so any role, including `Document`, plus child nodes later through `UiBuilder::accessibility_parent`.
  - Has no live-region API of its own ([egui #2647](https://github.com/emilk/egui/issues/2647)); the prototype sets it on the raw node.
  - Only the main window is accessible ([egui #9342](https://github.com/emilk/egui/issues/9342)), which matters for dialogs in separate windows.
- **Slint**
  - Has live regions built in (since 1.17).
  - Offers only a fixed set of roles (no document or canvas role).
  - Gives keys as text and modifiers only, with no physical key.
  - Has no painting API for a custom canvas ([Slint #432](https://github.com/slint-ui/slint/issues/432), open since 2021). The prototype's `Path` per glyph works, but a real score view would more likely draw into an image or a wgpu texture itself.

## Still to check, by a person

These have to be heard, so I couldn't do them:

1. **VoiceOver (macOS): done 2026-12-28,** working as expected in the egui prototype. The steps were: turn VoiceOver on (Cmd+F5), run the prototype, and click the score.
   - Does it say "Score" and where the caret is?
   - Press → a few times. Is each move announced ("D 5, eighth", then "C 5, eighth", ...) without VoiceOver moving its own cursor away from the score?
   - Press Cmd+→. Is the new bar announced?
   - Press W. Is the full description read?
   - Press Cmd+L, type `next bar`, press Enter. Is the move announced and focus back on the score?
   - Press → at the very end, twice. The second "nowhere to go" may be skipped, because the label doesn't change. A real app would need a way to repeat an announcement.
2. **NVDA (Windows)** and **Orca (Linux):** the same steps. This needs a Windows machine and a Linux machine, with cargo.
3. Ideally, someone who uses a screen reader every day tries the winner before the choice is final (DESIGN §10, phase A).

## Leaning

**egui.**
- **Licensing:** it keeps the app plainly MIT/Apache for everyone who builds it, with no attribution duties passed on to forks.
- **Accessibility:** it gives full control of the accessibility tree, which a score editor will need: a document role, child nodes for bars or notes later, and our own announcements.
- **Drawing:** it has a real painting API.
- **Keys:** it gives raw key events with physical keys, which fast note entry will want.
- **Costs:**
  - the missing live-region API, which we work around by setting the raw node;
  - only the main window being accessible, so dialogs stay in the main window or that gets fixed upstream;
  - an immediate-mode style that redraws every frame, so the score view will need culling and caching.

The screen-reader checks above can still change this.
