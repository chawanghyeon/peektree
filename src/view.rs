//! 오른쪽 코드 칸. 파일 하나나 그 변경을 보여 준다.

use crate::diff::{CONTEXT, Doc, Line, NONE, Row, follow};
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
    /// 지난 커밋에 있는 파일 전체
    Past(String, String),
    /// 기준 브랜치에서 갈라진 뒤 바뀐 파일 하나
    Since(String),
}

/// 다시 찾아갈 자리
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// 맨 위에 보이던 줄
    line: Option<Line>,
    /// 줄바꿈한 줄이면 몇 번째 조각인지. 그 줄 위의 접힌 줄이 맨 위였으면 -1
    part: i32,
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

#[derive(Debug, Default)]
pub struct Page {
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
}

impl Page {
    fn height(&self) -> u32 {
        match &self.slot {
            Slot::Doc(_) => self.starts.last().copied().unwrap_or(0),
            _ => 1,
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
    }

    fn row(&self, y: u32) -> Option<(usize, u32)> {
        let i = self.starts.partition_point(|s| *s <= y).checked_sub(1)?;
        (i + 1 < self.starts.len()).then(|| (i, y - self.starts[i]))
    }
}

pub struct View {
    pub id: u64,
    pub mode: Mode,
    pub page: Option<Page>,
    /// 맨 위에 보이는 높이
    pub top: u32,
    /// 읽고 나서 찾아갈 자리
    goto: Option<Goto>,
    /// 이동해 온 줄
    pub hit: Option<u32>,
    /// 접힌 줄에 있는 `hit`을 보이려고 펼쳤으면 펼치기 전의 코드
    folded: Option<Arc<Doc>>,
    /// 다음이나 이전 변경으로 옮겨 왔으면 그 변경의 첫 줄
    pub mark: Option<Line>,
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
    /// 첫 변경이나 마지막 변경
    Change(End),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    First,
    Last,
}

/// 읽을 파일
pub struct Load {
    pub path: String,
    pub change: Option<Change>,
    pub want: (Side, Side),
}

impl View {
    pub fn new(id: u64, mode: Mode, shape: Shape) -> Self {
        Self {
            id,
            mode,
            page: None,
            top: 0,
            goto: None,
            hit: None,
            folded: None,
            mark: None,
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

    /// 다 읽으면 이 변경으로 간다
    pub fn start(&mut self, e: End) {
        self.goto = Some(Goto::Change(e));
    }

    /// 보여 줄 파일. 내용이 그대로면 다시 읽지 않는다
    pub fn set(&mut self, path: String, change: Option<Change>, want: (Side, Side)) {
        // 고친 글자를 덮어쓰지 않는다
        if self.dirty() {
            return;
        }
        self.note = None;
        let p = self.page.get_or_insert_default();
        (p.path, p.change, p.want) = (path, change, Some(want));
    }

    /// 코드 대신 말을 보여 준다
    pub fn say(&mut self, note: String) {
        (self.page, self.note) = (None, Some(note));
    }

    /// 아직 읽지 않은 내용
    pub fn wanted(&mut self) -> Option<Load> {
        let p = self.page.as_mut()?;
        let want = p.want.clone().filter(|w| Some(w) != p.have.as_ref() && Some(w) != p.loading.as_ref())?;
        p.loading = Some(want.clone());
        Some(Load { path: p.path.clone(), change: p.change.clone(), want })
    }

    /// 읽은 내용을 넣고, 보던 줄을 같은 자리에 둔다
    pub fn loaded(&mut self, want: (Side, Side), r: Result<Doc, String>) {
        let Some(p) = self.page.as_ref().filter(|_| !self.dirty()) else { return };
        // 고치는 중에는 저장하기 전에 읽기 시작한 옛 내용이 늦게 올 수 있다
        if self.edit.is_some() && p.want.as_ref() != Some(&want) {
            return;
        }
        let old = if let Slot::Doc(d) = &p.slot { Some(d.clone()) } else { None };
        let mut at = self.anchor();
        self.put(want, r);
        if let (Some(a), Some(old), Some(new)) = (&mut at, &old, self.doc().cloned()) {
            let moved = |l| match l {
                Line::New(n) => Line::New(follow(&old.b, &new.b, n)),
                Line::Old(n) => Line::Old(follow(&old.a, &new.a, n)),
            };
            (a.line, self.mark) = (a.line.map(moved), self.mark.map(moved));
            self.hit = self.hit.map(|n| follow(&old.b, &new.b, n));
            if let Some(e) = &mut self.edit {
                e.follow(&new.b, follow(&old.b, &new.b, e.line as u32) as usize);
            }
        }
        self.point(self.hit);
        if let (Some(a), Some(_)) = (at, old) {
            self.land(a);
        }
        self.settle();
    }

    /// 읽은 코드
    pub fn doc(&self) -> Option<&Arc<Doc>> {
        if let Slot::Doc(d) = &self.page.as_ref()?.slot { Some(d) } else { None }
    }

    fn put(&mut self, want: (Side, Side), r: Result<Doc, String>) {
        if !matches!(&r, Ok(d) if d.lock.is_none()) {
            self.edit = None;
        }
        let (shape, Some(s)) = (self.shape, &mut self.page) else { return };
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
        self.folded = None;
    }

    /// 표시할 줄을 정한다. diff의 접힌 줄이면 그 자리만 펼치고, 전에 펼친 자리는 도로 접는다
    fn point(&mut self, hit: Option<u32>) {
        self.hit = hit;
        let Some(now) = self.doc().cloned() else { return };
        let whole = self.folded.take().unwrap_or_else(|| now.clone());
        let open = hit.and_then(|n| whole.unfold(n)).map(Arc::new);
        self.folded = open.as_ref().map(|_| whole.clone());
        let new = open.unwrap_or(whole);
        if !Arc::ptr_eq(&new, &now) {
            self.write(new);
        }
    }

    /// 접힌 줄을 펼쳐 보이고 있는지
    pub fn unfolded(&self) -> bool {
        self.folded.is_some()
    }

    /// 읽고 있는 코드의 위치. 커서가 있으면 커서, 없으면 맨 위에 보이는 줄이다
    pub fn reading(&self) -> usize {
        if let Some((t, e, _)) = self.editing() {
            return e.here(t).start;
        }
        let Some((d, (row, _))) = self.doc().zip(self.page.as_ref().and_then(|p| p.row(self.top))) else { return 0 };
        // 접힌 줄이 맨 위에 있으면 접힌 첫 줄부터 읽는 것이다
        let hidden = if let Row::Gap(n) = d.rows[row] { n } else { 0 };
        let line = d.rows[row..].iter().find_map(|r| match *r {
            Row::Line(b) | Row::Same(_, b) | Row::Changed(_, b) if b != NONE => Some(b - hidden),
            _ => None,
        });
        line.map_or(d.b.src.len(), |l| d.b.start(l as usize))
    }

    /// 코드의 이 위치로 간다. 이미 보이면 화면을 옮기지 않는다
    pub fn aim(&mut self, at: usize) {
        let Some(t) = self.doc().map(|d| d.b.clone()) else { return };
        let line = t.line_of(at);
        let at = at - t.start(line);
        self.point(Some(line as u32));
        if let Some(e) = &mut self.edit {
            e.seat(line, at);
        }
        let (y, h) = (self.height_at(line, at), self.shape.height as u32);
        self.goto = None;
        if !(self.top..self.top + h).contains(&y) {
            self.top = y.saturating_sub(h / 3);
        }
        self.clamp();
    }

    /// 바뀐 코드의 글자가 놓인 높이
    fn height_at(&self, line: usize, at: usize) -> u32 {
        let Some(d) = self.doc() else { return 0 };
        let (row, w) = (d.find(Line::New(line as u32)), self.shape.text(d));
        let tall = |t: &Text, l: usize| text::wraps(t.line(l), w).iter().filter(|c| **c <= at).count();
        // 위아래로 놓이면 지운 줄이 먼저 나온다
        let old = match d.rows[row] {
            Row::Changed(a, _) if a != NONE && !self.shape.split() => 1 + text::wraps(d.a.line(a as usize), w).len(),
            _ => 0,
        };
        self.starts()[row] + (old + tall(&d.b, line)) as u32
    }

    /// 찾기 전에 보던 자리, 표시한 줄, 커서로 돌아간다
    pub fn restore(&mut self, at: Option<Anchor>, hit: Option<u32>, seat: Option<(usize, usize)>) {
        self.point(hit);
        if let (Some(e), Some((line, at))) = (&mut self.edit, seat) {
            e.seat(line, at);
        }
        if let Some(a) = at {
            self.land(a);
        }
        self.clamp();
    }

    /// 기다리던 자리로 간다
    fn settle(&mut self) {
        if let Some(d) = self.doc().cloned() {
            match self.goto.take() {
                Some(Goto::Hit(n)) => {
                    let y = self.starts().get(d.find(Line::New(n))).copied().unwrap_or(0);
                    self.top = y.saturating_sub(self.shape.height as u32 / 3);
                }
                Some(Goto::Anchor(a)) => self.land(a),
                Some(Goto::Change(e)) => {
                    let row = if e == End::First { d.changes().next() } else { d.changes().next_back() };
                    self.stop(row);
                }
                None => {}
            }
        }
        self.clamp();
    }

    fn starts(&self) -> &[u32] {
        self.page.as_ref().map_or(&[], |p| &p.starts)
    }

    fn land(&mut self, a: Anchor) {
        let Some(d) = self.doc() else { return };
        self.top = a.line.map_or(0, |l| {
            let (row, s) = (d.find(l), self.starts());
            let (y, end) = (s.get(row).copied().unwrap_or(0), s.get(row + 1).copied().unwrap_or(0));
            y.saturating_add_signed(a.part).min(end.saturating_sub(1).max(y))
        });
    }

    /// 지금 맨 위에 보이는 자리
    pub fn anchor(&self) -> Option<Anchor> {
        // 아직 찾아가는 중이면 가려던 자리가 맞다
        if let Some(Goto::Anchor(a)) = &self.goto {
            return Some(*a);
        }
        let d = self.doc()?;
        let (row, part) = self.page.as_ref()?.row(self.top)?;
        Some(Anchor { line: d.line(row), part: if matches!(d.rows[row], Row::Gap(_)) { -1 } else { part as i32 } })
    }

    /// 글자를 고쳤지만 저장하지 않았는지
    pub fn dirty(&self) -> bool {
        self.edit.is_some_and(|e| e.dirty)
    }

    /// 이 파일에 커서를 둔다. 고칠 수 없는 파일이면 그 이유
    pub fn edit_at(&mut self, line: usize, at: usize) -> Result<(), &'static str> {
        if let (None, Some(d)) = (self.edit, self.doc()) {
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
    pub fn enter(&self, id: u64, line: usize, at: usize, y: u32) -> Result<Self, &'static str> {
        let mut new = Page::default();
        if let Some(s) = &self.page {
            new.path.clone_from(&s.path);
            // 이미 읽은 내용이라 다시 읽지 않는다
            new.have = s.have.clone().map(|h| (Side::None, h.1));
        }
        let mut v = Self::new(id, Mode::File(new.path.clone()), self.shape);
        if let Some(d) = self.doc() {
            new.slot = Slot::Doc(Arc::new(Doc { mark: d.mark, lock: d.lock, ..Doc::file(d.b.clone()) }));
        }
        v.page = Some(new);
        v.edit_at(line, at)?;
        v.top = v.caret().unwrap_or(0).saturating_sub(y);
        v.clamp();
        Ok(v)
    }

    /// 다음이나 이전 변경으로 간다. 이 파일에 더 없으면 거짓
    pub fn step(&mut self, down: bool) -> bool {
        let Some(d) = self.doc() else { return false };
        // 옮겨 온 변경이 화면에 있으면 거기서, 아니면 보이는 자리에서 이어 간다
        let screen = self.top..self.top + self.shape.height as u32;
        let now = self.mark.map(|l| d.find(l)).filter(|r| screen.contains(&self.starts()[*r]));
        let row = match (now, down) {
            (Some(r), true) => d.changes().find(|c| *c > r),
            (Some(r), false) => d.changes().rfind(|c| *c < r),
            (None, true) => d.changes().find(|c| self.seat(d, *c) > self.top),
            (None, false) => d.changes().rfind(|c| self.seat(d, *c) < self.top),
        };
        self.stop(row);
        row.is_some()
    }

    /// 변경의 앞 줄들까지 보이게 할 때 맨 위에 놓일 높이
    fn seat(&self, d: &Doc, row: usize) -> u32 {
        let same = d.rows[..row].iter().rev().take(CONTEXT as usize).take_while(|r| matches!(r, Row::Same(..))).count();
        let from = row - same;
        let from = from - usize::from(from > 0 && matches!(d.rows[from - 1], Row::Gap(_)));
        // 앞 줄이 길게 줄바꿈되어도 변경이 화면 위쪽에 있게 한다
        self.starts()[from].max(self.starts()[row].saturating_sub(self.shape.height as u32 / 3))
    }

    /// 화면 줄 `row`에서 시작하는 변경에 선다
    fn stop(&mut self, row: Option<usize>) {
        let (Some(d), Some(row)) = (self.doc(), row) else { return };
        (self.mark, self.top) = (d.line(row), self.seat(d, row));
        self.clamp();
    }

    /// 바뀐 곳을 차례로 볼 수 있는지
    pub fn stepped(&self) -> bool {
        matches!(self.mode, Mode::Diff(_) | Mode::Since(_) | Mode::Commit(..))
    }

    /// 아직 읽는 중인지
    pub fn waiting(&self) -> bool {
        self.page.as_ref().is_some_and(|p| matches!(p.slot, Slot::Empty))
    }

    /// 옮겨 온 변경이 놓인 화면 줄
    pub fn marked(&self) -> Option<usize> {
        self.mark.zip(self.doc()).map(|(l, d)| d.find(l))
    }

    fn write(&mut self, d: Arc<Doc>) {
        let (shape, Some(s)) = (self.shape, &mut self.page) else { return };
        s.slot = Slot::Doc(d);
        s.starts.clear();
        s.fit(shape);
    }

    /// 고치는 코드와 커서, 코드의 폭
    pub fn editing(&self) -> Option<(&Arc<Text>, Edit, usize)> {
        let d = self.doc()?;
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
        if let Some(p) = &mut self.page {
            (p.have, p.loading) = (None, None);
        }
        self.clamp();
    }

    /// 고친 글자를 `dir`의 파일에 쓴다
    pub fn save(&mut self, dir: &Path) -> Result<(), String> {
        let (Some((now, mut e, _)), Some(base), Some(page)) = (self.editing(), &self.base, &self.page) else {
            return Ok(());
        };
        let mark = if base.mark { store::MARK } else { "" };
        let bytes = |t: &Text| [mark, &t.src].concat().into_bytes();
        let (path, new) = (page.path.clone(), bytes(now));
        let was = Doc { mark: base.mark, ..Doc::file(Arc::new(now.splice(0..0, ""))) };
        store::save(&dir.join(&path), &bytes(&base.b), &new, &mut self.seen)?;
        e.dirty = false;
        (self.edit, self.base, self.seen) = (Some(e), Some(Arc::new(was)), None);
        // 방금 쓴 내용이므로 다시 읽지 않는다
        let side = Some((Side::None, git::disk(dir, &path)));
        if let Some(p) = &mut self.page {
            (p.want, p.have, p.loading) = (side.clone(), side, None);
        }
        Ok(())
    }

    /// 커서가 있는 줄의 높이
    fn caret(&self) -> Option<u32> {
        let (t, e, w) = self.editing()?;
        Some(self.starts()[e.line] + e.place(t, w).0 as u32)
    }

    /// 커서가 화면에 들어오게 한다
    fn reveal(&mut self) {
        let Some(y) = self.caret() else { return };
        let h = (self.shape.height as u32).max(1);
        self.goto = None;
        self.top = self.top.clamp((y + 1).saturating_sub(h), y);
        self.clamp();
    }

    pub fn resize(&mut self, shape: Shape) {
        let a = self.anchor();
        self.shape = shape;
        if let Some(p) = &mut self.page {
            p.fit(shape);
        }
        if let (Some(a), None) = (a, &self.goto) {
            self.land(a);
        }
        self.clamp();
    }

    pub fn scroll(&mut self, by: i64) {
        self.seek((self.top as i64 + by).max(0) as u64);
    }

    /// 마지막 줄이 화면 아래쪽에 오면 더 내려가지 않는다
    fn clamp(&mut self) {
        self.top = self.top.min(self.height().saturating_sub(self.shape.height as u32));
    }

    fn height(&self) -> u32 {
        self.page.as_ref().map_or(0, Page::height)
    }

    /// 전체 높이와 지금 위치
    pub fn extent(&self) -> (u64, u64) {
        (self.top as u64, self.height() as u64)
    }

    /// 전체 가운데 `at` 높이로 간다
    pub fn seek(&mut self, at: u64) {
        self.goto = None;
        self.top = at.min(u32::MAX as u64) as u32;
        self.clamp();
    }

    /// 화면에 보이는 코드 줄과, 줄바꿈한 조각의 번호
    pub fn screen(&self) -> impl Iterator<Item = (usize, u32)> {
        (self.top..).map_while(|y| self.page.as_ref()?.row(y))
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

    const KEY: (Side, Side) = (Side::None, Side::None);

    fn view(n: usize) -> View {
        let mut v = View::new(1, Mode::File("a".into()), Shape { width: 80, height: 10 });
        v.set("a".into(), None, KEY);
        v.wanted().unwrap();
        v.loaded(KEY, Ok(file(n)));
        v
    }

    #[test]
    fn scrolling_stops_at_both_ends() {
        let mut v = view(20);
        v.scroll(8);
        assert_eq!(v.top, 8);
        v.scroll(-100);
        assert_eq!(v.top, 0);
        v.scroll(1000);
        assert_eq!((v.top, v.screen().count(), v.extent()), (10, 10, (10, 20)));
        v.seek(3);
        assert_eq!(v.top, 3);
        v.seek(100_000);
        assert_eq!(v.top, 10);
        // 모두 들어가면 처음부터 보여 준다
        let mut v = view(4);
        v.scroll(1000);
        assert_eq!((v.top, v.screen().count()), (0, 4));
    }

    #[test]
    fn going_back_lands_on_the_same_line() {
        let mut v = view(50);
        v.scroll(30);
        let a = v.anchor();
        assert_eq!(a, Some(Anchor { line: Some(Line::New(30)), part: 0 }));
        let mut w = View::new(2, v.mode.clone(), v.shape).at(a);
        w.set("a".into(), None, KEY);
        assert_eq!(w.anchor(), a, "읽기 전에도 돌아갈 자리를 안다");
        w.wanted();
        w.loaded(KEY, Ok(file(50)));
        assert_eq!(w.top, v.top);
    }

    #[test]
    fn reading_place_survives_edits_above() {
        let mut v = View::new(1, Mode::File("a".into()), Shape { width: 80, height: 10 });
        let key = |n: u64| (Side::None, Side::Disk { time: n, len: 0 });
        v.set("a".into(), None, key(1));
        let l = v.wanted().unwrap();
        v.loaded(l.want, Ok(file(100)));
        v.scroll(40);
        v.set("a".into(), None, key(2));
        assert!(v.wanted().is_some());
        let new = format!("x\ny\n{}", (1..=100).map(|i| format!("line {i}\n")).collect::<String>());
        v.loaded(key(2), Ok(Doc::file(Arc::new(Text::new(new)))));
        assert_eq!(v.top, 42);
        assert!(v.wanted().is_none());
    }

    #[test]
    fn a_target_line_is_shown_in_the_upper_part() {
        let mut v = View::new(1, Mode::File("a".into()), Shape { width: 80, height: 30 }).hit(50);
        v.set("a".into(), None, (Side::None, Side::None));
        v.wanted();
        v.loaded((Side::None, Side::None), Ok(file(100)));
        assert_eq!(v.top, 40);
    }

    #[test]
    fn a_removed_line_at_the_top_stays_after_an_edit() {
        let t = |s: String| Arc::new(Text::new(s));
        let n = |r: std::ops::Range<usize>| r.map(|i| format!("{i}\n")).collect::<String>();
        let old = t(n(0..60));
        let mut v = View::new(1, Mode::Diff("a".into()), Shape { width: 200, height: 10 });
        let key = |n: u64| (Side::Blob("x".into()), Side::Disk { time: n, len: 0 });
        v.set("a".into(), None, key(1));
        v.wanted();
        v.loaded(key(1), Ok(Doc::diff(old.clone(), t(n(0..10)))));
        v.scroll(12);
        let at = v.anchor().unwrap();
        assert!(matches!(at.line, Some(Line::Old(_))));
        v.set("a".into(), None, key(2));
        v.loaded(key(2), Ok(Doc::diff(old, t(format!("new\nnew\n{}", n(0..10))))));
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
        v.set("a".into(), None, was.clone());
        v.wanted();
        v.loaded(was.clone(), t("old\n"));
        v.edit_at(0, 3).unwrap();
        v.insert("er");
        v.save(d.path()).unwrap();
        v.loaded(was, t("old\n"));
        assert_eq!(v.editing().unwrap().0.src, "older\n");
        assert!(v.wanted().is_none(), "방금 쓴 내용은 다시 읽지 않는다");
        // 그 뒤에 바뀐 내용은 받는다
        let next = (Side::None, Side::Disk { time: 9, len: 9 });
        v.set("a".into(), None, next.clone());
        assert!(v.wanted().is_some());
        v.loaded(next, t("oldest\n"));
        assert_eq!(v.editing().unwrap().0.src, "oldest\n");
    }
}
