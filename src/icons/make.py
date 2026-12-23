"""Material Icon Theme을 names.txt와 images.bin으로 바꾼다. 테마의 판을 올릴 때만 쓴다.

    python3 make.py <material-icon-theme 폴더> <chromium 실행 파일>
"""

import json
import sys
import zlib
from pathlib import Path

from draw import draw

SIZE = 40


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
    lines.append(f"icon\t{i}\t{len(z)}")
    images += z
for kind, m in maps.items():
    by = {}
    for name, i in m.items():
        by.setdefault(i, set()).add(name.lower())
    lines += ["\t".join([kind, i, *sorted(by[i])]) for i in sorted(by)]
(here / "names.txt").write_text("\n".join(lines) + "\n")
(here / "images.bin").write_bytes(images)
