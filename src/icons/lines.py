"""메뉴와 Git 목록의 선 그림을 그려 lines.txt와 lines.bin으로 바꾼다. 모양을 고칠 때만 쓴다.

    python3 lines.py <chromium 실행 파일>
"""

import sys
import zlib
from pathlib import Path

from draw import draw

SIZE = 80
# 한 변이 24인 자리에 그린 모양
SHAPES = {
    "git": '<circle cx="7" cy="5.5" r="2.4"/><circle cx="7" cy="18.5" r="2.4"/><circle cx="17" cy="8.5" r="2.4"/>'
    '<path d="M7 7.900v8.200M17 10.900c0 3.6-5 3.2-8.7 5.3"/>',
    "files": '<path d="M9 3.500h6.500l4 4V17H9zM15.5 3.500v4h4M9 7.500H4.500v13H15V17"/>',
    "diff": '<path d="M5 3.500h9.500L19 8v12.500H5zM12 8.500v6M9 11.500h6M9 17.500h6"/>',
    "edit": '<path d="M4 20l1-4.5 11-11L19.5 8l-11 11zM13.5 7L17 10.5"/>',
    "commit": '<circle cx="12" cy="12" r="3.8"/><path d="M2.5 12h5.700M15.8 12h5.7"/>',
    "cloud": '<path d="M7 18.500a4 4 0 0 1-.5-8 5.5 5.5 0 0 1 10.7-.8 4.4 4.4 0 0 1-.4 8.800z"/>',
    "stash": '<path d="M4 13.500v6h16v-6M4 13.500h5l1 2.500h4l1-2.500h5M4 13.500L6.5 8h11L20 13.500M8 4.500h8"/>',
    "tag": '<path d="M4 4h8l8.5 8.5-8 8L4 12z"/><circle cx="8.3" cy="8.3" r="1.2"/>',
    "module": '<path d="M12 3l8 4.500v9L12 21l-8-4.500v-9zM4 7.500l8 4.5 8-4.500M12 12v9"/>',
    "graph": '<circle cx="6" cy="5" r="2.2"/><circle cx="6" cy="19" r="2.2"/><circle cx="17.5" cy="12" r="2.2"/>'
    '<path d="M6 7.200v9.600M8 6.200l7.6 4.700M8 17.800l7.6-4.7"/>',
    "tree": '<path d="M3 5.500h6l2 2.500h10v11H3z"/>',
}
GRAY, WHITE, SOFT = "#c5c5c5", "#ffffff", "#9d9d9d"


def svg(shape, color, box, at, size, dot=""):
    """한 변이 box인 자리의 at에 한 변이 size인 모양을 놓는다"""
    line = f'fill="none" stroke="{color}" stroke-width="{36 / size}" stroke-linejoin="round" stroke-linecap="round"'
    x, y = at
    move = f'transform="translate({x} {y}) scale({size / 24})"'
    head = f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {box} {box}">'
    return f"{head}<g {move} {line}>{SHAPES[shape]}</g>{dot}</svg>".encode()


# 메뉴 그림은 글자 네 칸에 두 줄, 목록 그림은 두 칸에 한 줄을 차지한다
DOT = '<circle cx="31" cy="29" r="4.5" fill="#4fc1ff"/>'
images = {}
for shape in ["git", "files", "diff", "edit", "commit"]:
    for state, color in [("", SOFT), ("-on", WHITE)]:
        images[f"menu-{shape}{state}"] = svg(shape, color, 40, (4.5, 7), 26)
        if shape == "edit":
            images[f"menu-dot{state}"] = svg(shape, color, 40, (4.5, 7), 26, DOT)
for name, shape, color in [
    *[(s, s, GRAY) for s in ["git", "cloud", "stash", "tag", "module", "graph", "tree"]],
    ("branch", "git", "#73c991"),
    ("branch-main", "git", "#4fc1ff"),
    ("branch-remote", "git", "#c586c0"),
    ("folder", "tree", "#dcb67a"),
]:
    images[name] = svg(shape, color, 20, (1.5, 1.5), 17)
packed = [zlib.compress(px, 9) for px in draw(list(images.values()), SIZE, sys.argv[1])]
here = Path(__file__).parent
(here / "lines.txt").write_text("".join(f"{n}\t{len(z)}\n" for n, z in zip(images, packed)))
(here / "lines.bin").write_bytes(b"".join(packed))
