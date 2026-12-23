"""Material Icon Theme을 names.txt와 images.bin으로 바꾼다. 테마의 판을 올릴 때만 쓴다.

    python3 make.py <material-icon-theme 폴더> <chromium 실행 파일>
"""

import json
import struct
import subprocess
import sys
import tempfile
import zlib
from collections import Counter
from pathlib import Path

SIZE = 40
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


def main_color(px):
    """어두운 바탕에서 보이는 색 가운데 가장 넓은 색"""
    seen = Counter()
    for r, g, b, a in zip(*[iter(px)] * 4):
        if a == 255:
            seen[(r, g, b)] += 1
    bright = [c for c, _ in seen.most_common() if max(c) > 110]
    return "%02x%02x%02x" % (bright or [(0x90, 0xA4, 0xAE)])[0]


theme, chrome, here = Path(sys.argv[1]), sys.argv[2], Path(__file__).parent
d = json.loads((theme / "dist/material-icons.json").read_text())
maps = {"name": d["fileNames"], "end": d["fileExtensions"], "folder": d["folderNames"]}
used = {i for m in maps.values() for i in m.values()} | {d["file"], d["folder"]}
used |= {i + "-open" for i in {*d["folderNames"].values(), d["folder"]}}
icons = sorted(used)
with tempfile.TemporaryDirectory() as t:
    imgs = ""
    for n, i in enumerate(icons):
        svg = (theme / "dist" / d["iconDefinitions"][i]["iconPath"]).resolve()
        Path(t, f"{n}.svg").write_bytes(svg.read_bytes())
        at = f"left:{n % COLS * SIZE}px;top:{n // COLS * SIZE}px"
        imgs += f"<img src={n}.svg width={SIZE} height={SIZE} style='position:absolute;{at}'>"
    Path(t, "all.html").write_text(imgs)
    size = f"--window-size={COLS * SIZE},{-(-len(icons) // COLS) * SIZE}"
    flags = ["--headless", "--no-sandbox", "--hide-scrollbars", "--default-background-color=00000000", size]
    subprocess.run([chrome, *flags, f"--screenshot={t}/all.png", f"file://{t}/all.html"], check=True)
    rows = png(Path(t, "all.png").read_bytes())
images, lines = b"", []
for n, i in enumerate(icons):
    x, y = n % COLS * SIZE * 4, n // COLS * SIZE
    px = b"".join(bytes(r[x : x + SIZE * 4]) for r in rows[y : y + SIZE])
    assert any(px[3::4]), i
    z = zlib.compress(px, 9)
    lines.append(f"icon\t{i}\t{main_color(px)}\t{len(z)}")
    images += z
for kind, m in maps.items():
    by = {}
    for name, i in m.items():
        by.setdefault(i, set()).add(name.lower())
    lines += ["\t".join([kind, i, *sorted(by[i])]) for i in sorted(by)]
(here / "names.txt").write_text("\n".join(lines) + "\n")
(here / "images.bin").write_bytes(images)
