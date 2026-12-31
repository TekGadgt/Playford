#!/bin/sh
# Builds Playford's Flatpak, on Linux with flatpak and flatpak-builder, into a
# single-file bundle: Playford-<version>-linux-<arch>.flatpak in OUT (default
# target/dist). Install it with `flatpak install --user <file>`.
set -e
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../../.." && pwd)
out=${1:-$root/target/dist}
mkdir -p "$out"
out=$(cd "$out" && pwd)
cd "$here"

# The crates, from Cargo.lock, with the generator at a pinned commit of
# flatpak-builder-tools (it needs Python's aiohttp and tomlkit).
gen_commit=9d86d336a39b9af38b86f114b6ce5820fe260f91
gen=$root/target/packaging/flatpak-cargo-generator.py
mkdir -p "$(dirname "$gen")"
[ -f "$gen" ] || curl -fsSL -o "$gen" \
  "https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/$gen_commit/cargo/flatpak-cargo-generator.py"
python3 "$gen" "$root/Cargo.lock" -o cargo-sources.json

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak-builder --user --install-deps-from=flathub --force-clean --repo=repo build app.playford.Playford.yml

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
arch=$(uname -m)
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  repo "$out/Playford-$version-linux-$arch.flatpak" app.playford.Playford
echo "made $out/Playford-$version-linux-$arch.flatpak"
