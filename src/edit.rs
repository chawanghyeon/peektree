//! 코드에 둔 커서. 화면에서 옮겨 다니고 글자를 넣고 지울 자리를 정한다.

use crate::text::{Text, cells, hang, wraps};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edit {
    pub line: usize,
    /// 줄 안의 위치
    pub at: usize,
    /// 위아래로 옮기는 동안 지키는 칸
    goal: Option<usize>,
    /// 저장한 내용과 다른지
    pub dirty: bool,
    /// 색을 다시 입혀야 하는지
    pub stale: bool,
    /// 뒤에서 색을 다시 입히는 중인지
    pub painting: bool,
}

/// 커서를 옮기는 방법
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    Left,
    Right,
    Home,
    End,
    /// 화면에 보이는 줄 수만큼. 음수면 위로
    Rows(i64),
}

/// 줄바꿈한 조각들
fn pieces(line: &str, w: usize) -> Vec<Range<usize>> {
    let mut s = vec![0];
    s.extend(wraps(line, w));
    let ends = s[1..].iter().copied().chain([line.len()]).collect::<Vec<_>>();
    s.into_iter().zip(ends).map(|(a, b)| a..b).collect()
}

/// `i`번째 조각이 시작하는 칸
fn indent(line: &str, w: usize, i: usize) -> usize {
    if i == 0 { 0 } else { hang(line, w) }
}

fn inside<'a>(line: &'a str, r: &Range<usize>) -> impl Iterator<Item = crate::text::Cell<'a>> {
    let r = r.clone();
    cells(line).skip_while(move |c| c.at < r.start).take_while(move |c| c.at < r.end)
}

impl Edit {
    pub fn seat(&mut self, line: usize, at: usize) {
        (self.line, self.at, self.goal) = (line, at, None);
    }

    /// 파일에서의 위치
    fn offset(&self, t: &Text) -> usize {
        t.start(self.line) + self.at
    }

    /// 커서가 놓인 조각의 번호와 그 안에서의 칸
    pub fn place(&self, t: &Text, w: usize) -> (usize, usize) {
        let l = t.line(self.line);
        let p = pieces(l, w);
        let i = p.iter().rposition(|r| r.start <= self.at).unwrap_or(0);
        (i, indent(l, w, i) + inside(l, &(p[i].start..self.at)).map(|c| c.width).sum::<usize>())
    }

    pub fn go(&mut self, t: &Text, w: usize, to: Go) {
        let l = t.line(self.line);
        if let Go::Rows(n) = to {
            return self.rows(t, w, n);
        }
        self.goal = None;
        match to {
            Go::Left if self.at > 0 => self.at = before(l, self.at),
            Go::Left if self.line > 0 => (self.line, self.at) = (self.line - 1, t.line(self.line - 1).len()),
            Go::Right if self.at < l.len() => self.at = next(l, self.at),
            Go::Right if self.line + 1 < t.len() => (self.line, self.at) = (self.line + 1, 0),
            Go::Home => self.at = 0,
            Go::End => self.at = l.len(),
            _ => {}
        }
    }

    fn rows(&mut self, t: &Text, w: usize, n: i64) {
        let (mut i, x) = self.place(t, w);
        let goal = *self.goal.get_or_insert(x);
        let mut p = pieces(t.line(self.line), w);
        for _ in 0..n.abs() {
            if n < 0 && i > 0 {
                i -= 1;
            } else if n > 0 && i + 1 < p.len() {
                i += 1;
            } else {
                let Some(line) = self.line.checked_add_signed(n.signum() as isize).filter(|l| *l < t.len()) else {
                    // 더 갈 줄이 없으면 처음이나 끝에 선다
                    self.at = if n < 0 { 0 } else { p[i].end };
                    return;
                };
                self.line = line;
                p = pieces(t.line(line), w);
                i = if n < 0 { p.len() - 1 } else { 0 };
            }
        }
        let l = t.line(self.line);
        let mut x = indent(l, w, i);
        self.at = if p[i].end == l.len() { l.len() } else { before(l, p[i].end) };
        for c in inside(l, &p[i]) {
            x += c.width;
            if x > goal {
                self.at = c.at;
                break;
            }
        }
    }

    /// 지울 글자의 자리. 줄 끝에서는 줄바꿈을 지운다
    pub fn erased(&self, t: &Text, back: bool) -> Option<Range<usize>> {
        let mut to = *self;
        to.go(t, usize::MAX, if back { Go::Left } else { Go::Right });
        let (a, b) = (self.offset(t), to.offset(t));
        (a != b).then(|| a.min(b)..a.max(b))
    }

    pub fn here(&self, t: &Text) -> Range<usize> {
        let at = self.offset(t);
        at..at
    }

    /// 고친 뒤 파일의 이 위치에 선다
    pub fn put(&mut self, t: &Text, offset: usize) {
        let line = t.line_of(offset);
        self.seat(line, offset - t.start(line));
    }

    /// 파일이 바뀌어 줄이 옮겨졌을 때 따라간다
    pub fn follow(&mut self, t: &Text, line: usize) {
        let line = line.min(t.len() - 1);
        self.seat(line, t.line(line).floor_char_boundary(self.at));
    }
}

fn before(l: &str, at: usize) -> usize {
    l[..at].grapheme_indices(true).next_back().map_or(0, |g| g.0)
}

fn next(l: &str, at: usize) -> usize {
    at + l[at..].graphemes(true).next().map_or(0, str::len)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Text {
        Text::new(s.into()).open()
    }

    /// 폭 4에서 `abcdefghij`는 세 조각이다
    #[test]
    fn rows_are_walked_piece_by_piece() {
        let t = text("abcdefghij\nxy\n");
        let mut e = Edit::default();
        let places = |e: &mut Edit, to: Go, n: usize| {
            (0..n)
                .map(|_| {
                    e.go(&t, 4, to);
                    (e.line, e.at, e.place(&t, 4))
                })
                .collect::<Vec<_>>()
        };
        // 조각의 경계에서는 다음 조각의 첫 칸에 선다
        assert_eq!(places(&mut e, Go::Right, 5)[2..], [(0, 3, (0, 3)), (0, 4, (1, 0)), (0, 5, (1, 1))]);
        e.seat(0, 3);
        let down = [(0, 7, (1, 3)), (0, 10, (2, 2)), (1, 2, (0, 2)), (2, 0, (0, 0)), (2, 0, (0, 0))];
        assert_eq!(places(&mut e, Go::Rows(1), 5), down);
        // 지나온 짧은 줄에서도 처음 칸을 잊지 않는다
        let up = [(1, 2, (0, 2)), (0, 10, (2, 2)), (0, 7, (1, 3)), (0, 3, (0, 3)), (0, 0, (0, 0))];
        assert_eq!(places(&mut e, Go::Rows(-1), 5), up);
        // 한꺼번에 가도 하나씩 간 것과 같다
        e.seat(0, 3);
        assert_eq!(places(&mut e, Go::Rows(3), 1), [(1, 2, (0, 2))]);
        assert_eq!(places(&mut e, Go::Rows(-2), 1), [(0, 7, (1, 3))]);
        assert_eq!(places(&mut e, Go::Rows(9), 1), [(2, 0, (0, 0))]);
    }

    #[test]
    fn a_shrunken_file_keeps_the_cursor_inside() {
        let t = text("가나\nb");
        let mut e = Edit::default();
        for (from, line, want) in [((0, 4), 0, (0, 3)), ((0, 4), 1, (1, 1)), ((5, 0), 2, (1, 0)), ((5, 9), 7, (1, 1))] {
            e.seat(from.0, from.1);
            e.follow(&t, line);
            assert_eq!((e.line, e.at), want, "{from:?} {line}");
        }
    }

    /// 여러 글자로 이루어진 그림 글자도 한 번에 지운다
    #[test]
    fn a_joined_letter_is_one_letter() {
        let family = "👨\u{200d}👩";
        let t = text(&format!("a{family}b"));
        let mut e = Edit::default();
        e.seat(0, 1 + family.len());
        assert_eq!(e.erased(&t, true), Some(1..1 + family.len()));
        e.seat(0, 1);
        assert_eq!(e.erased(&t, false), Some(1..1 + family.len()));
    }
}
