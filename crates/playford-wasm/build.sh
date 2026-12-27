#!/bin/sh
# Builds the browser package into crates/playford-wasm/pkg: playford_wasm.js (an ES
# module), playford_wasm_bg.wasm, and TypeScript types. Needs the wasm32 target
# (rustup target add wasm32-unknown-unknown), wasm-bindgen-cli at the same version as
# the wasm-bindgen crate in Cargo.lock, and wasm-opt (binaryen).
set -eu
cd "$(dirname "$0")/../.."
cargo build -p playford-wasm --target wasm32-unknown-unknown --profile wasm
out=crates/playford-wasm/pkg
rm -rf "$out"
wasm-bindgen --target web --out-dir "$out" \
  target/wasm32-unknown-unknown/wasm/playford_wasm.wasm
wasm-opt -Os --strip-debug --strip-producers \
  --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
  --enable-mutable-globals --enable-reference-types --enable-multivalue \
  "$out/playford_wasm_bg.wasm" -o "$out/playford_wasm_bg.wasm"
git describe --always --dirty --abbrev=40 > "$out/SOURCE_COMMIT"
# The package.json wasm-pack would write, so Vite and other bundlers can import pkg/.
cat > "$out/package.json" <<JSON
{
  "name": "playford-wasm",
  "version": "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)",
  "description": "Playford's engine as WebAssembly, for the demo on playford.app",
  "license": "MIT OR Apache-2.0",
  "type": "module",
  "main": "playford_wasm.js",
  "types": "playford_wasm.d.ts",
  "files": ["playford_wasm.js", "playford_wasm.d.ts", "playford_wasm_bg.wasm", "playford_wasm_bg.wasm.d.ts"],
  "sideEffects": ["./snippets/*"]
}
JSON
w="$out/playford_wasm_bg.wasm"
echo "raw:    $(wc -c < "$w") bytes"
echo "gzip:   $(gzip -9 -c "$w" | wc -c) bytes"
echo "brotli: $(brotli -c -q 11 "$w" | wc -c) bytes"
