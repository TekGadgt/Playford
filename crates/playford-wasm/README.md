# playford-wasm

Playford's engine compiled to WebAssembly, for the "Try it" demo on playford.app. Engine bindings only, with no interface code. Not published. (The name `playford-web` is kept for a possible web version of the GUI.)

It depends only on `playford-core`, `playford-io` and `playford-session`, never on `playford-ai` or the CLI (`playford`). Everything it says comes from `playford-session`, which the CLI also uses, so the output matches the CLI word for word. Tests check this against the real CLI's output.

## Building

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.131 --locked   # the wasm-bindgen version in Cargo.lock
brew install binaryen                                       # wasm-opt
crates/playford-wasm/build.sh
```

The package goes to `crates/playford-wasm/pkg`:

- `playford_wasm.js`: an ES module (wasm-bindgen's `web` target)
- `playford_wasm_bg.wasm`
- TypeScript types
- `package.json`, as `wasm-pack build --target web` writes it, so Vite can import the folder
- `SOURCE_COMMIT`: the commit it was built from, ending in `-dirty` if the working tree had changes

The script prints the `.wasm` size raw, gzipped and with brotli.

## Using it

The module uses no `eval` or `new Function`. A Content-Security-Policy needs only `'wasm-unsafe-eval'` to load it, not `'unsafe-eval'`.

```js
import init, { Playford, Problem } from "./playford_wasm.js";
await init();   // fetches playford_wasm_bg.wasm next to the module

try {
  const score = new Playford(text, "starter.ptf");
  score.describe();                // the score in words
  score.voice(["Piano"]);          // voice the chords; says what changed
  score.move("next bar");          // "chord C 4, E 4, ..., bar 2"
  score.undo();
  const midi = score.midi();       // Uint8Array
} catch (e) {
  if (e instanceof Problem) {
    e.text;                        // as the CLI prints it
    e.errors;                      // PTF errors: line, column, bar, message, hint, text
  }
}
```

| Method | What the CLI prints the same for |
|---|---|
| `new Playford(text, name?)` | `playford check NAME` (from `check()`); errors as `playford check` gives them |
| `show()` | `playford show NAME` |
| `describe(bars?, part?, full?, concert?)` | `playford describe NAME [--bars B] [--part P] [--full] [--concert]` |
| `analyze(bars?)` | `playford analyze NAME [--bars B]` |
| `voice(parts, chorale?, bars?)` | `voice [chorale] [B] P, P` in `playford shell` (`playford voice` prints the same, with the last lines on standard error) |
| `move(command)` | `where`, `next`, `prev`, `next bar`, `prev bar`, `up`, `down` and the shell's other moves, in `playford shell` |
| `undo()`, `redo()`, `canUndo`, `canRedo` | `undo`, `redo` in `playford shell` |
| `musicxml()`, `midi()` | `playford export NAME -o -` (with `--format midi`) |

`show`, `describe` and `analyze` describe the score as it is now. Before any change, that matches the one-shot commands on the file. After a change, it matches the same commands in `playford shell` (`show`, `describe score`, `analyze`).

## Limits

PTF text is limited to 1 MiB (`MAX_TEXT`), refused with a message. No input panics: a panic in WebAssembly cannot be caught and would stop the engine. Property tests (`tests/no_panic.rs`) feed random text, damaged scores and random calls to every method.
