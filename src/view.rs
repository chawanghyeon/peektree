//! 오른쪽 코드 칸. 파일 하나나 여러 파일의 변경을 이어 붙여 보여 주고, 화면에 들어온 것만 읽는다.

use crate::diff::{Doc, Line, NONE, Row, follow};
use crate::edit::{Edit, Go};
use crate::git::{self, Change, Side};
use crate::store::{self, Seen};
use crate::text::{self, Text};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 줄 번호와 더하기 빼기 표시가 차지하는 칸
pub const GUTTER: u16 = 8;
/// 코드 칸이 이보다 좁으면 이전과 바뀐 코드를 위아래로 둔다
const NARROW: u16 = 92;
/// 화면 밖에서 미리 읽어 둘 파일 수와 메모리에 남겨 둘 파일 수
const AHEAD: usize = 3;
const KEEP: usize = 24;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// 지금 파일 전체
    File(String),
    /// 저장소 밖의 파일. 표준 라이브러리나 외부 패키지
    Outside(PathBuf),
    /// 커밋하지 않은 변경이나 stash의 파일 하나
    Diff(String),
    /// 커밋 하나가 바꾼 파일
    Commit(String, String),
    /// 기준 브랜치에서 갈라진 뒤의 모든 변경
    All,
}

/// 다시 찾아갈 자리
#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub path: String,
    /// 맨 위에 보이던 줄. 파일 이름이 맨 위였으면 None
    pub line: Option<Line>,
    /// 줄바꿈한 줄이면 몇 번째 조각인지. 그 줄 위의 접힌 줄이 맨 위였으면 -1
    pub part: i32,
}

/// 코드가 놓이는 폭
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    pub width: u16,
    pub height: u16,
}

impl Shape {
    pub fn split(self) -> bool {
        self.width > NARROW
    }

    /// 나란히 볼 때 한쪽의 폭
    pub fn half(self) -> u16 {
        self.width / 2
    }

    fn text(self, doc: &Doc) -> usize {
        let w = if doc.diff && self.split() { self.half() } else { self.width };
        // 오른쪽 끝 한 칸은 비워 둔다
        (w.saturating_sub(GUTTER + 1)).max(8) as usize
    }
}

#[derive(Debug, Default)]
pub enum Slot {
    #[default]
    Empty,
    Doc(Arc<Doc>),
    Note(String),
}

/// 화면에 놓을 한 줄. `part`는 줄바꿈한 조각의 번호
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    Name,
    Code { row: usize, part: u32 },
    Note,
    Blank,
}

#[derive(Debug, Default)]
pub struct Section {
    pub path: String,
    pub change: Option<Change>,
    /// 읽어야 할 내용. 바뀌면 다시 읽는다
    pub want: Option<(Side, Side)>,
    have: Option<(Side, Side)>,
    loading: Option<(Side, Side)>,
    pub slot: Slot,
    /// 줄마다 시작하는 화면 위치. 마지막은 전체 높이
    starts: Vec<u32>,
    shape: (usize, bool),
    /// 내용을 지운 뒤에도 높이를 기억한다
    height: Option<u32>,
}

impl Section {
    fn body(&self) -> u32 {
        match &self.slot {
            Slot::Doc(_) => self.starts.last().copied().unwrap_or(0),
            Slot::Note(_) => 1,
            Slot::Empty => self.height.unwrap_or_else(|| self.guess()),
        }
    }

    /// 읽기 전에 짐작하는 높이
    fn guess(&self) -> u32 {
        match self.change.as_ref().and_then(|c| c.lines) {
            Some((a, d)) => a.max(d) + 8,
            None => 3,
        }
    }

    fn fit(&mut self, s: Shape) {
        let Slot::Doc(d) = &self.slot else { return };
        let w = s.text(d);
        let split = d.diff && s.split();
        if self.shape == (w, split) && self.starts.len() == d.rows.len() + 1 {
            return;
        }
        let tall =
            |t: &text::Text, l: u32| if l == NONE { 0 } else { 1 + text::wraps(t.line(l as usize), w).len() as u32 };
        let mut y = 0;
        self.starts.clear();
        self.starts.reserve_exact(d.rows.len() + 1);
        self.starts.push(0);
        for r in &d.rows {
            y += match *r {
                Row::Line(b) => tall(&d.b, b),
                Row::Gap(_) => 1,
                Row::Same(_, b) if !split => tall(&d.b, b),
                Row::Same(a, b) => tall(&d.a, a).max(tall(&d.b, b)),
                Row::Changed(a, b) if split => tall(&d.a, a).max(tall(&d.b, b)),
                Row::Changed(a, b) => tall(&d.a, a) + tall(&d.b, b),
            };
            self.starts.push(y);
        }
        self.shape = (w, split);
        self.height = Some(y);
    }

    fn row(&self, y: u32) -> Option<(usize, u32)> {
        let i = self.starts.partition_point(|s| *s <= y).checked_sub(1)?;
        (i + 1 < self.starts.len()).then(|| (i, y - self.starts[i]))
    }
}

pub struct View {
    pub id: u64,
    pub mode: Mode,
    pub sections: Vec<Section>,
    /// 맨 위에 보이는 파일과 그 안에서의 높이
    pub top: (usize, u32),
    /// 읽고 나서 찾아갈 자리
    goto: Option<Goto>,
    /// 이동해 온 줄
    pub hit: Option<u32>,
    pub shape: Shape,
    /// 코드 대신 보여 줄 말
    pub note: Option<String>,
    /// 고치는 중이면 커서
    pub edit: Option<Edit>,
    /// 고치기 전이나 마지막으로 저장한 내용
    base: Option<Arc<Doc>>,
    seen: Seen,
}

#[derive(Clone, Debug)]
enum Goto {
    Hit(u32),
    Anchor(Anchor),
}

/// 읽을 파일
pub struct Load {
    pub index: usize,
    pub path: String,
    pub change: Option<Change>,
    pub want: (Side, Side),
}

impl View {
    pub fn new(id: u64, mode: Mode, shape: Shape) -> Self {
        Self {
            id,
            mode,
            sections: vec![],
            top: (0, 0),
            goto: None,
            hit: None,
            shape,
            note: None,
            edit: None,
            base: None,
            seen: None,
        }
    }

    pub fn hit(mut self, line: u32) -> Self {
        self.hit = Some(line);
        self.goto = Some(Goto::Hit(line));
        self
    }

    pub fn at(mut self, a: Option<Anchor>) -> Self {
        self.goto = a.map(Goto::Anchor);
        self
    }

    pub fn all(&self) -> bool {
        self.mode == Mode::All
    }

    pub fn height(&self, i: usize) -> u32 {
        // 전체 diff는 파일 이름과 파일 사이의 빈 줄이 더 있다
        self.sections[i].body() + if self.all() { 2 } else { 0 }
    }

    pub fn piece(&self, i: usize, y: u32) -> Piece {
        let y = match (self.all(), y) {
            (true, 0) => return Piece::Name,
            (true, y) => y - 1,
            (false, y) => y,
        };
        match &self.sections[i].slot {
            Slot::Doc(_) => self.sections[i].row(y).map_or(Piece::Blank, |(row, part)| Piece::Code { row, part }),
            _ if y == 0 => Piece::Note,
            _ => Piece::Blank,
        }
    }

    /// 보여 줄 파일 목록을 바꾼다. 내용이 그대로인 파일은 다시 읽지 않고, 보던 파일은 그 자리에 둔다.
    pub fn set(&mut self, list: Vec<(String, Option<Change>, (Side, Side))>) {
        // 고친 글자를 덮어쓰지 않는다
        if self.dirty() {
            return;
        }
        self.note = None;
        let at = self.sections.get(self.top.0).map(|s| s.path.clone());
        let mut old: std::collections::HashMap<String, Section> =
            self.sections.drain(..).map(|s| (s.path.clone(), s)).collect();
        let mut next = None;
        for (path, change, want) in list {
            let mut s = old.remove(&path).unwrap_or_default();
            (s.path, s.change, s.want) = (path, change, Some(want));
            if Some(&s.path) == at.as_ref() {
                next = Some(self.sections.len());
            }
            self.sections.push(s);
        }
        match next {
            Some(i) => self.top.0 = i,
            None => self.top = (self.top.0.min(self.sections.len().saturating_sub(1)), 0),
        }
        if let Some(Goto::Anchor(a)) = &self.goto {
            if let Some(i) = self.sections.iter().position(|s| s.path == a.path) {
                self.top = match (a.line, a.part) {
                    (None, -1) if i > 0 => (i - 1, self.height(i - 1) - 1),
                    _ => (i, 0),
                };
                if a.line.is_none() {
                    self.goto = None;
                }
            } else if !self.sections.is_empty() {
                self.goto = None;
            }
        }
    }

    /// 화면에 들어왔지만 아직 읽지 않은 파일
    pub fn wanted(&mut self) -> Vec<Load> {
        if self.sections.is_empty() {
            return vec![];
        }
        let (first, mut last) = (self.top.0.saturating_sub(AHEAD), self.top.0);
        let mut y = 0;
        while last < self.sections.len() && y < self.top.1 + self.shape.height as u32 * 2 {
            y += self.height(last);
            last += 1;
        }
        let last = (last + AHEAD).min(self.sections.len());
        let (low, high) = (self.top.0.saturating_sub(KEEP), last + KEEP);
        let mut out = vec![];
        for (i, s) in self.sections.iter_mut().enumerate() {
            if (first..last).contains(&i) {
                if s.want != s.have
                    && s.want != s.loading
                    && let Some(w) = &s.want
                {
                    s.loading = Some(w.clone());
                    out.push(Load { index: i, path: s.path.clone(), change: s.change.clone(), want: w.clone() });
                }
            } else if !(low..high).contains(&i) && !matches!(s.slot, Slot::Empty) {
                (s.slot, s.have, s.starts) = (Slot::Empty, None, vec![]);
            }
        }
        // 보이는 파일부터 읽는다
        out.sort_by_key(|l| (l.index < self.top.0, l.index));
        out
    }

    /// 읽은 내용을 넣고, 보던 줄을 같은 자리에 둔다
    pub fn loaded(&mut self, path: &str, want: (Side, Side), r: Result<Doc, String>) {
        let Some(i) = self.sections.iter().position(|s| s.path == path).filter(|_| !self.dirty()) else { return };
        // 고치는 중에는 저장하기 전에 읽기 시작한 옛 내용이 늦게 올 수 있다
        if self.edit.is_some() && self.sections[i].want.as_ref() != Some(&want) {
            return;
        }
        let mut at = None;
        if i == self.top.0 {
            if matches!(self.sections[i].slot, Slot::Doc(_)) {
                at = self.anchor();
            } else if self.top.1 > 0 {
                // 위로 올리다 들어온 파일은 아래쪽 끝이 화면에 맞춰져 있다
                let below = self.height(i).saturating_sub(self.top.1);
                self.put(i, want, r);
                self.top.1 = self.height(i).saturating_sub(below);
                return self.settle();
            }
        }
        let before = match &self.sections[i].slot {
            Slot::Doc(d) => Some(d.clone()),
            _ => None,
        };
        self.put(i, want, r);
        if let (Some(mut a), Some(old), Slot::Doc(new)) = (at, before, &self.sections[i].slot) {
            a.line = a.line.map(|l| match l {
                Line::New(n) => Line::New(follow(&old.b, &new.b, n)),
                Line::Old(n) => Line::Old(follow(&old.a, &new.a, n)),
            });
            self.hit = self.hit.map(|n| follow(&old.b, &new.b, n));
            if let Some(e) = &mut self.edit {
                e.follow(&new.b, follow(&old.b, &new.b, e.line as u32) as usize);
            }
            self.land(i, &a);
        }
        self.settle();
    }

    fn put(&mut self, i: usize, want: (Side, Side), r: Result<Doc, String>) {
        if !matches!(&r, Ok(d) if d.lock.is_none()) {
            self.edit = None;
        }
        let (shape, s) = (self.shape, &mut self.sections[i]);
        s.slot = match r.map(Arc::new) {
            // 커서가 있으면 고치는 모양을 지킨다
            Ok(d) if self.edit.is_some() => {
                let now = opened(&d.b);
                self.base = Some(d);
                Slot::Doc(now)
            }
            Ok(d) => Slot::Doc(d),
            Err(e) => Slot::Note(e),
        };
        s.have = Some(want);
        s.loading = None;
        s.starts.clear();
        s.fit(shape);
    }

    /// 기다리던 자리로 간다
    fn settle(&mut self) {
        let i = self.top.0;
        if let Some(Slot::Doc(d)) = self.sections.get(i).map(|s| &s.slot) {
            match self.goto.take() {
                Some(Goto::Hit(n)) => {
                    let row = d.find(Line::New(n));
                    let y = self.sections[i].starts.get(row).copied().unwrap_or(0);
                    self.top.1 = y.saturating_sub(self.shape.height as u32 / 3);
                }
                Some(Goto::Anchor(a)) if a.path == self.sections[i].path => self.land(i, &a),
                g => self.goto = g,
            }
        }
        self.clamp();
    }

    fn land(&mut self, i: usize, a: &Anchor) {
        let s = &self.sections[i];
        let Slot::Doc(d) = &s.slot else { return };
        let head = u32::from(self.all());
        self.top.1 = match a.line {
            // 다음 파일의 바로 위
            None if a.path != s.path => self.height(i) - 1,
            None => 0,
            Some(l) => {
                let row = d.find(l);
                let (y, end) = (s.starts.get(row).copied().unwrap_or(0), s.starts.get(row + 1).copied().unwrap_or(0));
                head + y.saturating_add_signed(a.part).min(end.saturating_sub(1).max(y))
            }
        };
    }

    /// 지금 맨 위에 보이는 자리
    pub fn anchor(&self) -> Option<Anchor> {
        // 아직 찾아가는 중이면 가려던 자리가 맞다
        if let Some(Goto::Anchor(a)) = &self.goto {
            return Some(a.clone());
        }
        self.sections.get(self.top.0)?;
        if let (Piece::Blank, Some(n)) = (self.piece(self.top.0, self.top.1), self.sections.get(self.top.0 + 1)) {
            // 파일 사이의 빈 줄은 다음 파일의 바로 위로 기억한다
            return Some(Anchor { path: n.path.clone(), line: None, part: -1 });
        }
        let s = &self.sections[self.top.0];
        let mut a = Anchor { path: s.path.clone(), line: None, part: 0 };
        if let Slot::Doc(d) = &s.slot
            && let Piece::Code { row, part } = self.piece(self.top.0, self.top.1)
        {
            a.line = d.line(row);
            a.part = if matches!(d.rows[row], Row::Gap(_)) { -1 } else { part as i32 };
        }
        Some(a)
    }

    /// 글자를 고쳤지만 저장하지 않았는지
    pub fn dirty(&self) -> bool {
        self.edit.is_some_and(|e| e.dirty)
    }

    /// 이 파일에 커서를 둔다. 고칠 수 없는 파일이면 그 이유
    pub fn edit_at(&mut self, line: usize, at: usize) -> Result<(), &'static str> {
        if let (None, Slot::Doc(d)) = (self.edit, &self.sections[0].slot) {
            if let Some(why) = d.lock {
                return Err(why);
            }
            let (now, was) = (opened(&d.b), d.clone());
            self.base = Some(was);
            self.write(now);
        }
        let mut e = self.edit.unwrap_or_default();
        e.seat(line, at);
        self.edit = Some(e);
        Ok(())
    }

    /// diff에 보이는 지금 코드를 파일 전체로 열고 커서를 둔다. 누른 줄은 화면의 `y`번째에 그대로 있다
    pub fn enter(&self, id: u64, i: usize, line: usize, at: usize, y: u32) -> Result<Self, &'static str> {
        let s = &self.sections[i];
        let mut v = Self::new(id, Mode::File(s.path.clone()), self.shape);
        let mut new = Section { path: s.path.clone(), ..Section::default() };
        if let Slot::Doc(d) = &s.slot {
            new.slot = Slot::Doc(Arc::new(Doc { mark: d.mark, lock: d.lock, ..Doc::file(d.b.clone()) }));
        }
        // 이미 읽은 내용이라 다시 읽지 않는다
        new.have = s.have.clone().map(|h| (Side::None, h.1));
        v.sections.push(new);
        v.edit_at(line, at)?;
        v.top.1 = v.caret().unwrap_or(0).saturating_sub(y);
        v.clamp();
        Ok(v)
    }

    fn write(&mut self, d: Arc<Doc>) {
        let (shape, s) = (self.shape, &mut self.sections[0]);
        s.slot = Slot::Doc(d);
        s.starts.clear();
        s.fit(shape);
    }

    /// 고치는 코드와 커서, 코드의 폭
    pub fn editing(&self) -> Option<(&Arc<Text>, Edit, usize)> {
        let Slot::Doc(d) = &self.sections.first()?.slot else { return None };
        Some((&d.b, self.edit?, self.shape.text(d)))
    }

    pub fn go(&mut self, to: Go) {
        let Some((t, mut e, w)) = self.editing() else { return };
        e.go(t, w, to);
        self.edit = Some(e);
        self.reveal();
    }

    /// 커서 자리에 글자를 넣는다
    pub fn insert(&mut self, s: &str) {
        let Some((t, e, _)) = self.editing().filter(|_| !s.is_empty()) else { return };
        let s = s.replace('\n', t.ending());
        let r = e.here(t);
        self.change(r, &s);
    }

    /// 커서 앞이나 뒤의 글자를 지운다
    pub fn erase(&mut self, back: bool) {
        if let Some(r) = self.editing().and_then(|(t, e, _)| e.erased(t, back)) {
            self.change(r, "");
        }
    }

    fn change(&mut self, r: std::ops::Range<usize>, s: &str) {
        let Some((t, mut e, _)) = self.editing() else { return };
        let end = r.start + s.len();
        let t = t.splice(r, s).open();
        e.put(&t, end);
        e.dirty = self.base.as_ref().is_none_or(|b| b.b.src != t.src);
        e.stale = true;
        self.edit = Some(e);
        // 글자를 더 고쳤으면 덮어쓸지 다시 묻는다
        self.seen = None;
        // 줄 번호가 달라지므로 이동해 온 줄은 더 표시하지 않는다
        self.hit = None;
        self.write(Arc::new(Doc::file(Arc::new(t))));
        self.reveal();
    }

    /// 뒤에서 색을 입힌 코드. 그사이 글자가 바뀌었으면 거짓
    pub fn painted(&mut self, t: Text) -> bool {
        let Some((now, mut e, _)) = self.editing() else { return true };
        let same = now.src == t.src;
        (e.painting, e.stale) = (false, !same);
        self.edit = Some(e);
        if same {
            self.write(Arc::new(Doc::file(Arc::new(t.open()))));
        }
        same
    }

    /// 커서를 없애고 디스크의 내용을 다시 읽게 한다. 저장하지 않은 글자는 버린다
    pub fn leave(&mut self) {
        (self.edit, self.seen) = (None, None);
        let Some(b) = self.base.take() else { return };
        self.write(b);
        (self.sections[0].have, self.sections[0].loading) = (None, None);
        self.clamp();
    }

    /// 고친 글자를 `dir`의 파일에 쓴다
    pub fn save(&mut self, dir: &Path) -> Result<(), String> {
        let (Some((now, mut e, _)), Some(base)) = (self.editing(), &self.base) else { return Ok(()) };
        let mark = if base.mark { store::MARK } else { "" };
        let bytes = |t: &Text| [mark, &t.src].concat().into_bytes();
        let (path, new) = (self.sections[0].path.clone(), bytes(now));
        let was = Doc { mark: base.mark, ..Doc::file(Arc::new(now.splice(0..0, ""))) };
        store::save(&dir.join(&path), &bytes(&base.b), &new, &mut self.seen)?;
        e.dirty = false;
        (self.edit, self.base, self.seen) = (Some(e), Some(Arc::new(was)), None);
        // 방금 쓴 내용이므로 다시 읽지 않는다
        let side = Some((Side::None, git::disk(dir, &path)));
        let s = &mut self.sections[0];
        (s.want, s.have, s.loading) = (side.clone(), side, None);
        Ok(())
    }

    /// 커서가 있는 줄의 높이
    fn caret(&self) -> Option<u32> {
        let (t, e, w) = self.editing()?;
        Some(self.sections[0].starts[e.line] + e.place(t, w).0 as u32)
    }

    /// 커서가 화면에 들어오게 한다
    fn reveal(&mut self) {
        let Some(y) = self.caret() else { return };
        let h = (self.shape.height as u32).max(1);
        self.goto = None;
        self.top = (0, self.top.1.clamp((y + 1).saturating_sub(h), y));
        self.clamp();
    }

    pub fn resize(&mut self, shape: Shape) {
        let a = self.anchor();
        self.shape = shape;
        for s in &mut self.sections {
            s.fit(shape);
        }
        if let (Some(a), None) = (a, &self.goto) {
            self.land(self.top.0, &a);
        }
        self.clamp();
    }

    pub fn scroll(&mut self, by: i64) {
        if self.sections.is_empty() {
            return;
        }
        self.goto = None;
        let (mut i, mut y) = (self.top.0, self.top.1 as i64 + by);
        while y < 0 && i > 0 {
            i -= 1;
            y += self.height(i) as i64;
        }
        while i + 1 < self.sections.len() && y >= self.height(i) as i64 {
            y -= self.height(i) as i64;
            i += 1;
        }
        self.top = (i, y.clamp(0, self.height(i).max(1) as i64 - 1) as u32);
        self.clamp();
    }

    /// 마지막 줄이 화면 아래쪽에 오면 더 내려가지 않는다
    fn clamp(&mut self) {
        let mut left = self.shape.height as u32;
        for i in (0..self.sections.len()).rev() {
            // 읽기 전에는 높이를 짐작할 뿐이라, 다 읽은 뒤에 맞춘다
            if matches!(self.sections[i].slot, Slot::Empty) {
                return;
            }
            let h = self.height(i);
            if h >= left {
                self.top = self.top.min((i, h - left));
                return;
            }
            left -= h;
        }
        self.top = (0, 0);
    }

    pub fn jump(&mut self, path: &str) {
        if let Some(i) = self.sections.iter().position(|s| s.path == path) {
            self.goto = None;
            self.top = (i, 0);
            self.clamp();
        }
    }

    /// 전체 높이와 지금 위치
    pub fn extent(&self) -> (u64, u64) {
        let mut at = self.top.1 as u64;
        let mut all = 0;
        for i in 0..self.sections.len() {
            let h = self.height(i) as u64;
            if i < self.top.0 {
                at += h;
            }
            all += h;
        }
        (at, all)
    }

    /// 전체 가운데 `at` 높이로 간다
    pub fn seek(&mut self, at: u64) {
        self.goto = None;
        let mut left = at;
        for i in 0..self.sections.len() {
            let h = self.height(i) as u64;
            if left < h {
                self.top = (i, left as u32);
                return self.clamp();
            }
            left -= h;
        }
        self.top = (self.sections.len().saturating_sub(1), 0);
        self.scroll(i32::MAX as i64);
    }

    /// 화면에 보이는 줄들
    pub fn screen(&self) -> impl Iterator<Item = (usize, Piece)> {
        let (mut i, mut y) = self.top;
        std::iter::from_fn(move || {
            while i < self.sections.len() && y >= self.height(i) {
                y = 0;
                i += 1;
            }
            if i >= self.sections.len() {
                return None;
            }
            y += 1;
            Some((i, self.piece(i, y - 1)))
        })
    }
}

fn opened(t: &Text) -> Arc<Doc> {
    Arc::new(Doc::file(Arc::new(t.splice(0..0, "").open())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Text;

    fn file(n: usize) -> Doc {
        Doc::file(Arc::new(Text::new((1..=n).map(|i| format!("line {i}\n")).collect())))
    }

    fn view(sizes: &[usize]) -> View {
        let mut v = View::new(1, Mode::All, Shape { width: 80, height: 10 });
        let side = |i: usize| (Side::None, Side::Blob(i.to_string()));
        v.set((0..sizes.len()).map(|i| (format!("f{i}"), None, side(i))).collect());
        for l in v.wanted() {
            let n = sizes[l.index];
            v.loaded(&l.path, l.want, Ok(file(n)));
        }
        v
    }

    #[test]
    fn scrolling_crosses_files_and_stops_at_both_ends() {
        let mut v = view(&[5, 5, 20]);
        v.scroll(8);
        assert_eq!(v.top, (1, 1));
        v.scroll(-3);
        assert_eq!(v.top, (0, 5));
        v.scroll(-100);
        assert_eq!(v.top, (0, 0));
        v.scroll(1000);
        assert_eq!(v.top, (2, 12));
        assert_eq!(v.screen().count(), 10);
        let (at, all) = v.extent();
        assert_eq!((at, all), (26, 36));
    }

    #[test]
    fn only_files_near_the_screen_are_read_and_kept() {
        let mut v = View::new(1, Mode::All, Shape { width: 80, height: 10 });
        v.set((0..1000).map(|i| (format!("f{i}"), None, (Side::None, Side::Blob(i.to_string())))).collect());
        for step in 0..200 {
            for l in v.wanted() {
                v.loaded(&l.path, l.want, Ok(file(5)));
            }
            v.scroll(if step < 199 { 30 } else { 0 });
        }
        v.wanted();
        let held = v.sections.iter().filter(|s| matches!(s.slot, Slot::Doc(_))).count();
        assert!(held < 80, "{held}개를 들고 있음");
        assert!(v.top.0 > 500);
    }

    #[test]
    fn reading_place_survives_edits_above() {
        let mut v = View::new(1, Mode::File("a".into()), Shape { width: 80, height: 10 });
        let key = |n: u64| (Side::None, Side::Disk { time: n, len: 0 });
        v.set(vec![("a".into(), None, key(1))]);
        let l = v.wanted().remove(0);
        v.loaded("a", l.want, Ok(file(100)));
        v.scroll(40);
        v.set(vec![("a".into(), None, key(2))]);
        assert_eq!(v.wanted().len(), 1);
        let new = format!("x\ny\n{}", (1..=100).map(|i| format!("line {i}\n")).collect::<String>());
        v.loaded("a", key(2), Ok(Doc::file(Arc::new(Text::new(new)))));
        assert_eq!(v.top, (0, 42));
        assert!(v.wanted().is_empty());
    }

    #[test]
    fn going_back_lands_on_the_same_line() {
        let mut v = view(&[5, 50, 5]);
        v.scroll(30);
        let a = v.anchor();
        assert_eq!(a.as_ref().map(|a| (a.path.as_str(), a.line)), Some(("f1", Some(Line::New(22)))));
        let mut w = View::new(2, Mode::All, v.shape).at(a.clone());
        w.set((0..3).map(|i| (format!("f{i}"), None, (Side::None, Side::Blob(i.to_string())))).collect());
        assert_eq!(w.anchor(), a, "읽기 전에도 돌아갈 자리를 안다");
        for l in w.wanted() {
            w.loaded(&l.path, l.want, Ok(file([5, 50, 5][l.index])));
        }
        assert_eq!(w.top, v.top);
    }

    #[test]
    fn the_space_between_files_survives_a_resize_and_a_reread() {
        let mut v = view(&[5, 50, 50]);
        v.scroll(58);
        assert_eq!(v.top, (1, 51));
        v.resize(Shape { width: 70, height: 10 });
        assert_eq!(v.top, (1, 51));
        v.loaded("f1", (Side::None, Side::None), Ok(file(60)));
        assert_eq!(v.top, (1, 61));
    }

    #[test]
    fn a_target_line_is_shown_in_the_upper_part() {
        let mut v = View::new(1, Mode::File("a".into()), Shape { width: 80, height: 30 }).hit(50);
        v.set(vec![("a".into(), None, (Side::None, Side::None))]);
        v.wanted();
        v.loaded("a", (Side::None, Side::None), Ok(file(100)));
        assert_eq!(v.top, (0, 40));
    }

    #[test]
    fn the_end_fills_the_screen_even_with_short_files() {
        let mut v = view(&[2, 2, 2, 2]);
        v.scroll(1000);
        assert_eq!(v.top, (1, 2));
        assert_eq!(v.screen().count(), 10);
        // 모두 들어가면 처음부터 보여 준다
        let mut v = view(&[2, 2]);
        v.scroll(1000);
        assert_eq!(v.top, (0, 0));
    }

    #[test]
    fn dragging_the_bar_goes_anywhere() {
        let mut v = view(&[5, 50, 50]);
        v.seek(3);
        assert_eq!(v.top, (0, 3));
        v.seek(20);
        assert_eq!((v.top, v.extent().0), ((1, 13), 20));
        v.seek(100_000);
        assert_eq!(v.top, (2, 42));
    }

    #[test]
    fn going_back_to_the_space_between_files() {
        let v = view(&[5, 50, 50]);
        let side = |i: usize| (Side::None, Side::Blob(i.to_string()));
        let a = Anchor { path: "f2".into(), line: None, part: -1 };
        let mut w = View::new(2, Mode::All, v.shape).at(Some(a));
        w.set((0..3).map(|i| (format!("f{i}"), None, side(i))).collect());
        for l in w.wanted() {
            w.loaded(&l.path, l.want, Ok(file([5, 50, 50][l.index])));
        }
        assert_eq!(w.top, (1, 51), "이름 한 줄과 코드 50줄 아래의 빈 줄");
        assert_eq!(w.piece(1, w.top.1), Piece::Blank);
    }

    #[test]
    fn a_file_read_while_scrolling_up_keeps_its_end_on_screen() {
        let mut v = View::new(1, Mode::All, Shape { width: 80, height: 10 });
        v.set((0..20).map(|i| (format!("f{i}"), None, (Side::None, Side::Blob(i.to_string())))).collect());
        v.jump("f10");
        v.scroll(-1);
        assert_eq!(v.top.0, 9);
        for l in v.wanted() {
            v.loaded(&l.path, l.want, Ok(file(40)));
        }
        assert_eq!(v.top, (9, v.height(9) - 1));
    }

    #[test]
    fn a_file_name_at_the_top_stays_after_a_resize() {
        let mut v = view(&[5, 50, 50]);
        v.jump("f1");
        v.resize(Shape { width: 60, height: 12 });
        assert_eq!(v.top, (1, 0));
        // 높이만 바뀌면 줄을 다시 나누지 않는다
        v.resize(Shape { width: 60, height: 15 });
        assert_eq!((v.top, v.height(1)), ((1, 0), 52));
    }

    #[test]
    fn a_removed_line_at_the_top_stays_after_an_edit() {
        let t = |s: String| Arc::new(Text::new(s));
        let n = |r: std::ops::Range<usize>| r.map(|i| format!("{i}\n")).collect::<String>();
        let old = t(n(0..60));
        let mut v = View::new(1, Mode::Diff("a".into()), Shape { width: 200, height: 10 });
        let key = |n: u64| (Side::Blob("x".into()), Side::Disk { time: n, len: 0 });
        v.set(vec![("a".into(), None, key(1))]);
        v.wanted();
        v.loaded("a", key(1), Ok(Doc::diff(old.clone(), t(n(0..10)))));
        v.scroll(12);
        let at = v.anchor().unwrap();
        assert!(matches!(at.line, Some(Line::Old(_))));
        v.set(vec![("a".into(), None, key(2))]);
        v.loaded("a", key(2), Ok(Doc::diff(old, t(format!("new\nnew\n{}", n(0..10))))));
        assert_eq!(v.anchor(), Some(at));
    }

    /// 저장하기 전에 읽기 시작한 옛 내용이 저장한 뒤에 와도 화면을 되돌리지 않는다
    #[test]
    fn a_late_read_does_not_undo_a_save() {
        let d = tempfile::tempdir().unwrap();
        let t = |s: &str| Ok(Doc::file(Arc::new(Text::new(s.into()))));
        std::fs::write(d.path().join("a"), "old\n").unwrap();
        let was = (Side::None, git::disk(d.path(), "a"));
        let mut v = View::new(1, Mode::File("a".into()), Shape { width: 80, height: 10 });
        v.set(vec![("a".into(), None, was.clone())]);
        v.wanted();
        v.loaded("a", was.clone(), t("old\n"));
        v.edit_at(0, 3).unwrap();
        v.insert("er");
        v.save(d.path()).unwrap();
        v.loaded("a", was, t("old\n"));
        assert_eq!(v.editing().unwrap().0.src, "older\n");
        assert!(v.wanted().is_empty(), "방금 쓴 내용은 다시 읽지 않는다");
        // 그 뒤에 바뀐 내용은 받는다
        let next = (Side::None, Side::Disk { time: 9, len: 9 });
        v.set(vec![("a".into(), None, next.clone())]);
        assert_eq!(v.wanted().len(), 1);
        v.loaded("a", next, t("oldest\n"));
        assert_eq!(v.editing().unwrap().0.src, "oldest\n");
    }
}
