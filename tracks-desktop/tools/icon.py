#!/usr/bin/env python3
"""Draw the app icon: a white tick on a rounded blue square.

    python3 tools/icon.py               # run from tracks-desktop/

Writes crates/tracks-app/icons/<size>.png. Standard library only.
"""
import pathlib
import struct
import zlib

OUT = pathlib.Path(__file__).resolve().parent.parent / "crates" / "tracks-app" / "icons"
BLUE = (0x2F, 0x6F, 0x9F)
WHITE = (0xFF, 0xFF, 0xFF)
# The tick, in a unit square: three points and a stroke width.
TICK = [(0.27, 0.53), (0.44, 0.69), (0.74, 0.33)]
STROKE = 0.055
RADIUS = 0.22
MARGIN = 0.04
SAMPLES = 4


def in_square(x, y):
    lo, hi = MARGIN, 1 - MARGIN
    if not (lo <= x <= hi and lo <= y <= hi):
        return False
    cx = min(max(x, lo + RADIUS), hi - RADIUS)
    cy = min(max(y, lo + RADIUS), hi - RADIUS)
    return (x - cx) ** 2 + (y - cy) ** 2 <= RADIUS ** 2


def near_segment(x, y, a, b):
    (ax, ay), (bx, by) = a, b
    dx, dy = bx - ax, by - ay
    t = max(0.0, min(1.0, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)))
    return (x - ax - t * dx) ** 2 + (y - ay - t * dy) ** 2 <= STROKE ** 2


def in_tick(x, y):
    return near_segment(x, y, TICK[0], TICK[1]) or near_segment(x, y, TICK[1], TICK[2])


def pixel(px, py, size):
    square = tick = 0
    for sy in range(SAMPLES):
        for sx in range(SAMPLES):
            x = (px + (sx + 0.5) / SAMPLES) / size
            y = (py + (sy + 0.5) / SAMPLES) / size
            if in_square(x, y):
                square += 1
                tick += in_tick(x, y)
    total = SAMPLES * SAMPLES
    if square == 0:
        return (0, 0, 0, 0)
    mix = tick / square
    rgb = tuple(round(BLUE[i] * (1 - mix) + WHITE[i] * mix) for i in range(3))
    return rgb + (round(255 * square / total),)


def chunk(kind, data):
    body = kind + data
    return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))


def png(size):
    rows = b"".join(
        b"\x00" + bytes(v for px in range(size) for v in pixel(px, py, size))
        for py in range(size)
    )
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b""))


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for size in (32, 128, 256, 512):
        (OUT / f"{size}x{size}.png").write_bytes(png(size))
        print(f"{size}x{size}.png")


if __name__ == "__main__":
    main()
