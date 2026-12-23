//! 화면에 놓을 글자. 줄의 위치, 문법 색, 칸 수와 줄바꿈을 다룬다.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// 문법에 따른 글자의 종류. 색은 `theme`이 정한다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Tok {
    #[default]
    Plain,
    Variable,
    Parameter,
    Myself,
    Function,
    Builtin,
    Type,
    Constant,
    Keyword,
    Control,
    String,
    Escape,
    Number,
    Comment,
    Bracket0,
    Bracket1,
    Bracket2,
    Title,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub tok: Tok,
}

/// 함수나 클래스의 첫 줄과 마지막 줄. 바깥 것이 앞에 온다
pub type Scopes = Vec<(u32, u32)>;

/// 파일 하나의 글자
#[derive(Debug, Default, PartialEq)]
pub struct Text {
    pub src: String,
    starts: Vec<u32>,
    spans: Vec<Span>,
    pub scopes: Scopes,
}

impl Text {
    pub fn new(src: String) -> Self {
        let mut starts = Vec::with_capacity(src.len() / 32 + 1);
        if !src.is_empty() {
            starts.push(0);
            starts.extend(src.bytes().enumerate().filter(|x| x.1 == b'\n').map(|x| x.0 as u32 + 1));
            // 마지막 줄바꿈 뒤에는 줄이 없다
            if src.ends_with('\n') {
                starts.pop();
            }
        }
        starts.shrink_to_fit();
        Self { src, starts, ..Self::default() }
    }

    /// 고칠 때는 마지막 줄바꿈 뒤에도 커서가 설 줄이 있어야 한다
    pub fn open(mut self) -> Self {
        let end = self.src.len() as u32;
        if (self.src.is_empty() || self.src.ends_with('\n')) && self.starts.last() != Some(&end) {
            self.starts.push(end);
        }
        self
    }

    /// `r`을 `s`로 바꾼다. 색은 새로 입힐 때까지 원래 글자를 따라 옮겨 둔다
    pub fn splice(&self, r: std::ops::Range<usize>, s: &str) -> Self {
        let mut t = Self::new([&self.src[..r.start], s, &self.src[r.end..]].concat());
        let after = r.start + s.len();
        t.spans = self
            .spans
            .iter()
            .filter_map(|p| {
                let (a, b) = (p.start as usize, p.end as usize);
                let start = if a < r.start { a } else { after + a.saturating_sub(r.end) };
                let end = if b >= r.end { after + (b - r.end) } else { b.min(r.start) };
                (start < end).then_some(Span { start: start as u32, end: end as u32, tok: p.tok })
            })
            .collect();
        t
    }

    /// 파일에서 줄바꿈에 쓰는 글자
    pub fn ending(&self) -> &'static str {
        let crlf = self.src.find('\n').is_some_and(|i| self.src[..i].ends_with('\r'));
        if crlf { "\r\n" } else { "\n" }
    }

    /// 들여쓰기에 쓰는 글자. 탭으로 들여쓴 줄이 있으면 탭이다
    pub fn indent(&self) -> &'static str {
        if self.src.starts_with('\t') || self.src.contains("\n\t") { "\t" } else { "    " }
    }

    /// 파일의 `at` 위치가 있는 줄
    pub fn line_of(&self, at: usize) -> usize {
        self.starts.partition_point(|s| *s as usize <= at).saturating_sub(1)
    }

    /// 이 줄이 든 가장 안쪽 함수나 클래스의 첫 줄. 첫 줄 자신은 그 안이 아니다
    pub fn scope(&self, line: u32) -> Option<u32> {
        self.scopes.iter().rfind(|s| s.0 < line && line <= s.1).map(|s| s.0)
    }

    /// 글자마다 정한 종류로 색을 입힌다
    pub fn paint(&mut self, toks: &[Tok]) {
        let mut at = 0;
        for run in toks.chunk_by(|a, b| a == b) {
            let end = at + run.len();
            if run[0] != Tok::Plain {
                self.spans.push(Span { start: at as u32, end: end as u32, tok: run[0] });
            }
            at = end;
        }
        self.spans.shrink_to_fit();
    }

    pub fn len(&self) -> usize {
        self.starts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    pub fn start(&self, line: usize) -> usize {
        self.starts[line] as usize
    }

    /// 줄바꿈 글자를 뺀 한 줄
    pub fn line(&self, i: usize) -> &str {
        let Some(&s) = self.starts.get(i) else { return "" };
        let e = self.starts.get(i + 1).map_or(self.src.len(), |&e| e as usize);
        let l = &self.src[s as usize..e];
        let l = l.strip_suffix('\n').unwrap_or(l);
        l.strip_suffix('\r').unwrap_or(l)
    }

    pub fn lines(&self) -> impl Iterator<Item = &str> {
        (0..self.len()).map(|i| self.line(i))
    }

    /// 파일의 `at` 위치에 있는 글자의 종류
    pub fn tok(&self, at: usize) -> Tok {
        let i = self.spans.partition_point(|s| s.end as usize <= at);
        self.spans.get(i).filter(|s| s.start as usize <= at).map_or(Tok::Plain, |s| s.tok)
    }

    /// 줄의 `at` 위치에 걸친 이름
    pub fn word(&self, line: usize, at: usize) -> Option<std::ops::Range<usize>> {
        let l = self.line(line);
        let name = |c: char| c.is_alphanumeric() || c == '_';
        if !l.get(at..)?.starts_with(name) {
            return None;
        }
        let s = l[..at].rfind(|c| !name(c)).map_or(0, |i| i + l[i..].chars().next().map_or(1, char::len_utf8));
        let e = l[at..].find(|c| !name(c)).map_or(l.len(), |i| at + i);
        let t = self.tok(self.start(line) + s);
        let code = !matches!(t, Tok::String | Tok::Escape | Tok::Comment | Tok::Keyword | Tok::Control | Tok::Number);
        (code && !l[s..].starts_with(|c: char| c.is_ascii_digit())).then_some(s..e)
    }
}

const TAB: usize = 4;

/// 화면에 놓을 글자 한 칸 또는 두 칸
pub struct Cell<'a> {
    pub at: usize,
    pub text: &'a str,
    pub width: usize,
}

/// 줄을 칸으로 나눈다. 탭은 빈칸으로 펴고, 터미널이 명령으로 알아들을 수 있는 제어 글자는 `·`로 바꾼다.
pub fn cells(s: &str) -> impl Iterator<Item = Cell<'_>> {
    let mut x = 0;
    s.grapheme_indices(true).filter_map(move |(at, g)| {
        let (text, width) = match g {
            "\t" => {
                let n = TAB - x % TAB;
                (&"    "[..n], n)
            }
            _ if g.len() == 1 && g.as_bytes()[0] >= b' ' && g != "\x7f" => (g, 1),
            _ if g.contains(char::is_control) => ("·", 1),
            _ => (g, UnicodeWidthStr::width(g)),
        };
        x += width;
        (width > 0).then_some(Cell { at, text, width })
    })
}

pub fn width(s: &str) -> usize {
    if plain(s) { s.len() } else { cells(s).map(|c| c.width).sum() }
}

fn plain(s: &str) -> bool {
    s.bytes().all(|b| (b' '..0x7f).contains(&b))
}

/// 폭에 맞춰 줄을 나눌 때 두 번째부터의 시작 위치. 낱말 사이나 여는 괄호, 쉼표 뒤처럼
/// 읽기 좋은 자리에서 나눈다.
/// 두 번째부터는 `hang`만큼 들여써 놓이고, 폭을 채운 뒤의 빈칸 하나는 폭 밖에 놓일 수 있다
pub fn wraps(s: &str, width: usize) -> Vec<usize> {
    let width = width.max(TAB);
    if s.len() <= width && plain(s) {
        return vec![];
    }
    let hang = hang(s, width);
    let mut out = vec![];
    // 나눌 만한 마지막 자리와 그 앞까지의 칸
    let (mut x, mut good, mut last) = (0, None, "");
    for c in cells(s) {
        let word = c.text != " " && " ([{,;/".contains(last) && !")]},;".contains(c.text);
        // `a.b().c()`는 호출이 끝난 점 앞에서도 나눈다
        if x > width / 2 && (word || last == ")" && c.text == ".") {
            good = Some((c.at, x));
        }
        if x + c.width > width && !(x == width && c.text == " ") {
            let (at, used) = good.take().unwrap_or((c.at, x));
            out.push(at);
            x = hang + x - used;
        }
        x += c.width;
        last = c.text;
    }
    out
}

/// 줄바꿈한 두 번째 조각부터 들여쓰는 칸. 줄의 들여쓰기보다 두 칸 안쪽이고, 좁은 화면에서는 들여쓰지 않는다
pub fn hang(s: &str, width: usize) -> usize {
    if width < 20 {
        return 0;
    }
    let lead = &s[..s.len() - s.trim_start_matches([' ', '\t']).len()];
    (self::width(lead) + 2).min(width / 2)
}

/// 폭을 넘기 전까지의 길이
pub fn fit(s: &str, max: usize) -> usize {
    let mut x = 0;
    let over = cells(s).find(|c| {
        x += c.width;
        x > max
    });
    over.map_or(s.len(), |c| c.at)
}

/// 폭에 넘치면 끝을 …로 줄인다
pub fn clip(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let (mut x, mut out) = (0, String::new());
    for c in cells(s) {
        if x + c.width + 1 > max {
            break;
        }
        x += c.width;
        out += c.text;
    }
    if max > 0 {
        out.push('…');
    }
    out
}

/// 넘치면 끝을 남기고 가운데를 줄인다. 비슷한 이름은 끝에서 갈리는 일이 많다
pub fn squeeze(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let (mut from, mut tail) = (s.len(), 0);
    let all: Vec<Cell> = cells(s).collect();
    for c in all.iter().rev() {
        if tail + c.width > max / 3 {
            break;
        }
        (from, tail) = (c.at, tail + c.width);
    }
    // 앞부분은 넘치므로 늘 …로 끝난다
    clip(s, max - tail) + &s[from..]
}

/// 1234567 → 1,234,567
pub fn number(n: usize) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            o.push(',');
        }
        o.push(c);
    }
    o
}

/// 받침에 맞는 조사. `josa("이름", "을", "를")`
pub fn josa<'a>(word: &str, with: &'a str, without: &'a str) -> &'a str {
    let batchim = match word.chars().last() {
        Some(c @ '가'..='힣') => !(c as u32 - '가' as u32).is_multiple_of(28),
        // 영어 이름은 마지막 글자를 읽는 소리로 정한다
        Some(c) => "lmnrLMNR013678".contains(c),
        None => false,
    };
    if batchim { with } else { without }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_drop_their_ending() {
        let t = Text::new("a\r\nb\n\nc".into());
        assert_eq!(t.lines().collect::<Vec<_>>(), ["a", "b", "", "c"]);
        assert_eq!(Text::new("a\n".into()).len(), 1);
        assert_eq!(Text::new(String::new()).len(), 0);
    }

    #[test]
    fn long_lines_wrap_between_words() {
        let cut = |s: &'static str, w: usize| {
            let mut at = vec![0];
            at.extend(wraps(s, w));
            at.push(s.len());
            at.windows(2).map(|x| &s[x[0]..x[1]]).collect::<Vec<_>>()
        };
        assert_eq!(cut("Load::Err(e) => return vec![note(e)],", 20), ["Load::Err(e) => ", "return vec![note(", "e)],"]);
        // 이어지는 조각은 줄의 들여쓰기보다 두 칸 안쪽이라 그만큼 좁다
        assert_eq!(cut("    let i = if files > 0 { i.right(x) }", 24), ["    let i = if files > 0 ", "{ i.right(x) }"]);
        assert_eq!((hang("    let", 24), hang("let", 24), hang(&" ".repeat(50), 24), hang("    a", 19)), (6, 2, 12, 0));
        assert_eq!(cut("list.collect().unwrap_or_default();", 24), ["list.collect()", ".unwrap_or_default();"]);
        // 끊을 만한 자리가 너무 앞에 있으면 폭을 채운다
        assert_eq!(cut("a bcdefghijklmnopqrstuvwxyz", 20), ["a bcdefghijklmnopqrs", "tuvwxyz"]);
        // 폭을 꼭 채운 낱말 뒤의 빈칸은 오른쪽 끝에 비워 둔 칸에 들어간다
        assert_eq!(cut("abcdefghij klmnopqrs tuv", 20), ["abcdefghij klmnopqrs ", "tuv"]);
        assert_eq!(cut("한글도 낱말 사이에서 나눈다", 20), ["한글도 낱말 사이에서 ", "나눈다"]);
        for w in 4..60 {
            let s = "\tfn 이름(a: &str, b: [u8; 4]) -> Vec<(usize, usize)> { a.b().c(\"  두 칸  \") }          끝";
            let at = wraps(s, w);
            assert!(at.is_sorted_by(|a, b| a < b), "{w}: {at:?}");
            for (i, x) in cut(s, w).iter().enumerate() {
                let hang = if i == 0 { 0 } else { hang(s, w) };
                assert!(hang + width(x) <= w.max(4) + 1, "{w}: {x:?}");
            }
        }
    }

    #[test]
    fn long_lines_wrap_by_terminal_cells() {
        assert_eq!(wraps("abcdefgh", 4), [4]);
        // 한글은 두 칸이다
        assert_eq!(wraps("가나다라", 5), [6]);
        assert_eq!(wraps("\tabcd", 6), [3]);
        assert_eq!(width("\ta"), 5);
        assert_eq!(clip("가나다라", 5), "가나…");
        assert_eq!(squeeze("reject_sales_order_request_approval.py", 36), "reject_sales_order_requ…_approval.py");
        assert_eq!(squeeze("가나다라마바사", 9), "가나다…사");
        assert_eq!(squeeze("ab.py", 5), "ab.py");
        assert_eq!([0, 1, 2, 3].map(|n| squeeze("abcdef", n)), ["", "…", "a…", "a…f"]);
    }

    #[test]
    fn control_characters_never_reach_the_terminal() {
        assert_eq!(cells("a\x1b[2J").map(|c| c.text).collect::<String>(), "a·[2J");
    }

    #[test]
    fn a_word_is_found_only_in_code() {
        let mut t = Text::new("x = named  # named".into());
        let mut toks = vec![Tok::Plain; t.src.len()];
        toks[11..].fill(Tok::Comment);
        t.paint(&toks);
        assert_eq!(t.word(0, 6), Some(4..9));
        assert_eq!(t.word(0, 2), None);
        assert_eq!(t.word(0, 14), None);
    }

    /// 고친 자리 앞뒤의 색은 그 글자를 따라가고, 안에 끼어든 글자는 그 색을 잇는다
    #[test]
    fn colors_move_with_their_letters() {
        let mut t = Text::new("ab cd ef".into());
        let toks = [Tok::Keyword, Tok::Plain, Tok::Number, Tok::Plain, Tok::String];
        t.paint(&toks.iter().zip([2, 1, 2, 1, 2]).flat_map(|(t, n)| vec![*t; n]).collect::<Vec<_>>());
        let look = |t: &Text| {
            let c = |i| match t.tok(i) {
                Tok::Keyword => 'k',
                Tok::Number => 'n',
                Tok::String => 's',
                _ => '.',
            };
            (0..t.src.len()).map(c).collect::<String>()
        };
        assert_eq!(look(&t), "kk.nn.ss");
        for (r, s, src, want) in [
            (4..4, "XY", "ab cXYd ef", "kk.nnnn.ss"),
            (3..3, "X", "ab Xcd ef", "kk..nn.ss"),
            (5..5, "X", "ab cdX ef", "kk.nnn.ss"),
            (3..5, "", "ab  ef", "kk..ss"),
            (3..5, "XYZ", "ab XYZ ef", "kk.....ss"),
            (1..4, "", "ad ef", "kn.ss"),
            (4..7, "X", "ab cXf", "kk.n.s"),
            (0..8, "X", "X", "."),
        ] {
            let n = t.splice(r.clone(), s);
            assert_eq!((n.src.as_str(), look(&n).as_str()), (src, want), "{r:?} {s:?}");
            assert!(n.spans.iter().all(|s| s.start < s.end), "{:?}", n.spans);
        }
    }

    #[test]
    fn particles_follow_the_last_sound() {
        for (w, want) in [("이름", "을"), ("나무", "를"), ("total", "을"), ("place", "를"), ("v1", "을"), ("", "를")]
        {
            assert_eq!(josa(w, "을", "를"), want, "{w}");
        }
    }

    #[test]
    fn an_empty_text_has_no_line() {
        assert!(Text::default().is_empty() && !Text::new("a".into()).is_empty());
        assert_eq!(Text::default().line(3), "");
    }
}
