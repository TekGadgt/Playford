#!/usr/bin/env python3
"""Packages the Playford app for the system it runs on (M4 phase K).

    python3 crates/playford-app/packaging/package.py [--target TRIPLE ...] [--out DIR]

Builds the app in release, downloads GeneralUser GS (the default SoundFont)
from Playford's mirror and checks it against the size and SHA-256 the app
itself knows (`src/soundfonts.rs`), gathers the licenses (Playford's, the
bundled fonts', the SoundFont's and every Rust crate built into the program),
and makes:

- macOS: `Playford.app`, signed ad hoc (not notarized), in a disk image. Two
  targets (`--target aarch64-apple-darwin --target x86_64-apple-darwin`) are
  joined into one universal program.
- Windows: a zip of a `Playford` folder: `Playford.exe`, the SoundFont beside
  it, and the licenses; and, when Inno Setup 6 is installed, an installer of
  the same folder (`playford.iss`): per user, with a Start menu entry and the
  `.ptf` and `.musicxml` file types.
- Linux: a tarball laid out as a prefix (`bin`, `share/applications`,
  `share/icons`, `share/mime` with the `.ptf` file type, `share/playford`
  with the SoundFont and licenses), with an `install.sh` that copies it into
  `~/.local` or any prefix; and, built on Linux, an AppImage of the same
  files, with appimagetool and its runtime downloaded (pinned and checked).

Only the standard library is used, so it runs wherever Python 3.9+ does. The
SoundFont is kept in `target/packaging` and downloaded once.
"""

import argparse
import hashlib
import json
import os
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import urllib.request
import zipfile
from pathlib import Path

APP = Path(__file__).resolve().parent.parent
ROOT = APP.parent.parent
ID = "app.playford.Playford"
# The SoundFont shipped, as `src/soundfonts.rs` names it, and its license there.
SOUNDFONT = "GeneralUser-GS.sf2"
SOUNDFONT_LICENSE = "GeneralUser-GS.txt"


def run(*cmd, **kw):
    print("+", " ".join(str(c) for c in cmd), flush=True)
    return subprocess.run([str(c) for c in cmd], check=True, **kw)


def system():
    return {"Darwin": "macos", "Windows": "windows", "Linux": "linux"}[platform.system()]


def arch(target):
    if target:
        return target.split("-")[0]
    m = platform.machine().lower()
    return {"amd64": "x86_64", "arm64": "aarch64"}.get(m, m)


def version():
    meta = json.loads(
        run("cargo", "metadata", "--format-version", "1", "--no-deps",
            cwd=ROOT, capture_output=True).stdout)
    return next(p["version"] for p in meta["packages"] if p["name"] == "playford-app")


def build(targets):
    """Builds the app; returns the program for each target."""
    out = []
    for t in targets or [None]:
        cmd = ["cargo", "build", "--release", "--locked", "-p", "playford-app"]
        if t:
            cmd += ["--target", t]
        run(*cmd, cwd=ROOT)
        exe = "playford-app.exe" if system() == "windows" else "playford-app"
        out.append(ROOT / "target" / (t or "") / "release" / exe)
    return out


def soundfont():
    """The default SoundFont, downloaded once and checked as the app checks it."""
    src = (APP / "src" / "soundfonts.rs").read_text(encoding="utf-8")
    entry = src[src.index(f'file: "{SOUNDFONT}"'):]
    url = re.search(r'url: mirror!\("([^"]+)"\)', entry).group(1)
    url = "https://sounds.playford.app/" + url
    sha = re.search(r'sha256: "([0-9a-f]{64})"', entry).group(1)
    size = int(re.search(r"bytes: ([0-9_]+)", entry).group(1).replace("_", ""))
    return fetch(url, sha, size, SOUNDFONT, "the SoundFont the app expects")


def fetch(url, sha, size, name, what):
    """A file downloaded once into target/packaging and checked by size and SHA-256."""
    cache = ROOT / "target" / "packaging"
    cache.mkdir(parents=True, exist_ok=True)
    path = cache / name

    def good():
        if not path.is_file() or path.stat().st_size != size:
            return False
        h = hashlib.sha256()
        with open(path, "rb") as f:
            for block in iter(lambda: f.read(1 << 20), b""):
                h.update(block)
        return h.hexdigest() == sha

    if not good():
        print(f"downloading {url}", flush=True)
        part = path.with_suffix(".part")
        req = urllib.request.Request(url, headers={"User-Agent": "playford-packaging"})
        with urllib.request.urlopen(req) as r, open(part, "wb") as f:
            shutil.copyfileobj(r, f, 1 << 20)
        part.replace(path)
        if not good():
            path.unlink()
            sys.exit(f"{url} is not {what} (size or SHA-256)")
    return path


def third_party(target):
    """Every crate built into the program (not build tools), with its license
    text where the crate ships one."""
    cmd = ["cargo", "metadata", "--format-version", "1", "--locked",
           "--filter-platform", target or host()]
    meta = json.loads(run(*cmd, cwd=ROOT, capture_output=True).stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = next(p["id"] for p in meta["packages"] if p["name"] == "playford-app")
    seen, todo = set(), [root]
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for d in nodes[pid]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    ours = {p["id"] for p in meta["packages"] if p["source"] is None}
    named = re.compile(r"(?i)(licen[sc]e|copying|notice|ofl|ufl)")
    text = [
        "Rust crates built into Playford, with their licenses. Each license text",
        "is given in full the first time it appears; a crate that ships none is",
        "under the standard texts at the end, for the licenses it names.",
        "",
    ]
    shown = {}
    for pid in sorted(seen - ours, key=lambda i: (packages[i]["name"], packages[i]["version"])):
        p = packages[pid]
        who = f"{p['name']} {p['version']}"
        text.append("-" * 78)
        text.append(f"{who}: {p['license'] or 'see below'}")
        if p.get("repository"):
            text.append(p["repository"])
        folder = Path(p["manifest_path"]).parent
        # At the top, or a folder down (a crate's fonts, say).
        files = [f for f in folder.iterdir() if f.is_file() and named.match(f.name)]
        for sub in (d for d in folder.iterdir() if d.is_dir() and d.name not in ("src", "tests", "benches", "examples", "target")):
            files += [f for f in sub.iterdir() if f.is_file() and f.suffix in ("", ".txt", ".md")
                      and (named.search(f.name) or (sub.name == "fonts" and f.suffix == ".txt"))]
        if p.get("license_file"):
            lf = folder / p["license_file"]
            if lf.is_file() and lf not in files:
                files.append(lf)
        for f in sorted(set(files)):
            body = f.read_text(encoding="utf-8", errors="replace").strip()
            key = re.sub(r"\s+", " ", body)
            text.append(f"--- {f.relative_to(folder)}")
            if key in shown:
                text.append(f"(the same text as {shown[key]})")
            else:
                shown[key] = f"{who}'s {f.relative_to(folder)}"
                text.append(body)
        text.append("")
    mit = (ROOT / "LICENSE-MIT").read_text(encoding="utf-8")
    mit = mit[mit.index("Permission is hereby granted"):]
    text += [
        "=" * 78,
        "The standard texts",
        "=" * 78,
        "",
        "--- MIT License",
        "",
        "Copyright (c) the crate's authors",
        "",
        mit.strip(),
        "",
        "--- Apache License 2.0",
        "",
        (ROOT / "LICENSE-APACHE").read_text(encoding="utf-8").strip(),
        "",
    ]
    return "\n".join(text) + "\n"


def host():
    out = run("rustc", "-vV", capture_output=True, text=True).stdout
    return re.search(r"host: (\S+)", out).group(1)


def licenses(dest, sf, target):
    """Playford's licenses, the fonts', the SoundFont's and the crates'."""
    dest.mkdir(parents=True, exist_ok=True)
    for name in ["LICENSE-MIT", "LICENSE-APACHE"]:
        shutil.copy(ROOT / name, dest / f"Playford-{name}.txt")
    shutil.copy(ROOT / "crates/playford-render/assets/OFL.txt", dest / "Bravura-OFL.txt")
    for f in (APP / "licenses").iterdir():
        # The SoundFont's license goes beside it; those not shipped come with
        # their SoundFonts when the app downloads them.
        if f.name.startswith(("GeneralUser", "MuseScore")):
            continue
        name = f.name if f.suffix == ".txt" else f.stem + ".txt"
        shutil.copy(f, dest / name)
    shutil.copy(APP / "licenses" / SOUNDFONT_LICENSE, dest.parent / f"{sf.name}.license.txt")
    (dest / "Third-party-Rust-crates.txt").write_text(third_party(target), encoding="utf-8")


# The files the Finder opens with the app (it takes them in playford-macos).
# PTF is Playford's own type, and text; MusicXML's identifier is the one its
# community group recommends (w3c/musicxml issue 50), declared as imported so
# another app's declaration wins; a bare .xml is offered in Open With only.
DOCUMENT_TYPES = """  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Playford score</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Owner</string>
      <key>LSItemContentTypes</key><array><string>app.playford.ptf</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>MusicXML score</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Default</string>
      <key>LSItemContentTypes</key><array><string>org.w3c.music-notation.musicxml.uncompressed</string></array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key><string>XML file</string>
      <key>CFBundleTypeRole</key><string>Viewer</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>LSItemContentTypes</key><array><string>public.xml</string></array>
    </dict>
  </array>
  <key>UTExportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>app.playford.ptf</string>
      <key>UTTypeDescription</key><string>Playford score</string>
      <key>UTTypeReferenceURL</key><string>https://playford.app</string>
      <key>UTTypeIconFile</key><string>Playford</string>
      <key>UTTypeConformsTo</key><array><string>public.plain-text</string></array>
      <key>UTTypeTagSpecification</key>
      <dict>
        <key>public.filename-extension</key><array><string>ptf</string></array>
        <key>public.mime-type</key><array><string>text/x-playford</string></array>
      </dict>
    </dict>
  </array>
  <key>UTImportedTypeDeclarations</key>
  <array>
    <dict>
      <key>UTTypeIdentifier</key><string>org.w3c.music-notation.musicxml.uncompressed</string>
      <key>UTTypeDescription</key><string>MusicXML score</string>
      <key>UTTypeReferenceURL</key><string>https://www.musicxml.com</string>
      <key>UTTypeConformsTo</key><array><string>public.xml</string></array>
      <key>UTTypeTagSpecification</key>
      <dict>
        <key>public.filename-extension</key><array><string>musicxml</string></array>
        <key>public.mime-type</key><array><string>application/vnd.recordare.musicxml+xml</string></array>
      </dict>
    </dict>
  </array>
"""


def macos(programs, sf, out, ver, targets):
    app = out / "Playford.app"
    if app.exists():
        shutil.rmtree(app)
    (app / "Contents/MacOS").mkdir(parents=True)
    res = app / "Contents/Resources"
    res.mkdir()
    exe = app / "Contents/MacOS/playford-app"
    if len(programs) > 1:
        run("lipo", "-create", "-output", exe, *programs)
    else:
        shutil.copy(programs[0], exe)
    shutil.copy(APP / "assets/icons/macos/Playford.icns", res / "Playford.icns")
    shutil.copy(sf, res / sf.name)
    licenses(res / "licenses", res / sf.name, targets[0] if targets else None)
    (app / "Contents/Info.plist").write_text(f"""<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Playford</string>
  <key>CFBundleDisplayName</key><string>Playford</string>
  <key>CFBundleIdentifier</key><string>{ID}</string>
  <key>CFBundleExecutable</key><string>playford-app</string>
  <key>CFBundleIconFile</key><string>Playford</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>{ver}</string>
  <key>CFBundleShortVersionString</key><string>{ver}</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSHumanReadableCopyright</key><string>Playford: MIT OR Apache-2.0</string>
{DOCUMENT_TYPES}</dict>
</plist>
""", encoding="utf-8")
    # Signed ad hoc, as Apple silicon runs nothing unsigned; not notarized, so
    # the first open needs System Settings' Open Anyway (see the README). With
    # a Developer ID in the keychain, PLAYFORD_MACOS_IDENTITY (its name) signs
    # with it and the hardened runtime instead, and PLAYFORD_NOTARY_PROFILE (a
    # profile saved with `xcrun notarytool store-credentials`) has the disk
    # image notarized and the ticket stapled to it.
    identity = os.environ.get("PLAYFORD_MACOS_IDENTITY", "-")
    if identity == "-":
        run("codesign", "--force", "--deep", "--sign", "-", app)
    else:
        run("codesign", "--force", "--deep", "--options", "runtime", "--timestamp",
            "--sign", identity, app)
    name = f"Playford-{ver}-macos-{'universal' if len(programs) > 1 else arch(targets[0] if targets else None)}.dmg"
    stage = out / "dmg"
    if stage.exists():
        shutil.rmtree(stage)
    stage.mkdir()
    shutil.copytree(app, stage / "Playford.app", symlinks=True)
    os.symlink("/Applications", stage / "Applications")
    dmg = out / name
    dmg.unlink(missing_ok=True)
    run("hdiutil", "create", "-volname", "Playford", "-srcfolder", stage,
        "-ov", "-format", "UDZO", dmg)
    shutil.rmtree(stage)
    if identity != "-":
        run("codesign", "--force", "--timestamp", "--sign", identity, dmg)
    profile = os.environ.get("PLAYFORD_NOTARY_PROFILE")
    if profile:
        run("xcrun", "notarytool", "submit", dmg, "--keychain-profile", profile, "--wait")
        run("xcrun", "stapler", "staple", dmg)
    return dmg


def windows(programs, sf, out, ver, targets):
    folder = out / "Playford"
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    shutil.copy(programs[0], folder / "Playford.exe")
    shutil.copy(sf, folder / sf.name)
    licenses(folder / "licenses", folder / sf.name, targets[0] if targets else None)
    name = arch(targets[0] if targets else None)
    z = out / f"Playford-{ver}-windows-{name}.zip"
    with zipfile.ZipFile(z, "w", zipfile.ZIP_DEFLATED) as f:
        for p in sorted(folder.rglob("*")):
            f.write(p, p.relative_to(out))
    made = [z]
    # The installer, from the same folder, when Inno Setup is here.
    iscc = shutil.which("iscc") or next(
        (str(p) for p in [Path(os.environ.get(v, "")) / "Inno Setup 6/ISCC.exe"
                          for v in ("ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA")]
         if p.is_file()), None)
    if iscc:
        run(iscc, "/Q", f"/DVersion={ver}", f"/DArch={'arm64' if name == 'aarch64' else 'x64'}",
            f"/DArchName={name}", f"/DSource={folder.resolve()}", f"/DOutput={out.resolve()}",
            APP / "packaging/playford.iss")
        made.append(out / f"Playford-{ver}-windows-{name}-setup.exe")
    else:
        print("no Inno Setup (iscc), so no installer: the zip only")
    return made


INSTALL = """#!/bin/sh
# Installs Playford into a prefix: ~/.local unless one is given.
set -e
here=$(cd "$(dirname "$0")" && pwd)
prefix=${1:-$HOME/.local}
mkdir -p "$prefix"
prefix=$(cd "$prefix" && pwd)
cp -R "$here/bin" "$here/share" "$prefix/"
# The menu entry runs the program where it now is, found on PATH or not.
desktop="$prefix/share/applications/app.playford.Playford.desktop"
sed "s|^Exec=playford-app|Exec=$prefix/bin/playford-app|" "$desktop" > "$desktop.new" && mv "$desktop.new" "$desktop"
command -v update-mime-database >/dev/null && update-mime-database "$prefix/share/mime" || true
command -v update-desktop-database >/dev/null && update-desktop-database "$prefix/share/applications" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q "$prefix/share/icons/hicolor" || true
echo "Playford is installed in $prefix: run playford-app, or open it from your applications."
"""


def linux(programs, sf, out, ver, targets):
    name = f"playford-{ver}-linux-{arch(targets[0] if targets else None)}"
    folder = out / name
    if folder.exists():
        shutil.rmtree(folder)
    (folder / "bin").mkdir(parents=True)
    shutil.copy(programs[0], folder / "bin/playford-app")
    os.chmod(folder / "bin/playford-app", 0o755)
    share = folder / "share"
    (share / "applications").mkdir(parents=True)
    shutil.copy(APP / f"assets/icons/linux/{ID}.desktop", share / "applications")
    shutil.copytree(APP / "assets/icons/linux/hicolor", share / "icons/hicolor")
    (share / "mime/packages").mkdir(parents=True)
    shutil.copy(APP / f"assets/icons/linux/{ID}.xml", share / "mime/packages")
    (share / "metainfo").mkdir()
    shutil.copy(APP / f"assets/icons/linux/{ID}.metainfo.xml", share / "metainfo")
    data = share / "playford"
    data.mkdir()
    shutil.copy(sf, data / sf.name)
    licenses(data / "licenses", data / sf.name, targets[0] if targets else None)
    (folder / "install.sh").write_text(INSTALL, encoding="utf-8")
    os.chmod(folder / "install.sh", 0o755)
    t = out / f"{name}.tar.gz"
    with tarfile.open(t, "w:gz") as f:
        f.add(folder, arcname=name)
    made = [t]
    if system() == "linux":
        made.append(appimage(folder, out, ver, arch(targets[0] if targets else None)))
    return made


# appimagetool and the AppImage runtime it puts in front, pinned and checked
# (https://github.com/AppImage/appimagetool, .../type2-runtime): the runtime
# is static, so the AppImage needs no FUSE 2 library on the computer.
APPIMAGETOOL = {
    "x86_64": ("https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
               "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0", 15092216),
    "aarch64": ("https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-aarch64.AppImage",
                "f0837e7448a0c1e4e650a93bb3e85802546e60654ef287576f46c71c126a9158", 14678536),
}
RUNTIME = {
    "x86_64": ("https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
               "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d", 944632),
    "aarch64": ("https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-aarch64",
                "00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444", 936456),
}

APPRUN = """#!/bin/sh
# Runs Playford from inside the AppImage, passing on any file to open.
here=$(dirname "$(readlink -f "$0")")
exec "$here/usr/bin/playford-app" "$@"
"""


def appimage(folder, out, ver, machine):
    """One file that runs on most Linux systems: the tarball's prefix as usr/."""
    if machine not in APPIMAGETOOL:
        sys.exit(f"no appimagetool is pinned for {machine}")
    # The tool runs on the computer building, so it is for that machine.
    here = arch(None)
    tool = fetch(*APPIMAGETOOL[here], f"appimagetool-{here}.AppImage", "the appimagetool expected")
    os.chmod(tool, 0o755)
    runtime = fetch(*RUNTIME[machine], f"runtime-{machine}", "the AppImage runtime expected")
    appdir = out / "Playford.AppDir"
    if appdir.exists():
        shutil.rmtree(appdir)
    shutil.copytree(folder / "bin", appdir / "usr/bin")
    shutil.copytree(folder / "share", appdir / "usr/share")
    shutil.copy(folder / f"share/applications/{ID}.desktop", appdir / f"{ID}.desktop")
    shutil.copy(folder / f"share/icons/hicolor/256x256/apps/{ID}.png", appdir / f"{ID}.png")
    os.symlink(f"{ID}.png", appdir / ".DirIcon")
    (appdir / "AppRun").write_text(APPRUN, encoding="utf-8")
    os.chmod(appdir / "AppRun", 0o755)
    image = out / f"Playford-{ver}-linux-{machine}.AppImage"
    image.unlink(missing_ok=True)
    # The tool is an AppImage too: unpacked to run, as a CI runner has no FUSE.
    env = dict(os.environ, ARCH=machine, APPIMAGE_EXTRACT_AND_RUN="1")
    run(tool, "--no-appstream", "--runtime-file", runtime, appdir, image, env=env)
    shutil.rmtree(appdir)
    return image


def main():
    a = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    a.add_argument("--target", action="append", default=[],
                   help="a Rust target to build for (twice on macOS for a universal app)")
    a.add_argument("--out", default=str(ROOT / "target/dist"), help="where the package goes")
    a.add_argument("--licenses", metavar="DIR",
                   help="only write the licenses into DIR, beside the SoundFont in DIR's "
                        "parent (as the Flatpak's build does)")
    args = a.parse_args()
    if args.licenses:
        d = Path(args.licenses)
        licenses(d, d.parent / SOUNDFONT, None)
        return
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    if len(args.target) > 1 and system() != "macos":
        sys.exit("more than one target only makes a universal macOS app")
    programs = build(args.target)
    sf = soundfont()
    ver = version()
    made = {"macos": macos, "windows": windows, "linux": linux}[system()](
        programs, sf, out, ver, args.target)
    for m in made if isinstance(made, list) else [made]:
        print(f"made {m}")


if __name__ == "__main__":
    main()
