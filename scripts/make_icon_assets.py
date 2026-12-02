#!/usr/bin/env python3
"""Generate PdfMate app icon assets from a single vector-style drawing.

Outputs (all under assets/):
  icon.png      1024x1024 master PNG (also used for macOS runtime/dev)
  icon_256.png  256x256 PNG (Linux .deb / desktop file)
  icon.icns     macOS icon set (requires macOS `sips` + `iconutil`)
  icon.ico      Windows icon (256x256 PNG-compressed entry)

Only the Python standard library is required; sips/iconutil are macOS tools.
"""
import math
import os
import struct
import subprocess
import sys
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "assets")
SIZE = 1024
CORNER = 180  # rounded-square corner radius

# Palette
GRAD_A = (54, 71, 160)     # indigo
GRAD_B = (41, 150, 243)    # blue
PAPER = (250, 251, 253)
FOLD = (206, 211, 223)
LINE = (144, 202, 249)
RIBBON = (229, 57, 53)


def clamp(v, lo=0.0, hi=1.0):
    return lo if v < lo else hi if v > hi else v


def gamma(v):
    return int(round(255 * clamp(v)))


def rounded_rect_sdf(px, py, size, corner):
    """Signed distance (px outside > 0) of a rounded square centered at 0."""
    half = size / 2.0
    qx = abs(px) - (half - corner)
    qy = abs(py) - (half - corner)
    ox = max(qx, 0.0)
    oy = max(qy, 0.0)
    return math.hypot(ox, oy) + min(max(qx, qy), 0.0) - corner


def draw_pixel(px, py):
    """Return (r, g, b, a) floats 0-1 for icon-local pixel (center origin)."""
    s = SIZE
    c = s / 2.0
    x = px - c
    y = py - c

    # Rounded square with analytic anti-aliasing.
    d = rounded_rect_sdf(x, y, s - 4, CORNER)
    alpha = clamp(0.5 - d)

    # Diagonal gradient.
    t = clamp((px + py) / (2.0 * s))
    bg = tuple(a + (b - a) * t for a, b in zip(GRAD_A, GRAD_B))

    # Document sheet (folded corner top-right).
    x0, y0, x1, y1 = 262.0, 232.0, 762.0, 792.0
    fold = 90.0
    in_paper_x = x0 <= px <= x1
    in_paper_y = y0 <= py <= y1
    in_fold_zone = px > x1 - fold and py < y0 + fold
    # The cut triangle is above/left of the diagonal:
    cut = in_fold_zone and ((x1 - px) + (py - y0)) < fold

    color = None
    if in_paper_x and in_paper_y and not cut:
        color = PAPER
        # Fold flap: mirrored triangle below/right of the diagonal.
        if in_fold_zone and ((x1 - px) + (py - y0)) >= fold:
            depth = clamp(((x1 - px) + (py - y0) - fold) / fold)
            color = tuple(cc * (1.0 - 0.10 * depth) for cc in FOLD)
        # Text lines.
        for (lx0, lx1, ly) in [(318, 560, 470), (318, 640, 540), (318, 590, 610)]:
            if lx0 <= px <= lx1 and ly <= py <= ly + 26:
                color = LINE
        # Red ribbon bookmark sticking out of the paper top edge.
        if 300 <= px <= 352 and 180 <= py <= 420:
            # Notch at the ribbon bottom (V cut).
            tip_y = 420
            notch_half = 26
            if py >= tip_y - notch_half:
                offset = abs(px - 326)
                if (py - (tip_y - notch_half)) / notch_half > 1.0 - offset / notch_half:
                    color = None if py > y0 else color
                else:
                    color = RIBBON
            else:
                color = RIBBON

    if color is None:
        return (bg[0] / 255.0, bg[1] / 255.0, bg[2] / 255.0, alpha)
    return (color[0] / 255.0, color[1] / 255.0, color[2] / 255.0, alpha)


def write_png(path, size, get_rgba):
    """Minimal PNG writer (RGBA, no filtering)."""
    raw = bytearray()
    for y in range(size):
        raw.append(0)  # filter type 0
        for x in range(size):
            r, g, b, a = get_rgba(x, y)
            raw.extend((gamma(r), gamma(g), gamma(b), gamma(a)))

    def chunk(tag, data):
        out = struct.pack(">I", len(data)) + tag + data
        out += struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
        return out

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    with open(path, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n")
        f.write(chunk(b"IHDR", ihdr))
        f.write(chunk(b"IDAT", zlib.compress(bytes(raw), 9)))
        f.write(chunk(b"IEND", b""))


def make_pngs():
    source = os.path.join(ASSETS, "icon_source.png")
    icon = os.path.join(ASSETS, "icon.png")
    small = os.path.join(ASSETS, "icon_256.png")

    if os.path.exists(source):
        # Use the user-provided design as the master image.
        # The source should be square (1024x1024 recommended).
        print(f"using external source image: {source}")
        subprocess.run(
            ["sips", "-z", "1024", "1024", source, "--out", icon],
            check=True,
            capture_output=True,
        )
        subprocess.run(
            ["sips", "-z", "256", "256", source, "--out", small],
            check=True,
            capture_output=True,
        )
        return

    print("no icon_source.png found - drawing the built-in placeholder ...")
    write_png(icon, SIZE, draw_pixel)
    write_png(small, 256, lambda x, y: draw_pixel(x * 4, y * 4))
    print("wrote icon.png / icon_256.png")


def make_icns():
    if sys.platform != "darwin":
        print("skip .icns (not on macOS)")
        return
    iconset = os.path.join(ASSETS, "icon.iconset")
    os.makedirs(iconset, exist_ok=True)
    src = os.path.join(ASSETS, "icon.png")
    for name, size in [
        ("icon_16x16.png", 16),
        ("icon_16x16@2x.png", 32),
        ("icon_32x32.png", 32),
        ("icon_32x32@2x.png", 64),
        ("icon_128x128.png", 128),
        ("icon_128x128@2x.png", 256),
        ("icon_256x256.png", 256),
        ("icon_256x256@2x.png", 512),
        ("icon_512x512.png", 512),
        ("icon_512x512@2x.png", 1024),
    ]:
        subprocess.run(
            ["sips", "-z", str(size), str(size), src, "--out", os.path.join(iconset, name)],
            check=True,
            capture_output=True,
        )
    out = os.path.join(ASSETS, "icon.icns")
    subprocess.run(["iconutil", "-c", "icns", iconset, "-o", out], check=True)
    print("wrote icon.icns")


def make_ico():
    """Pack the 256x256 PNG into a minimal (PNG-compressed) .ico."""
    png = os.path.join(ASSETS, "icon_256.png")
    with open(png, "rb") as f:
        data = f.read()
    header = struct.pack("<HHH", 0, 1, 1)
    entry = struct.pack(
        "<BBBBHHII",
        0,  # width 256 -> stored as 0
        0,  # height 256 -> stored as 0
        0,
        0,
        1,  # color planes
        32,  # bits per pixel
        len(data),
        22,  # offset: 6 + 16
    )
    with open(os.path.join(ASSETS, "icon.ico"), "wb") as f:
        f.write(header + entry + data)
    print("wrote icon.ico")


def main():
    os.makedirs(ASSETS, exist_ok=True)
    make_pngs()
    make_icns()
    make_ico()


if __name__ == "__main__":
    main()
