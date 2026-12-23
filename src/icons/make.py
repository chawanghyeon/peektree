"""Material Icon Theme을 names.txt와 images.bin으로 바꾼다. 테마의 판을 올릴 때만 쓴다.

    python3 make.py <material-icon-theme 폴더> <chromium 실행 파일>
"""

import json
import sys
import zlib
from collections import Counter
from pathlib import Path

from draw import draw

SIZE = 40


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
svgs = [(theme / "dist" / d["iconDefinitions"][i]["iconPath"]).resolve().read_bytes() for i in icons]
images, lines = b"", []
for i, px in zip(icons, draw(svgs, SIZE, chrome)):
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
