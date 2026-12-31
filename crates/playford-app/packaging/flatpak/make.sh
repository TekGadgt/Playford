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
gen_sha=0a2db6be87d75910facef28ab46d4d6460802e8419ab850d0caa6a364d26b380
echo "$gen_sha  $gen" | sha256sum -c - || { rm -f "$gen"; echo "the cargo generator is not the one expected"; exit 1; }
python3 "$gen" "$root/Cargo.lock" -o cargo-sources.json

flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak-builder --user --install-deps-from=flathub --force-clean --repo=repo build app.playford.Playford.yml

version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
arch=$(uname -m)
flatpak build-bundle --runtime-repo=https://dl.flathub.org/repo/flathub.flatpakrepo \
  repo "$out/Playford-$version-linux-$arch.flatpak" app.playford.Playford
echo "made $out/Playford-$version-linux-$arch.flatpak"
