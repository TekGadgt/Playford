#!/usr/bin/env python3
"""Makes the app's icons for each platform from the brand's logo (assets/logo,
copied from playford-brand in the website's repository).

The brand guide picks the logo by the height it is drawn at: the full one (P, f
and staff) from 64 pixels, the compact one (P and f) from 24, the small one (the P)
below that. Each icon size here follows it, on ivory.

    macos/Playford.icns          the macOS icon, a rounded square with room around
                                 it, as macOS icons are drawn
    windows/playford.ico         16 to 256 pixels, square
    linux/hicolor/...            PNGs from 16 to 512 pixels and the SVG, named for
                                 the app's ID, app.playford.Playford
    playford-cli/src/logo.txt    the compact logo in half blocks, 28 pixels tall,
                                 for `playford --version` in a terminal

Run from anywhere: python3 crates/playford-app/assets/icons/make.py
It needs ImageMagick (magick) and, for the .icns, macOS's iconutil. The results
are kept in the repository, so a build needs neither.
"""

import os
import re
import shutil
import subprocess
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
LOGO = os.path.join(HERE, "..", "logo")
APP_ID = "app.playford.Playford"
IVORY = "#F3EEE2"

# The logo for a size in pixels, and the share of the square it fills (from the
# brand's own app icons: the full logo in 360 of 512, the compact one in 328).
FULL = ("playford-full-light.svg", 360 / 512)
COMPACT = ("playford-compact-light.svg", 328 / 512)
SMALL = ("playford-small-light.svg", 400 / 512)


def logo_for(px):
    if px >= 64:
        return FULL
    if px >= 24:
        return COMPACT
    return SMALL


def read(name):
    text = open(os.path.join(LOGO, name)).read()
    x, y, w, h = map(float, re.search(r'viewBox="([^"]+)"', text).group(1).split())
    paths = "".join(re.findall(r"<path [^>]*/>", text))
    return x, y, max(w, h), paths


def icon_svg(px, mac=False):
    """The icon as SVG, `px` pixels square: the logo for that size on ivory, on a
    rounded square inset as macOS draws icons when `mac`."""
    name, share = logo_for(px)
    x, y, size, paths = read(name)
    canvas = 1024.0
    if mac:
        # macOS: the shape is 824 of 1024, centred, its corners rounded.
        inset, side, radius = 100.0, 824.0, 185.4
    else:
        inset, side, radius = 0.0, canvas, 0.0
    art = side * share
    at = inset + (side - art) / 2
    scale = art / size
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {canvas:g} {canvas:g}" '
        f'width="{px}" height="{px}">'
        f'<rect x="{inset:g}" y="{inset:g}" width="{side:g}" height="{side:g}" '
        f'rx="{radius:g}" fill="{IVORY}"/>'
        f'<g transform="translate({at:g} {at:g}) scale({scale:.6f}) translate({-x:g} {-y:g})">'
        f"{paths}</g></svg>"
    )


def png(svg, px, out):
    with tempfile.NamedTemporaryFile("w", suffix=".svg", delete=False) as f:
        f.write(svg)
        src = f.name
    try:
        # Drawn large and brought down, for smooth edges.
        subprocess.run(
            ["magick", "-background", "none", "-density", "384", f"MSVG:{src}",
             "-resize", f"{px}x{px}", "-strip", f"PNG32:{out}"],
            check=True,
        )
    finally:
        os.unlink(src)


def terminal(px, out):
    name, _ = COMPACT
    with tempfile.TemporaryDirectory() as tmp:
        raw = os.path.join(tmp, "logo.gray")
        subprocess.run(
            ["magick", "-background", "white", "-density", "384",
             f"MSVG:{os.path.join(LOGO, name)}", "-resize", f"{px}x{px}",
             "-colorspace", "gray", "-depth", "8", f"gray:{raw}"],
            check=True,
        )
        data = open(raw, "rb").read()
    ink = [[data[y * px + x] < 140 for x in range(px)] for y in range(px)]
    cols = [x for x in range(px) if any(ink[y][x] for y in range(px))]
    rows = [y for y in range(px) if any(ink[y])]
    lines = []
    for y in range(min(rows), max(rows) + 1, 2):
        line = ""
        for x in range(min(cols), max(cols) + 1):
            top = ink[y][x]
            bottom = y + 1 < px and ink[y + 1][x]
            line += "█" if top and bottom else "▀" if top else "▄" if bottom else " "
        lines.append(line.rstrip())
    with open(out, "w") as f:
        f.write("\n".join(lines) + "\n")


def main():
    # macOS
    mac = os.path.join(HERE, "macos")
    os.makedirs(mac, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "Playford.iconset")
        os.makedirs(iconset)
        for base in [16, 32, 128, 256, 512]:
            for scale in [1, 2]:
                px = base * scale
                suffix = "" if scale == 1 else "@2x"
                out = os.path.join(iconset, f"icon_{base}x{base}{suffix}.png")
                png(icon_svg(px, mac=True), px, out)
        if shutil.which("iconutil"):
            subprocess.run(
                ["iconutil", "-c", "icns", iconset, "-o", os.path.join(mac, "Playford.icns")],
                check=True,
            )
        else:
            print("iconutil not found (it is macOS's): macos/Playford.icns left as it was")

    # Windows
    win = os.path.join(HERE, "windows")
    os.makedirs(win, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        sizes = [16, 24, 32, 48, 64, 128, 256]
        files = []
        for px in sizes:
            out = os.path.join(tmp, f"{px}.png")
            png(icon_svg(px), px, out)
            files.append(out)
        subprocess.run(["magick", *files, os.path.join(win, "playford.ico")], check=True)

    # Linux
    linux = os.path.join(HERE, "linux", "hicolor")
    for px in [16, 24, 32, 48, 64, 128, 256, 512]:
        d = os.path.join(linux, f"{px}x{px}", "apps")
        os.makedirs(d, exist_ok=True)
        png(icon_svg(px), px, os.path.join(d, f"{APP_ID}.png"))
    d = os.path.join(linux, "scalable", "apps")
    os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, f"{APP_ID}.svg"), "w") as f:
        f.write(icon_svg(512).replace(' width="512" height="512"', ""))

    # The command-line tool's: the compact logo (24 to 63 pixels), each text cell
    # two pixels, one above the other, as half blocks.
    terminal(28, os.path.join(HERE, "..", "..", "..", "playford-cli", "src", "logo.txt"))

    # The window's own icon, at run time.
    png(icon_svg(256), 256, os.path.join(HERE, "window.png"))
    # On macOS the window's icon is the Dock's while the app runs outside a
    # bundle, so it takes the macOS shape.
    png(icon_svg(512, mac=True), 512, os.path.join(HERE, "window-macos.png"))


if __name__ == "__main__":
    main()
