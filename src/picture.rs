//! 글자 칸 위에 그림을 놓는다. 그릴 수 있는지는 터미널에 물어본다.
//!
//! sixel은 픽셀을 글자 칸 위에 바로 칠하는 방식이고, kitty는 그림을 한 번 보내 두고
//! 자리를 뜻하는 글자를 놓는 방식이다. 둘 다 `Buffer`의 칸에 담으므로, 바뀐 칸만
//! 다시 그리는 것도 글자와 똑같이 된다.

use crate::icons::Icon;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::style::Color;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;
use std::num::NonZeroU16;

/// 가로와 세로의 픽셀 수
type Px = (u16, u16);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Sixel,
    Kitty,
}

pub struct Pictures {
    way: Way,
    /// 글자 한 칸의 크기
    cell: Px,
    /// 창 크기로 셈한 글자 한 칸의 크기. 알려 주지 않는 터미널도 있다
    window: Option<Px>,
    /// 만들어 둔 sixel. 그림의 몇째 줄인지마다 하나다
    made: HashMap<(Icon, Color, u16), String>,
    /// kitty에 이미 보낸 그림
    sent: HashSet<Icon>,
    /// 화면보다 먼저 터미널에 보낼 것
    out: String,
}

/// 그림을 그리는 방법과 글자 한 칸의 크기를 묻는 말. 모르는 터미널도 끝의 물음에는 답한다
#[cfg(unix)]
const ASK: &[u8] = b"\x1b_Gi=1,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t\x1b[c";

/// 터미널에 묻고 답을 그대로 돌려준다. 입력을 읽는 스레드를 켜기 전에 불러야 한다
#[cfg(unix)]
pub fn ask() -> Vec<u8> {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use std::io::{IsTerminal, Write, stdin, stdout};
    use std::time::{Duration, Instant};

    let mut said = vec![];
    let input = stdin();
    if !input.is_terminal() || stdout().write_all(ASK).and_then(|()| stdout().flush()).is_err() {
        return said;
    }
    let end = Instant::now() + Duration::from_secs(2);
    while kinds(&said).is_none() {
        let rest = Timespec::try_from(end.saturating_duration_since(Instant::now())).unwrap_or_default();
        if !matches!(poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&rest)), Ok(1..)) {
            break;
        }
        // 한 바이트씩 읽어 답 뒤에 친 키를 남겨 둔다
        let mut b = [0];
        match rustix::io::read(&input, &mut b) {
            Ok(1) => said.push(b[0]),
            _ => break,
        }
    }
    said
}

/// Windows용 crossterm은 터미널의 답을 읽는 길을 주지 않는다
#[cfg(not(unix))]
pub fn ask() -> Vec<u8> {
    vec![]
}

/// `머리 숫자;숫자 끝` 모양의 답에서 숫자를 꺼낸다
fn numbers(said: &[u8], head: &str, end: u8) -> Option<Vec<u16>> {
    let at = said.windows(head.len()).position(|w| w == head.as_bytes())? + head.len();
    let n = said[at..].iter().position(|b| !b.is_ascii_digit() && *b != b';')?;
    let s = std::str::from_utf8(&said[at..at + n]).ok()?;
    (said[at + n] == end).then(|| s.split(';').filter_map(|x| x.parse().ok()).collect())
}

/// 터미널이 할 수 있다고 답한 것들의 번호
fn kinds(said: &[u8]) -> Option<Vec<u16>> {
    numbers(said, "\x1b[?", b'c')
}

/// 창의 픽셀 수로 셈한 글자 한 칸의 크기
pub fn window_cell() -> Option<Px> {
    let w = crossterm::terminal::window_size().ok()?;
    let (x, y) = (w.width.checked_div(w.columns)?, w.height.checked_div(w.rows)?);
    (x > 0 && y > 0).then_some((x, y))
}

impl Pictures {
    /// 그림을 못 그리는 터미널이면 없다
    pub fn new(said: &[u8], window: Option<Px>) -> Option<Self> {
        // 둘 다 되면 sixel을 쓴다. kitty의 그림을 받으면서 자리 글자는 모르는 터미널이 있다
        let way = if kinds(said)?.iter().skip(1).any(|k| *k == 4) {
            Way::Sixel
        } else if said.windows(8).any(|w| w == b"_Gi=1;OK") {
            Way::Kitty
        } else {
            return None;
        };
        let told = match numbers(said, "\x1b[6;", b't').as_deref() {
            Some(&[h, w]) if h > 0 && w > 0 => Some((w, h)),
            _ => None,
        };
        // 크기를 답하지 않으면 sixel을 처음 만든 VT340의 크기로 본다
        let cell = told.or(window).unwrap_or((10, 20));
        Some(Self { way, cell, window, made: HashMap::new(), sent: HashSet::new(), out: String::new() })
    }

    /// 글자 크기가 바뀌었으면 그림도 새 크기로 만든다
    pub fn fit(&mut self, window: Option<Px>) {
        if let Some(c) = window.filter(|_| window != self.window) {
            (self.window, self.cell) = (window, c);
            self.made.clear();
        }
    }

    /// 화면을 보내기 전에 터미널에 보낼 것
    pub fn take(&mut self) -> String {
        std::mem::take(&mut self.out)
    }

    /// (x, y)부터 오른쪽으로 그림의 `row`째 줄을 놓는다. 줄마다 따로 놓아 창에 가린 줄만 뺄 수 있다
    pub fn put(&mut self, buf: &mut Buffer, x: u16, y: u16, icon: Icon, row: u16) {
        let wide = icon.cells().0;
        match self.way {
            Way::Sixel => {
                let bg = buf[(x, y)].bg;
                let cell = self.cell;
                let s = self.made.entry((icon, bg, row)).or_insert_with(|| sixel(icon, bg, cell, row));
                buf[(x, y)].set_symbol(s).set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::new(wide).unwrap()));
                // 그림이 사라질 때 나머지 칸도 다시 그리도록 빈칸과 다르게 둔다
                for x in x + 1..x + wide {
                    buf[(x, y)].set_diff_option(CellDiffOption::Skip);
                }
            }
            Way::Kitty => {
                if self.sent.insert(icon) {
                    self.out += &upload(icon);
                }
                // 글자색이 그림의 번호고, 덧붙인 부호가 몇째 줄 몇째 칸인지다
                const NTH: [char; 4] = ['\u{305}', '\u{30d}', '\u{30e}', '\u{310}'];
                for i in 0..wide {
                    let at = format!("\u{10eeee}{}{}", NTH[row as usize], NTH[i as usize]);
                    buf[(x + i, y)].set_symbol(&at).set_fg(Color::from_u32(kitty_id(icon)));
                }
            }
        }
    }
}

/// 다른 프로그램이 보낸 그림과 겹치지 않게 큰 번호를 쓴다
fn kitty_id(icon: Icon) -> u32 {
    0x70_0000 + icon.id() as u32
}

/// 그림을 보내 두고, 놓을 자리의 크기를 알린다. 한 번에 4,096글자까지 보낼 수 있고 그림은 모두 그보다 작다
fn upload(icon: Icon) -> String {
    let (id, data) = (kitty_id(icon), BASE64_STANDARD.encode(icon.packed()));
    let (size, (c, r)) = (icon.size(), icon.cells());
    format!("\x1b_Ga=T,U=1,q=2,i={id},f=32,o=z,s={size},v={size},c={c},r={r};{data}\x1b\\")
}

type Rgb = [u8; 3];

/// 한 변이 `size`인 그림을 `n`이 되게 줄이거나 늘리고 바탕색과 섞는다
fn scale(rgba: &[u8], size: usize, n: usize, bg: Rgb) -> Vec<Rgb> {
    let side = |i: usize| (i * size / n, ((i + 1) * size).div_ceil(n));
    let mut out = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            let ((top, bottom), (left, right)) = (side(y), side(x));
            let (mut sum, mut all) = ([0u32; 3], 0);
            for p in (top..bottom).flat_map(|v| (left..right).map(move |u| (v * size + u) * 4)) {
                let a = rgba[p + 3] as u32;
                for c in 0..3 {
                    sum[c] += rgba[p + c] as u32 * a + bg[c] as u32 * (255 - a);
                }
                all += 255;
            }
            out.push(sum.map(|s| (s / all) as u8));
        }
    }
    out
}

/// 자리를 가득 채운 바탕 한가운데에 그림을 놓고 `row`째 줄만 잘라 낸다. 커서는 제자리로 돌린다
fn sixel(icon: Icon, bg: Color, (cw, ch): Px, row: u16) -> String {
    let bg = match bg {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => [0x25, 0x25, 0x26],
    };
    let (size, (cols, rows)) = (icon.size(), icon.cells());
    let (w, h, all) = (cw as usize * cols as usize, ch as usize, ch as usize * rows as usize);
    let n = w.min(all);
    let rgba = miniz_oxide::inflate::decompress_to_vec_zlib(icon.packed()).unwrap_or(vec![0; size * size * 4]);
    let small = scale(&rgba, size, n, bg);
    let (left, top) = ((w - n) / 2, (all - n) / 2);
    let from = h * row as usize;
    let at = |x: usize, y: usize| match (x.checked_sub(left), y.checked_sub(top)) {
        (Some(x), Some(y)) if x < n && y < n => small[y * n + x],
        _ => bg,
    };
    // 색은 256가지까지 쓸 수 있다. 비슷한 색을 묶되 바탕은 옆 칸과 같은 색이어야 한다
    let near = |c: Rgb| if c == bg { c } else { c.map(|v| v.saturating_add(8) / 17 * 17) };
    let mut colors: BTreeMap<Rgb, usize> = BTreeMap::new();
    let grid: Vec<Vec<Rgb>> = (from..from + h).map(|y| (0..w).map(|x| near(at(x, y))).collect()).collect();
    for c in grid.iter().flatten() {
        let n = colors.len();
        // 넘치는 색은 바탕으로 둔다
        if n < 256 {
            colors.entry(*c).or_insert(n);
        }
    }
    let mut out = format!("\x1b7\x1bP0;1q\"1;1;{w};{h}");
    for (c, i) in &colors {
        let [r, g, b] = c.map(|v| (v as u32 * 100 + 127) / 255);
        let _ = write!(out, "#{i};2;{r};{g};{b}");
    }
    for band in grid.chunks(6) {
        for (c, i) in &colors {
            let bits: Vec<u8> =
                (0..w).map(|x| band.iter().enumerate().map(|(k, r)| u8::from(r[x] == *c) << k).sum()).collect();
            if bits.iter().any(|b| *b > 0) {
                let _ = write!(out, "#{i}");
                for run in bits.chunk_by(|a, b| a == b) {
                    let ch = (63 + run[0]) as char;
                    if run.len() > 3 {
                        let _ = write!(out, "!{}{ch}", run.len());
                    } else {
                        out.extend(std::iter::repeat_n(ch, run.len()));
                    }
                }
                out.push('$');
            }
        }
        out.push('-');
    }
    out + "\x1b\\\x1b8"
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::icons;

    fn way(said: &str, window: Option<Px>) -> Option<(Way, Px)> {
        Pictures::new(said.as_bytes(), window).map(|p| (p.way, p.cell))
    }

    #[test]
    fn the_answer_tells_how_to_draw() {
        let kitty = "\x1b_Gi=1;OK\x1b\\";
        assert_eq!(way("\x1b[6;20;10t\x1b[?61;4;6;7c", None), Some((Way::Sixel, (10, 20))));
        assert_eq!(way("\x1b[6;34;17t\x1b[?61;4c", Some((9, 18))), Some((Way::Sixel, (17, 34))));
        assert_eq!(way("\x1b[?61;4c", Some((9, 18))), Some((Way::Sixel, (9, 18))));
        assert_eq!(way("\x1b[6;0;0t\x1b[?61;4c", None), Some((Way::Sixel, (10, 20))));
        assert_eq!(way(&format!("{kitty}\x1b[?62;22c"), None), Some((Way::Kitty, (10, 20))));
        assert_eq!(way(&format!("{kitty}\x1b[?65;4c"), None).unwrap().0, Way::Sixel);
        // 앞 숫자는 터미널의 종류고 4는 뒤에 있을 때만 sixel이다
        for no in ["", "\x1b[?4c", "\x1b[?62;22c", "\x1b[?62;44c", "\x1b_Gi=1;ENOTSUP\x1b\\\x1b[?62c", kitty] {
            assert_eq!(way(no, None), None, "{no:?}");
        }
    }

    #[test]
    fn a_new_letter_size_makes_new_pictures() {
        let mut p = Pictures::new(b"\x1b[6;20;10t\x1b[?62;4c", None).unwrap();
        p.fit(None);
        assert_eq!(p.cell, (10, 20));
        p.made.insert((icons::file("a.py"), Color::Reset, 0), String::new());
        p.fit(Some((12, 24)));
        assert_eq!((p.cell, p.made.len()), ((12, 24), 0));
    }

    /// sixel을 다시 픽셀로 푼다
    fn read(s: &str, w: usize, h: usize) -> Vec<Vec<Option<Rgb>>> {
        let s = s.strip_prefix("\x1b7\x1bP0;1q").unwrap().strip_suffix("\x1b\\\x1b8").unwrap();
        let s = s.strip_prefix(&format!("\"1;1;{w};{h}")).unwrap();
        let mut out = vec![vec![None; w]; h];
        let (mut colors, mut now) = (HashMap::new(), 0);
        let (mut x, mut y, mut times) = (0, 0, 1);
        let mut c = s.chars().peekable();
        while let Some(k) = c.next() {
            let mut num = String::new();
            while (k == '#' || k == '!') && c.peek().is_some_and(|d| d.is_ascii_digit() || *d == ';') {
                num.push(c.next().unwrap());
            }
            let num: Vec<usize> = num.split(';').filter_map(|n| n.parse().ok()).collect();
            match k {
                '#' if num.len() == 5 => {
                    colors.insert(num[0], [2, 3, 4].map(|i| (num[i] * 255 / 100) as u8));
                }
                '#' => now = num[0],
                '!' => times = num[0],
                '$' => x = 0,
                '-' => (x, y) = (0, y + 6),
                _ => {
                    for _ in 0..std::mem::replace(&mut times, 1) {
                        for b in (0..6).filter(|b| (k as u8 - 63) >> b & 1 == 1) {
                            assert_eq!(out[y + b][x].replace(colors[&now]), None, "두 번 칠한 점");
                        }
                        x += 1;
                    }
                }
            }
        }
        out
    }

    #[test]
    fn a_sixel_fills_both_cells() {
        for (cw, ch) in [(10, 20), (9, 17), (8, 20), (30, 61)] {
            let (w, h) = (cw as usize * 2, ch as usize);
            let bg = Color::Rgb(0x25, 0x25, 0x26);
            let px = read(&sixel(icons::file("a.ts"), bg, (cw, ch), 0), w, h);
            assert!(px.iter().flatten().all(Option::is_some), "빈 점이 있음 {cw}x{ch}");
            // 모서리는 바탕색, 가운데 아래는 TypeScript의 파란색이다
            let close = |a: Rgb, b: Rgb| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) < 12);
            assert!(close(px[0][0].unwrap(), [0x25, 0x25, 0x26]));
            let blue = px.iter().flatten().filter(|p| close(p.unwrap(), [0x02, 0x88, 0xd1])).count();
            assert!(blue * 4 > w.min(h).pow(2), "{blue}");
        }
    }

    /// 두 줄짜리 그림을 줄마다 잘라도 이어 붙이면 한 그림이다
    #[test]
    fn a_tall_picture_is_cut_into_rows() {
        let bg = Color::Rgb(0x33, 0x33, 0x33);
        let icon = icons::line("menu-dot-on");
        let mut px = vec![];
        for row in 0..2 {
            px.extend(read(&sixel(icon, bg, (10, 20), row), 40, 20));
        }
        assert!(px.iter().flatten().all(Option::is_some));
        let paint =
            |r: std::ops::Range<usize>, f: fn(Rgb) -> bool| px[r].iter().flatten().filter(|p| f(p.unwrap())).count();
        let (white, blue) = (|c: Rgb| c.iter().all(|v| *v > 200), |c: Rgb| c[0] < 120 && c[2] > 200);
        assert!(paint(0..20, white) > 10 && paint(20..40, white) > 10);
        assert_eq!(paint(0..20, blue), 0, "점은 아랫줄에 있다");
        assert!(paint(20..40, blue) > 30);
    }
}
