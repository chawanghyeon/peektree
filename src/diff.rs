//! 두 파일의 달라진 줄을 나란히 놓는다.

use crate::text::Text;
use imara_diff::{Algorithm, Diff, InternedInput};
use std::sync::Arc;

/// 바뀐 줄 앞뒤로 함께 보여 주는 줄 수
pub const CONTEXT: u32 = 3;

/// 한쪽에 줄이 없음을 뜻하는 줄 번호
pub const NONE: u32 = u32::MAX;

/// 화면의 한 줄. 줄 번호는 0부터 센다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Row {
    /// 파일을 그대로 보여 주는 줄
    Line(u32),
    /// 양쪽이 같은 줄
    Same(u32, u32),
    /// 지운 줄과 더한 줄
    Changed(u32, u32),
    /// 접어 둔 줄 수
    Gap(u32),
}

/// 한 파일의 코드. 그대로 보거나 이전과 나란히 본다.
#[derive(Debug, Default)]
pub struct Doc {
    pub a: Arc<Text>,
    pub b: Arc<Text>,
    pub rows: Vec<Row>,
    pub diff: bool,
    /// 파일 맨 앞에 BOM이 있는지. 글자에서는 뗐으므로 저장할 때 도로 붙인다
    pub mark: bool,
    /// 고칠 수 없으면 그 이유
    pub lock: Option<&'static str>,
}

impl Doc {
    pub fn file(t: Arc<Text>) -> Self {
        let rows = (0..t.len() as u32).map(Row::Line).collect();
        Self { b: t, rows, ..Self::default() }
    }

    /// 달라진 줄이 없으면 빈 줄 목록이다
    pub fn diff(a: Arc<Text>, b: Arc<Text>) -> Self {
        let mut rows = vec![];
        let (mut x, mut y) = (0, 0);
        let hunks = hunks(&a, &b);
        for (i, h) in hunks.iter().enumerate() {
            let near = h.before.start - x;
            // 앞 변경과의 사이가 가까우면 이어서 보여 주고, 멀면 접는다
            let (tail, head) = match (i, near) {
                (0, n) => (0, n.min(CONTEXT)),
                (_, n) if n <= CONTEXT * 2 => (n, 0),
                _ => (CONTEXT, CONTEXT),
            };
            rows.extend((0..tail).map(|k| Row::Same(x + k, y + k)));
            if near > tail + head {
                rows.push(Row::Gap(near - tail - head));
            }
            rows.extend((0..head).rev().map(|k| Row::Same(h.before.start - 1 - k, h.after.start - 1 - k)));
            let (n, m) = (h.before.len() as u32, h.after.len() as u32);
            rows.extend((0..n.max(m)).map(|k| {
                Row::Changed(
                    if k < n { h.before.start + k } else { NONE },
                    if k < m { h.after.start + k } else { NONE },
                )
            }));
            (x, y) = (h.before.end, h.after.end);
        }
        if !hunks.is_empty() {
            rows.extend((0..CONTEXT.min(a.len() as u32 - x)).map(|k| Row::Same(x + k, y + k)));
        }
        Self { a, b, rows, diff: true, ..Self::default() }
    }

    /// 이어진 변경마다 첫 화면 줄
    pub fn changes(&self) -> impl DoubleEndedIterator<Item = usize> {
        let changed = |i: usize| matches!(self.rows[i], Row::Changed(..));
        (0..self.rows.len()).filter(move |&i| changed(i) && (i == 0 || !changed(i - 1)))
    }

    /// 바뀐 코드의 이 줄이 접혀 있으면, 접힌 그 자리만 펼친 것
    pub fn unfold(&self, line: u32) -> Option<Self> {
        let mut rows = Vec::with_capacity(self.rows.len());
        // 다음에 올 이전 코드와 바뀐 코드의 줄
        let (mut x, mut y) = (0, 0);
        let mut found = false;
        let same = |x: u32, y: u32, n: u32| (0..n).map(move |k| Row::Same(x + k, y + k));
        for r in &self.rows {
            match *r {
                Row::Gap(n) if (y..y + n).contains(&line) => {
                    rows.extend(same(x, y, n));
                    found = true;
                }
                _ => rows.push(*r),
            }
            match *r {
                Row::Line(_) => return None,
                Row::Gap(n) => (x, y) = (x + n, y + n),
                Row::Same(a, b) => (x, y) = (a + 1, b + 1),
                Row::Changed(a, b) => {
                    (x, y) = (if a == NONE { x } else { a + 1 }, if b == NONE { y } else { b + 1 });
                }
            }
        }
        // 마지막 변경 뒤의 줄은 접은 표시 없이 빠져 있다
        let end = self.b.len() as u32;
        if (y..end).contains(&line) {
            rows.extend(same(x, y, end - y));
            found = true;
        }
        found.then(|| Self { a: self.a.clone(), b: self.b.clone(), rows, ..*self })
    }

    /// 줄 번호가 있는 화면 줄. 접혀 있으면 바로 다음 줄
    pub fn find(&self, at: Line) -> usize {
        let i = self.rows.iter().position(|r| match (*r, at) {
            (Row::Line(b) | Row::Same(_, b) | Row::Changed(_, b), Line::New(n)) => b != NONE && b >= n,
            (Row::Same(a, _) | Row::Changed(a, _), Line::Old(n)) => a != NONE && a >= n,
            _ => false,
        });
        i.unwrap_or(self.rows.len().saturating_sub(1))
    }

    /// 화면 줄에 있는 코드의 줄 번호. 접은 줄이면 다음 줄
    pub fn line(&self, row: usize) -> Option<Line> {
        self.rows.get(row..)?.iter().find_map(|r| match *r {
            Row::Line(b) | Row::Same(_, b) => Some(Line::New(b)),
            Row::Changed(_, b) if b != NONE => Some(Line::New(b)),
            Row::Changed(a, _) => Some(Line::Old(a)),
            Row::Gap(_) => None,
        })
    }
}

/// 이전 코드나 바뀐 코드의 줄 번호
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Old(u32),
    New(u32),
}

fn hunks(a: &Text, b: &Text) -> Vec<imara_diff::Hunk> {
    // 줄 끝 글자(\r\n과 \n)만 다른 줄은 같은 줄로 본다. Windows에서는 git이 파일을 꺼낼 때 바꾼다
    let mut input: InternedInput<&str> = InternedInput::default();
    input.update_before(a.lines());
    input.update_after(b.lines());
    let mut d = Diff::compute(Algorithm::Histogram, &input);
    d.postprocess_lines(&input);
    d.hunks().collect()
}

/// 파일이 바뀐 뒤 같은 코드가 놓인 줄. 그 줄이 지워졌으면 그 자리의 줄
pub fn follow(old: &Text, new: &Text, line: u32) -> u32 {
    let mut shift = 0i64;
    for h in hunks(old, new) {
        if h.before.end > line {
            if h.before.start <= line {
                return h.after.end.min(h.after.start + (line - h.before.start));
            }
            break;
        }
        shift = h.after.end as i64 - h.before.end as i64;
    }
    (line as i64 + shift).max(0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Arc<Text> {
        Arc::new(Text::new(s.into()))
    }

    fn lines(r: std::ops::RangeInclusive<u32>) -> String {
        r.map(|i| format!("{i}\n")).collect()
    }

    #[test]
    fn removed_and_added_lines_sit_side_by_side() {
        let d = Doc::diff(t("a\nb\nc\nd\n"), t("a\nB\nC\nX\nd\n"));
        assert_eq!(
            d.rows,
            [Row::Same(0, 0), Row::Changed(1, 1), Row::Changed(2, 2), Row::Changed(NONE, 3), Row::Same(3, 4)]
        );
    }

    #[test]
    fn far_lines_are_folded_with_their_count() {
        let b = lines(1..=40).replace("\n20\n", "\nx\n");
        let d = Doc::diff(t(&lines(1..=40)), t(&b));
        assert_eq!(d.rows[0], Row::Gap(16));
        assert_eq!(d.rows[1], Row::Same(16, 16));
        assert_eq!(d.rows[4], Row::Changed(19, 19));
        assert_eq!(d.rows.len(), 8);
        let b = b.replace("\n30\n", "\ny\n").replace("\n34\n", "\nz\n");
        let d = Doc::diff(t(&lines(1..=40)), t(&b));
        assert_eq!(
            d.rows.iter().filter(|r| matches!(r, Row::Gap(_))).collect::<Vec<_>>(),
            [&Row::Gap(16), &Row::Gap(3)]
        );
    }

    #[test]
    fn only_the_fold_with_the_line_opens() {
        let b = lines(1..=60).replace("\n20\n", "\nx\ny\n").replace("\n40\n", "\n");
        let d = Doc::diff(t(&lines(1..=60)), t(&b));
        let gaps = |d: &Doc| d.rows.iter().filter(|r| matches!(r, Row::Gap(_))).count();
        assert_eq!(gaps(&d), 2);
        for (line, want) in [(5, 1), (28, 1), (55, 2)] {
            let o = d.unfold(line).unwrap();
            assert_eq!(gaps(&o), want, "{line}");
            assert_eq!(o.line(o.find(Line::New(line))), Some(Line::New(line)));
            // 양쪽이 같은 줄이라고 한 줄은 정말 같고, 빠지거나 겹친 줄이 없다
            for r in &o.rows {
                if let Row::Same(a, b) = *r {
                    assert_eq!(o.a.line(a as usize), o.b.line(b as usize));
                }
            }
            assert!(o.unfold(line).is_none());
        }
        assert!(d.unfold(19).is_none() && d.unfold(60).is_none(), "이미 보이거나 없는 줄");
        assert!(Doc::file(t("a\n")).unfold(0).is_none());
    }

    #[test]
    fn line_endings_alone_are_not_changes() {
        assert!(Doc::diff(t("a\nb\n"), t("a\r\nb\r\n")).rows.is_empty());
        assert!(Doc::diff(t("a\nb"), t("a\nb\n")).rows.is_empty());
    }

    #[test]
    fn new_and_deleted_files_show_every_line() {
        assert_eq!(Doc::diff(t(""), t("a\nb\n")).rows, [Row::Changed(NONE, 0), Row::Changed(NONE, 1)]);
        assert_eq!(Doc::diff(t("a\n"), t("")).rows, [Row::Changed(0, NONE)]);
    }

    #[test]
    fn a_line_is_followed_after_edits() {
        let (a, b) = (t(&lines(1..=20)), t(&format!("new\nnew\n{}", lines(1..=20).replace("\n5\n", "\n"))));
        assert_eq!(follow(&a, &b, 2), 4);
        assert_eq!(b.line(follow(&a, &b, 10) as usize), "11");
        assert_eq!(b.line(follow(&a, &b, 4) as usize), "6");
    }

    #[test]
    fn rows_are_found_by_line() {
        let b = lines(1..=40).replace("\n20\n", "\nx\n");
        let d = Doc::diff(t(&lines(1..=40)), t(&b));
        assert_eq!(d.find(Line::New(19)), 4);
        assert_eq!(d.find(Line::New(2)), 1);
        assert_eq!(d.line(0), Some(Line::New(16)));
    }

    #[test]
    fn removed_lines_are_found_by_their_old_number() {
        let d = Doc::diff(t(&lines(1..=20)), t(&lines(1..=20).replace("\n8\n9\n", "\n")));
        let row = d.rows.iter().position(|r| *r == Row::Changed(7, NONE)).unwrap();
        assert_eq!(d.line(row), Some(Line::Old(7)));
        assert_eq!(d.find(Line::Old(7)), row);
        assert_eq!(d.find(Line::Old(8)), row + 1);
        assert_eq!(d.find(Line::Old(5)), row - 2);
    }
}
