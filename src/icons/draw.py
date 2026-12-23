"""SVG를 한꺼번에 그려 RGBA 픽셀로 바꾼다. make.py와 lines.py가 같이 쓴다."""

import struct
import subprocess
import tempfile
import zlib
from pathlib import Path

COLS = 40


def png(b):
    """RGBA PNG의 줄마다의 픽셀"""
    i, data, w = 8, b"", 0
    while i < len(b):
        n, kind = struct.unpack(">I4s", b[i : i + 8])
        if kind == b"IHDR":
            w, _, *form = struct.unpack(">IIBBBBB", b[i + 8 : i + 8 + n])
            assert form == [8, 6, 0, 0, 0], form
        if kind == b"IDAT":
            data += b[i + 8 : i + 8 + n]
        i += 12 + n
    data, step = zlib.decompress(data), w * 4 + 1
    rows, up = [], bytes(4 + w * 4)
    for y in range(0, len(data), step):
        kind, row = data[y], bytearray(4) + data[y + 1 : y + step]
        for x in range(4, len(row)):
            a, b, c = row[x - 4], up[x], up[x - 4]
            p = a + b - c
            near = min((abs(p - a), 0, a), (abs(p - b), 1, b), (abs(p - c), 2, c))[2]
            row[x] = (row[x] + (0, a, b, (a + b) // 2, near)[kind]) & 255
        rows.append(row[4:])
        up = row
    return rows


def draw(svgs, size, chrome):
    """그림마다 한 변이 size인 픽셀"""
    with tempfile.TemporaryDirectory() as t:
        imgs = ""
        for n, svg in enumerate(svgs):
            Path(t, f"{n}.svg").write_bytes(svg)
            at = f"left:{n % COLS * size}px;top:{n // COLS * size}px"
            imgs += f"<img src={n}.svg width={size} height={size} style='position:absolute;{at}'>"
        Path(t, "all.html").write_text(imgs)
        window = f"--window-size={COLS * size},{-(-len(svgs) // COLS) * size}"
        flags = ["--headless", "--no-sandbox", "--hide-scrollbars", "--default-background-color=00000000", window]
        subprocess.run([chrome, *flags, f"--screenshot={t}/all.png", f"file://{t}/all.html"], check=True)
        rows = png(Path(t, "all.png").read_bytes())
    out = []
    for n in range(len(svgs)):
        x, y = n % COLS * size * 4, n // COLS * size
        out.append(b"".join(bytes(r[x : x + size * 4]) for r in rows[y : y + size]))
        assert any(out[n][3::4]), n
    return out
