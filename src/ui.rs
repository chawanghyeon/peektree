//! 화면을 그리고, 클릭과 키를 앱의 동작으로 바꾼다.

use crate::app::{Act, App, Graph, Hot, Id, Load, Tab, UseRow, Uses, short};
use crate::diff::{self, Doc, NONE, Row};
use crate::edit::Go;
use crate::git::Kind;
use crate::icons::{self, Icon};
use crate::picture::Pictures;
use crate::side::{self, Item, Seg};
use crate::text::{self, Text, cells, clip, number, squeeze, width};
use crate::theme::{self, bold, fg};
use crate::view::{GUTTER, Mode, Shape, Slot, View};
use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::ops::Range;
use std::time::Instant;

/// 화면에 그려진 코드 한 조각. 누른 자리의 글자를 찾는 데 쓴다
struct Span {
    y: u16,
    /// 코드가 시작하는 칸. 줄바꿈한 조각은 `hang`만큼 안쪽에 놓인다
    x: u16,
    hang: u16,
    end: u16,
    line: u32,
    /// 줄바꿈한 조각의 번호
    part: u32,
    from: usize,
    to: usize,
}

impl Span {
    /// 줄 번호가 놓인 칸. 줄바꿈한 뒤의 조각에는 없다
    fn number(&self) -> Rect {
        let w = if self.part == 0 { (self.line + 1).to_string().len().max(5) } else { 0 };
        Rect::new(self.x - GUTTER, self.y, w as u16, 1)
    }

    /// 그린 글자의 위치와 화면에서 차지하는 칸
    fn cells<'a>(&self, t: &'a Text) -> impl Iterator<Item = (usize, Range<u16>)> + use<'a> {
        let (mut x, from, to) = (self.x + self.hang, self.from, self.to);
        let all = cells(t.line(self.line as usize));
        all.skip_while(move |c| c.at < from).take_while(move |c| c.at < to).map(move |c| {
            let start = x;
            x += c.width as u16;
            (c.at, start..x)
        })
    }

    /// 줄의 위치마다 `style`이 답하는 모양으로 바꾼다
    fn tint(&self, buf: &mut Buffer, t: &Text, style: impl Fn(usize) -> Option<Style>) {
        for (at, x) in self.cells(t) {
            if let Some(s) = style(at) {
                buf.set_style(Rect::new(x.start, self.y, x.len() as u16, 1), s);
            }
        }
    }
}

/// 그림을 놓을 칸이라는 표시. 다른 것이 덮어 그리면 사라진다
const SPOT: &str = "\u{f0000}";

/// 글자로 된 메뉴의 폭. 왼쪽 한 칸은 지금 메뉴라는 표시다
const MENU: u16 = 7;
/// 네 칸에 두 줄짜리 그림으로 된 메뉴의 폭과, 다섯 개가 다 들어가는 줄 수
const ICONS: (u16, u16) = (5, 10);
/// 목록의 폭. 좁은 창에서는 메뉴와 합쳐 반을 넘지 않는다
const LIST: u16 = 36;

#[derive(Default)]
pub struct Ui {
    items: Vec<Item>,
    wide: u16,
    /// 커밋 그래프의 줄과 그때의 폭. 열지 않았거나 읽는 중이면 없다
    graph: Option<(u16, Vec<Item>)>,
    /// 목록을 접고 메뉴만 남겼는지
    shut: bool,
    /// 메뉴의 폭
    pub bar: u16,
    hots: Vec<(Rect, Hot)>,
    code: Vec<Span>,
    side: Rect,
    list: Rect,
    body: Rect,
    /// 떠 있는 창
    popup: Option<Rect>,
    mouse: Option<(u16, u16)>,
    /// Cmd나 Ctrl을 누르고 있는지
    held: bool,
    drag: bool,
    /// 줄 번호를 끌고 있으면 연 코드의 번호와, 처음 줄과 지금 줄
    lines: Option<(u64, u32, u32)>,
    /// 저장하지 않은 글자를 버릴지 묻는 Esc를 방금 눌렀는지
    esc: bool,
    few_colors: bool,
    /// 그림을 그릴 수 있는 터미널에만 있다
    pub pictures: Option<Pictures>,
    /// 이번 화면에서 그림을 놓을 자리의 왼쪽 위
    spots: Vec<(u16, u16, Icon)>,
    /// Cmd가 눌렸는지 묻는 방법. 터미널은 Cmd를 알려 주지 않는다
    command: Option<fn() -> bool>,
}

/// 지금 듣는 키의 안내. 폭이 모자라면 첫 수가 큰 것부터 통째로 뺀다
fn hints(keys: &[(u8, bool, &str)], room: usize) -> String {
    let mut keys: Vec<_> = keys.iter().filter(|k| k.1).collect();
    loop {
        let t = keys.iter().map(|k| k.2).collect::<Vec<_>>().join(" · ");
        let last = keys.iter().map(|k| k.0).max().unwrap_or(0);
        if width(&t) <= room || last == 0 {
            return clip(&t, room);
        }
        keys.retain(|k| k.0 != last);
    }
}

/// 한 줄에 글자를 놓고 다음 칸을 답한다
fn put(buf: &mut Buffer, x: u16, y: u16, end: u16, s: &str, style: Style) -> u16 {
    let mut x = x;
    for c in cells(s) {
        let w = c.width as u16;
        if x + w > end {
            break;
        }
        glyph(buf, x, y, c.text, w, style);
        x += w;
    }
    x
}

fn glyph(buf: &mut Buffer, x: u16, y: u16, s: &str, w: u16, style: Style) {
    // 탭은 빈칸 여러 개라 칸마다 하나씩 놓는다
    let blank = s.starts_with(' ');
    for i in 0..w {
        let Some(c) = buf.cell_mut((x + i, y)) else { return };
        c.set_symbol(if i == 0 && !blank { s } else { " " }).set_style(style);
    }
}

fn paint(buf: &mut Buffer, r: Rect, bg: Color) {
    let r = r.intersection(buf.area);
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            buf[(x, y)].reset();
            buf[(x, y)].set_bg(bg).set_fg(theme::INK);
        }
    }
}

impl Ui {
    pub fn new(few_colors: bool, command: Option<fn() -> bool>) -> Self {
        Self { few_colors, command, ..Self::default() }
    }

    pub fn draw(&mut self, app: &mut App, buf: &mut Buffer) -> Option<(u16, u16)> {
        let a = buf.area;
        self.hots.clear();
        self.code.clear();
        self.spots.clear();
        self.popup = None;
        paint(buf, a, theme::BG);
        if a.width < 40 || a.height < 8 {
            put(buf, a.x, a.y, a.right(), "창을 더 크게 해 주세요", fg(theme::SOFT));
            return None;
        }
        let icons = self.pictures.is_some() && a.height > ICONS.1;
        self.bar = if icons { ICONS.0 } else { MENU };
        let w = if self.shut { 0 } else { LIST.min(a.width / 2 - self.bar) };
        let left = a.x + self.bar;
        self.side = Rect::new(left, a.y, w, a.height - 1);
        self.list = Rect::new(left, a.y + 1, w, a.height - 2);
        self.body = Rect::new(left + w, a.y + 1, a.width - self.bar - w, a.height - 2);
        paint(buf, self.side, theme::SIDE);
        paint(buf, Rect::new(a.x, a.y, self.bar, a.height - 1), theme::HEAD_BG);
        let named = if icons { self.icons(app, buf) } else { self.menu(app, buf) };
        if !self.shut {
            self.head(app, buf);
        }
        if app.stale {
            self.graph = None;
        }
        self.list(app, buf);
        self.title(app, buf);
        if let Some((y, name)) = named {
            put(buf, left, y, a.right(), &format!(" {name} "), fg(theme::STRONG).bg(theme::ON));
        }
        self.code(app, buf);
        self.foot(app, buf);
        let here = self.here(app, buf);
        self.uses(app, buf);
        let grep = self.grep(app, buf);
        let others = self.others(app, buf);
        let typing = self.find(app, buf).or(others).or(grep).or(here);
        let cursor = typing.or_else(|| self.caret(app).filter(|_| self.popup.is_none()));
        self.tip(app, buf);
        self.pictures(buf);
        if self.few_colors {
            theme::reduce(buf);
        }
        cursor
    }

    /// 맡아 둔 칸에 그림을 놓는다. 떠 있는 창에 가린 칸은 비운다
    fn pictures(&mut self, buf: &mut Buffer) {
        let Some(p) = &mut self.pictures else { return };
        for &(x, y, icon) in &self.spots {
            let (w, h) = icon.cells();
            for row in 0..h {
                let y = y + row;
                let mut whole = true;
                for x in x..x + w {
                    let c = &mut buf[(x, y)];
                    if c.symbol() == SPOT {
                        c.set_symbol(" ");
                    } else {
                        whole = false;
                    }
                }
                if whole {
                    p.put(buf, x, y, icon, row);
                }
            }
        }
    }

    fn over(&self, r: Rect) -> bool {
        self.popup.is_none() && self.mouse.is_some_and(|m| r.contains(m.into()))
    }

    /// 왼쪽 끝에 메뉴를 그림으로 놓는다. 마우스가 올라간 메뉴의 줄과 이름을 답한다
    fn icons(&mut self, app: &App, buf: &mut Buffer) -> Option<(u16, &'static str)> {
        let mut named = None;
        for (i, t) in app.tabs().into_iter().enumerate() {
            let (name, icon) = match t {
                Tab::Git => ("Git", "git"),
                Tab::Files => ("파일", "files"),
                Tab::All => ("diff", "diff"),
                Tab::Changes if !app.cur.id.live() => ("변경", "edit"),
                // 커밋하지 않은 변경이 있으면 점이 찍힌 그림을 쓴다
                Tab::Changes if app.cur.changes.ok().is_some_and(|c| !c.is_empty()) => ("미커밋", "dot"),
                Tab::Changes => ("미커밋", "edit"),
                Tab::Commits => ("커밋", "commit"),
            };
            let r = Rect::new(buf.area.x, buf.area.y + i as u16 * 2, self.bar, 2);
            let (on, over) = (t == app.tab, self.over(r));
            if on {
                paint(buf, r, theme::SIDE);
            }
            for y in r.top()..r.bottom() {
                if on {
                    glyph(buf, r.x, y, "▌", 1, fg(theme::POINTER));
                }
                for x in r.x + 1..r.right() {
                    buf[(x, y)].set_symbol(SPOT);
                }
            }
            let icon = icons::line(&format!("menu-{icon}{}", if on || over { "-on" } else { "" }));
            self.spots.push((r.x + 1, r.y, icon));
            self.hots.push((r, Hot::Tab(t)));
            if over {
                named = Some((r.y, name));
            }
        }
        named
    }

    /// 왼쪽 끝에 메뉴를 세로로 놓고, 이름 아래에 개수를 둔다. 이름이 늘 보이므로 따로 답하지 않는다
    fn menu(&mut self, app: &App, buf: &mut Buffer) -> Option<(u16, &'static str)> {
        let a = buf.area;
        let mut y = a.y;
        for t in app.tabs() {
            let (name, n) = match (t, &app.cur.id) {
                (Tab::Git, _) => ("Git", None),
                (Tab::Files, _) => ("파일", None),
                (Tab::All, _) => ("diff", None),
                (Tab::Changes, Id::Stash(_)) => ("변경", app.cur.changes.ok().map(Vec::len)),
                (Tab::Changes, Id::Commit(_)) => ("변경", None),
                (Tab::Changes, _) => ("미커밋", app.cur.changes.ok().map(Vec::len)),
                (Tab::Commits, _) => ("커밋", app.cur.commits.ok().map(Vec::len)),
            };
            let r = Rect::new(a.x, y, self.bar, 1 + u16::from(n.is_some())).intersection(buf.area);
            let on = t == app.tab;
            let style = if on {
                bold(theme::STRONG)
            } else if self.over(r) {
                fg(theme::STRONG)
            } else {
                fg(theme::SOFT)
            };
            if on {
                paint(buf, r, theme::SIDE);
                for y in r.top()..r.bottom() {
                    glyph(buf, r.x, y, "▌", 1, fg(theme::POINTER));
                }
            }
            put(buf, r.x + 1, y, r.right(), name, style);
            if let Some(n) = n {
                put(buf, r.x + 1, y + 1, r.right(), &number(n), fg(if on { theme::INK } else { theme::DIM }));
            }
            self.hots.push((r, Hot::Tab(t)));
            y += r.height;
        }
        None
    }

    /// 메뉴를 고른다. 지금 메뉴를 다시 고르면 목록을 접고, 접혀 있으면 펼친다
    fn choose(&mut self, app: &mut App, t: Tab) {
        if t != app.tab {
            app.set_tab(t);
            self.shut &= t != app.tab;
        } else {
            self.shut = !self.shut;
        }
    }

    fn head(&mut self, app: &App, buf: &mut Buffer) {
        let (r, y) = (self.side, self.side.y);
        let fr = Rect::new(r.right() - 2, y, 1, 1);
        let end = fr.x - 1;
        let x = r.x + 1;
        put(buf, x, y, end, &squeeze(&app.cur.name, end.saturating_sub(x) as usize), bold(theme::POINTER));
        put(buf, fr.x, y, r.right(), "⌕", fg(if self.over(fr) { theme::STRONG } else { theme::SOFT }));
        self.hots.push((fr, Hot::Find));
    }

    fn list(&mut self, app: &mut App, buf: &mut Buffer) {
        let r = self.list;
        if self.shut {
            // 펼칠 때 목록을 새로 만든다
            (app.stale, self.wide) = (false, 0);
            return;
        }
        if app.stale || self.wide != r.width {
            self.items = side::items(app, r.width as usize, self.pictures.is_some());
            self.wide = r.width;
            app.stale = false;
        }
        let h = r.height as usize;
        let max = self.items.len().saturating_sub(h);
        let mut top = app.tops.get(&app.tab).copied().unwrap_or(0).min(max);
        if let Some(c) = &mut app.cursor {
            *c = (*c).min(self.items.len().saturating_sub(1));
        }
        if std::mem::take(&mut app.reveal) {
            let at = app.cursor.or_else(|| self.items.iter().position(|i| i.act.as_ref().is_some_and(|a| app.on(a))));
            // 읽는 중이면 다 읽은 뒤에 다시 찾는다
            let wait = app.cursor.is_none() && matches!(app.cur.files, Load::Wait);
            app.reveal = at.is_none() && wait;
            if let Some(i) = at {
                let pins = self.items[..i].iter().filter(|x| x.pin).count();
                if i < top + pins || i >= top + h {
                    let near = app.cursor.is_some();
                    top = if !near {
                        i.saturating_sub(h / 2)
                    } else if i >= top + h {
                        i + 1 - h
                    } else {
                        i.saturating_sub(pins)
                    }
                    .min(max);
                }
            }
        }
        // 읽는 중의 짧은 목록에 맞추면 돌아온 자리를 잃는다
        if !app.waiting() {
            app.tops.insert(app.tab, top);
        }
        // 고정한 줄은 목록을 내려도 위에 남는다
        let mut pins: Vec<usize> = vec![];
        for (i, _) in self.items.iter().enumerate().filter(|x| x.1.pin) {
            // 먼저 고정한 줄에 가려지는 줄도 고정한다
            if i < top + pins.len() {
                pins.push(i);
            }
        }
        let items = std::mem::take(&mut self.items);
        for row in 0..h {
            let i = pins.get(row).copied().unwrap_or(top + row);
            if i >= items.len() {
                break;
            }
            let y = r.y + row as u16;
            let lit = self.under(&items, i, y);
            let pick = app.cursor == Some(i);
            self.item(app, buf, &items[i], Rect::new(r.x, y, r.width, 1), pick, lit, theme::SIDE);
        }
        self.items = items;
        let all = self.items.len() as u64;
        bar(buf, Rect::new(r.right() - 1, r.y, 1, r.height), top as u64, all, theme::SIDE);
    }

    /// 목록의 한 줄. `pick`은 키로 고른 줄, `lit`은 함께 밝아질 줄이다
    #[allow(clippy::too_many_arguments)]
    fn item(&mut self, app: &App, buf: &mut Buffer, it: &Item, r: Rect, pick: bool, lit: bool, ground: Color) {
        let y = r.y;
        let on = it.act.as_ref().is_some_and(|a| app.on(a));
        let bg = if on {
            theme::ON
        } else if it.act.is_some() && (pick || lit || self.over(r)) {
            if it.band { theme::ON } else { theme::HOVER }
        } else if it.fresh {
            theme::FRESH
        } else if it.band {
            theme::BAND
        } else {
            ground
        };
        paint(buf, r, bg);
        let end = r.right() - 1;
        let right: usize = it.right.iter().map(|s| width(&s.text)).sum();
        let edge = end.saturating_sub(right as u16);
        let style = |s: &Seg| if on && s.name { s.style.fg(theme::STRONG) } else { s.style };
        let mut x = r.x;
        let stop = edge.saturating_sub(u16::from(right > 0));
        for (k, s) in it.left.iter().enumerate() {
            let room = stop.saturating_sub(x) as usize;
            let last = k + 1 == it.left.len();
            let t = if s.name && !s.prose {
                squeeze(&s.text, room)
            } else if last || s.name {
                clip(&s.text, room)
            } else {
                s.text.clone()
            };
            let from = x;
            x = put(buf, x, y, stop, &t, style(s));
            if let Some(i) = s.icon.filter(|_| x >= from + 2) {
                buf[(from, y)].set_symbol(SPOT);
                buf[(from + 1, y)].set_symbol(SPOT);
                self.spots.push((from, y, i));
            }
            if let Some(a) = &s.act {
                let hot = Rect::new(from, y, x - from, 1);
                if self.over(hot) {
                    buf.set_style(hot, fg(theme::STRONG).bg(theme::ON));
                }
                self.hots.push((hot, Hot::Act(a.clone())));
            }
        }
        let mut x = edge;
        for s in &it.right {
            x = put(buf, x, y, end, &s.text, style(s));
        }
        for g in 0..it.guides as u16 {
            let at = r.x + 1 + g;
            if buf[(at, y)].symbol() == " " {
                glyph(buf, at, y, "│", 1, fg(theme::GUIDE));
            }
        }
        if on || pick {
            glyph(buf, r.x, y, "❯", 1, fg(theme::POINTER));
        }
        if let Some(a) = &it.act {
            self.hots.push((r, Hot::Act(a.clone())));
        }
    }

    /// 여러 줄로 놓인 커밋은 어느 줄에 마우스가 있어도 함께 밝아진다
    fn under(&self, items: &[Item], i: usize, y: u16) -> bool {
        let Some((x, m)) = self.mouse.filter(|m| self.popup.is_none() && self.list.contains((*m).into())) else {
            return false;
        };
        let j = i as i64 + m as i64 - y as i64;
        let (a, b) = (j.min(i as i64), j.max(i as i64));
        x < self.list.right()
            && a >= 0
            && matches!(items[i].act, Some(Act::Commit(_)))
            && (b - a) < 50
            && (a..=b).all(|k| items.get(k as usize).is_some_and(|t| t.act == items[i].act))
    }

    fn title(&mut self, app: &App, buf: &mut Buffer) {
        let (y, end) = (self.body.y - 1, self.body.right() - 1);
        let x = self.body.x + 2;
        let back = Rect::new(x, y, 6, 1);
        let on = app.can_back();
        let color = if !on {
            theme::OFF
        } else if self.over(back) {
            theme::STRONG
        } else {
            theme::SOFT
        };
        let mut x = put(buf, x, y, end, "← 뒤로", fg(color)) + 2;
        if on {
            self.hots.push((back, Hot::Back));
        }
        if app.graph.is_some() {
            put(buf, x, y, end, "커밋 그래프", fg(theme::STRONG));
        }
        let Some(v) = &app.view else { return };
        let soft = fg(theme::SOFT);
        let mut tail: Vec<Seg> = vec![];
        let mut say = |s: String, st: Style| {
            tail.push(Seg { text: s, style: st, act: None, name: false, prose: false, icon: None })
        };
        let change = v.page.as_ref().and_then(|p| p.change.as_ref());
        if let Some(c) = change {
            let k = match c.kind {
                Kind::Added => "추가",
                Kind::Modified => "수정",
                Kind::Deleted => "삭제",
                Kind::Renamed => "이름 변경",
            };
            say(format!("  {k}"), soft);
            for s in side::count(c) {
                say(s.text, s.style);
            }
            if let Some(o) = &c.old {
                say(format!("  이전 이름 {o}"), soft);
            }
        }
        if let Some(n) = v.hit {
            say(format!("  {}번 줄", number(n as usize + 1)), soft);
        }
        if v.dirty() {
            say("  저장 안 함".into(), fg(theme::MODIFIED));
        }
        let path = match &v.mode {
            Mode::Outside(p) => {
                let s = p.to_string_lossy().replace('\\', "/");
                let (what, cut) = match s.find("/site-packages/") {
                    Some(i) => ("외부 패키지", i + 15),
                    None => (
                        "Python 표준 라이브러리",
                        s.rfind("/stdlib/").map(|i| i + 8).or_else(|| std_root(&s)).unwrap_or(0),
                    ),
                };
                let main = p.starts_with(app.repo.dir.join(".venv")) && app.cur.dir != app.repo.dir;
                say(format!("  {}{what}", if main { "메인 폴더의 가상환경에 설치된 " } else { "" }), soft);
                s[cut..].to_string()
            }
            Mode::Commit(h, p) | Mode::Past(h, p) => {
                say(format!("  커밋 {}", short(h)), soft);
                p.clone()
            }
            Mode::File(p) | Mode::Diff(p) | Mode::Since(p) => p.clone(),
        };
        let room = (end.saturating_sub(x)) as usize;
        let need: usize = tail.iter().map(|s| width(&s.text)).sum();
        let (dir, name) =
            path.rsplit_once('/').map_or((String::new(), path.as_str()), |(d, n)| (d.replace('/', " › ") + " › ", n));
        // 좁으면 폴더부터 줄인다
        let dir = if width(&dir) + width(name) + need <= room {
            dir
        } else {
            clip(&dir, room.saturating_sub(width(name) + need))
        };
        x = put(buf, x, y, end, &dir, soft);
        x = put(buf, x, y, end, name, fg(theme::STRONG));
        for s in tail {
            x = put(buf, x, y, end, &s.text, s.style);
        }
    }

    fn code(&mut self, app: &mut App, buf: &mut Buffer) {
        let r = self.body;
        // 오른쪽 끝 한 칸은 위치를 보여 주는 막대다
        let shape = Shape { width: r.width - 1, height: r.height };
        if app.shape != shape {
            app.resize(shape);
        }
        if let Some(g) = &mut app.graph {
            let mut g = std::mem::take(g);
            self.graph(app, buf, &mut g);
            app.graph = Some(g);
            return;
        }
        let hint = |buf: &mut Buffer, t: &str| put(buf, r.x + 2, r.y, r.right(), t, fg(theme::SOFT));
        let Some(v) = &app.view else {
            hint(buf, "왼쪽에서 파일을 고르면 여기에 코드가 나옵니다.");
            return;
        };
        if let Some(n) = &v.note {
            hint(buf, n);
            return;
        }
        let area = Rect::new(r.x, r.y, r.width - 1, r.height);
        match v.page.as_ref().map(|p| &p.slot) {
            Some(Slot::Doc(d)) => {
                let mark = v.marked();
                for ((row, part), y) in v.screen().zip(area.top()..area.bottom()) {
                    self.row(buf, area, y, d, row, part, v.hit);
                    if part == 0 && mark == Some(row) {
                        glyph(buf, area.x + 5, y, "❯", 1, fg(theme::POINTER));
                    }
                }
            }
            Some(Slot::Note(n)) => {
                hint(buf, n);
            }
            _ => {
                hint(buf, "불러오는 중");
            }
        }
        let (at, all) = v.extent();
        let b = Rect::new(r.right() - 1, r.y, 1, r.height);
        if bar(buf, b, at, all, theme::BG) {
            self.hots.push((b, Hot::Bar));
        }
        self.matches(app, buf);
        self.pulled(app, buf);
        self.link(app, buf);
    }

    /// 코드 칸에 커밋 그래프를 그린다
    fn graph(&mut self, app: &App, buf: &mut Buffer, g: &mut Graph) {
        let r = self.body;
        let old = self.graph.take().filter(|g| g.0 == r.width);
        let Some(items) = old.map(|g| g.1).or_else(|| side::graph(app, r.width as usize)) else {
            put(buf, r.x + 2, r.y, r.right(), "불러오는 중", fg(theme::SOFT));
            return;
        };
        g.top = g.top.min(items.len().saturating_sub(r.height as usize));
        g.pick = g.pick.map(|p| p.min(items.len().saturating_sub(1)));
        for (i, y) in (g.top..items.len()).zip(r.top()..r.bottom()) {
            self.item(app, buf, &items[i], Rect::new(r.x, y, r.width, 1), g.pick == Some(i), false, theme::BG);
        }
        let b = Rect::new(r.right() - 1, r.y, 1, r.height);
        if bar(buf, b, g.top as u64, items.len() as u64, theme::BG) {
            self.hots.push((b, Hot::Bar));
        }
        self.graph = Some((r.width, items));
    }

    /// 코드 칸 전체의 높이
    fn all(&self, app: &App) -> u64 {
        let graph = self.graph.as_ref().filter(|_| app.graph.is_some());
        graph.map_or_else(|| app.view.as_ref().map_or(0, |v| v.extent().1), |g| g.1.len() as u64)
    }

    /// 코드나 커밋 그래프를 넘긴다
    fn scroll(&self, app: &mut App, by: i64) {
        match &mut app.graph {
            // 아래 끝은 그릴 때 맞춘다. 한 번에 여러 번 넘겨도 끝을 지나치지 않게 여기서도 막는다
            Some(g) => {
                let max = self.graph.as_ref().map_or(0, |x| x.1.len()).saturating_sub(self.body.height as usize);
                g.top = (g.top as i64 + by).clamp(0, max as i64) as usize;
            }
            None => app.scroll(by),
        }
    }

    /// 커밋 그래프가 화살표 키를 듣는지. 왼쪽 목록에서 고르고 있으면 듣지 않는다
    fn graphing(&self, app: &App) -> bool {
        app.graph.is_some() && app.cursor.is_none() && (app.tab == Tab::Git || self.shut)
    }

    fn graph_key(&self, app: &mut App, k: KeyCode) {
        let (Some(g), Some((_, items))) = (&mut app.graph, &self.graph) else { return };
        let act = g.pick.and_then(|p| items.get(p)?.act.clone());
        let h = self.body.height as usize;
        match (k, act) {
            (KeyCode::Up | KeyCode::Down, _) => {
                // 처음에는 보이는 첫 줄에서 시작한다
                let i = match g.pick {
                    None => g.top,
                    Some(p) if k == KeyCode::Up => p.saturating_sub(1),
                    Some(p) => (p + 1).min(items.len().saturating_sub(1)),
                };
                g.pick = Some(i);
                g.top = g.top.clamp((i + 1).saturating_sub(h), i);
            }
            (KeyCode::Enter, Some(a)) => app.act(a),
            (KeyCode::Left | KeyCode::Right, Some(Act::Fold(f))) if app.folds.contains(&f) != (k == KeyCode::Right) => {
                app.act(Act::Fold(f));
            }
            // 왼쪽 목록으로 돌아간다
            (KeyCode::Left, _) if !self.shut => {
                app.cursor = self.items.iter().position(|i| i.act == Some(Act::Graph));
                app.reveal = true;
            }
            _ => {}
        }
    }

    /// 찾는 글자와 맞은 곳을 밝힌다
    fn matches(&self, app: &App, buf: &mut Buffer) {
        let (Some(h), Some(d)) = (&app.here, app.view.as_ref().and_then(|v| v.doc())) else { return };
        let len = h.query.len();
        for s in &self.code {
            let start = d.b.start(s.line as usize);
            s.tint(buf, &d.b, |at| {
                let i = h.hits.partition_point(|hit| hit + len <= start + at);
                h.hits.get(i).filter(|hit| **hit <= start + at)?;
                Some(if i == h.pick { fg(theme::BG).bg(theme::MATCH) } else { bold(theme::MATCH) })
            });
        }
    }

    /// 끌고 있는 줄 번호를 밝힌다
    fn pulled(&self, app: &App, buf: &mut Buffer) {
        let Some((_, a, b)) = self.lines else { return };
        for s in self.code.iter().filter(|s| (a.min(b)..=a.max(b)).contains(&s.line) && self.now(app, s)) {
            buf.set_style(s.number(), fg(theme::STRONG).bg(theme::ON));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row(&mut self, buf: &mut Buffer, a: Rect, y: u16, d: &Doc, row: usize, part: u32, hit: Option<u32>) {
        let half = a.width / 2;
        let split = d.diff && Shape { width: a.width, height: 0 }.split();
        let left = Rect::new(a.x, y, if split { half } else { a.width }, 1);
        let right = Rect::new(a.x + half, y, a.width - half, 1);
        let mut side = |buf: &mut Buffer, r: Rect, t: &Text, line: u32, part: u32, look: Look, new: u32| {
            // 양쪽의 폭이 한 칸 다를 수 있어 왼쪽 폭으로 줄을 나눈다
            let w = (left.width.saturating_sub(GUTTER + 1)).max(8) as usize;
            let words = match d.rows[row] {
                Row::Changed(a, b) if a != NONE && b != NONE => {
                    let [old, new] = diff::words(d.a.line(a as usize), d.b.line(b as usize));
                    if look == Look::Old { old } else { new }
                }
                _ => vec![],
            };
            if let Some((hang, from, to)) = code_line(buf, r, w, t, line, part, look, &words)
                && new != NONE
            {
                self.code.push(Span { y, x: r.x + GUTTER, hang, end: r.right(), line: new, part, from, to });
            }
        };
        let same = |b: u32| if hit == Some(b) { Look::Hit } else { Look::Same };
        match d.rows[row] {
            Row::Gap(n) => {
                paint(buf, Rect::new(a.x, y, a.width, 1), theme::SIDE);
                let t = format!("바뀌지 않은 {}줄", number(n as usize));
                let x = put(buf, a.x + GUTTER, y, a.right(), &t, fg(theme::DIM));
                // 아래 코드가 어느 함수 안인지 펼치지 않고도 알게 한다
                if let Some(diff::Line::New(b)) = d.line(row + 1)
                    && let Some(l) = d.b.scope(b)
                {
                    let l = d.b.line(l as usize).trim().trim_end_matches([':', '{', '(', ' ']);
                    let room = a.right().saturating_sub(x + 1) as usize;
                    put(buf, x, y, a.right(), &clip(&format!(" · {l}"), room), fg(theme::SOFT));
                }
            }
            Row::Line(b) => side(buf, left, &d.b, b, part, same(b), b),
            Row::Same(a_, b) if split => {
                side(buf, left, &d.a, a_, part, same(b), b);
                side(buf, right, &d.b, b, part, same(b), b);
                divide(buf, right.x, y);
            }
            Row::Same(_, b) => side(buf, left, &d.b, b, part, same(b), b),
            Row::Changed(a_, b) if split => {
                side(buf, left, &d.a, a_, part, Look::Old, NONE);
                side(buf, right, &d.b, b, part, Look::New, b);
                divide(buf, right.x, y);
            }
            Row::Changed(a_, b) => {
                let w = (left.width.saturating_sub(GUTTER + 1)).max(8) as usize;
                let tall = if a_ == NONE { 0 } else { 1 + text::wraps(d.a.line(a_ as usize), w).len() as u32 };
                if part < tall {
                    side(buf, left, &d.a, a_, part, Look::Old, NONE);
                } else {
                    side(buf, left, &d.b, b, part - tall, Look::New, b);
                }
            }
        }
    }

    /// 마우스 아래에 있는 코드의 줄과 글자 위치
    fn code_at(&self, app: &App, (x, y): (u16, u16)) -> Option<(u32, usize)> {
        let s = self.code.iter().find(|s| s.y == y && (s.x..s.end).contains(&x))?;
        let d = app.view.as_ref()?.doc()?;
        s.cells(&d.b).find(|c| c.1.contains(&x)).map(|c| (s.line, c.0))
    }

    /// 지금 코드의 조각인지. 나란히 볼 때 왼쪽은 이전 코드다
    fn now(&self, app: &App, s: &Span) -> bool {
        let diff = app.view.as_ref().and_then(|v| v.doc()).is_some_and(|d| d.diff);
        !diff || !app.shape.split() || s.x >= self.body.x + app.shape.half()
    }

    /// 누른 줄 번호. 복사할 수 있는 지금 코드에만 있다
    fn number_at(&self, app: &App, at: (u16, u16)) -> Option<u32> {
        let s = self.code.iter().find(|s| s.number().contains(at.into()) && self.now(app, s))?;
        app.place(s.line, s.line).map(|_| s.line)
    }

    /// 줄 번호를 이 높이까지 끈다. 새 코드가 없는 줄이나 코드 밖이면 지나온 마지막 줄까지다
    fn pull(&mut self, app: &App, y: u16) {
        let Some((id, a, _)) = self.lines else { return };
        let mut all = self.code.iter().filter(|s| self.now(app, s));
        let up = all.clone().rfind(|s| s.y <= y).map(|s| s.line);
        let down = all.find(|s| s.y >= y).map(|s| s.line);
        // 위로 끌 때는 아래쪽이 지나온 쪽이다
        let to = if up.is_none_or(|l| l < a) { down.or(up) } else { up };
        self.lines = to.map(|b| (id, a, b));
    }

    /// 누른 곳에서 커서가 설 자리. 글자가 없는 오른쪽을 누르면 줄 끝이다
    fn seat(&self, app: &App, (x, y): (u16, u16)) -> Option<(u32, usize)> {
        let s = self.code.iter().find(|s| s.y == y && (s.x - GUTTER..=s.end).contains(&x))?;
        let d = app.view.as_ref()?.doc()?;
        if !self.now(app, s) {
            return None;
        }
        if let Some((at, _)) = s.cells(&d.b).find(|c| x < c.1.end) {
            return Some((s.line, at));
        }
        // 줄바꿈한 조각의 끝은 다음 조각의 처음이므로 마지막 글자에 선다
        let last = || s.cells(&d.b).last().map_or(s.from, |c| c.0);
        Some((s.line, if s.to == d.b.line(s.line as usize).len() { s.to } else { last() }))
    }

    /// 터미널 커서를 놓을 칸. 화면 밖에 있으면 없다
    fn caret(&self, app: &App) -> Option<(u16, u16)> {
        let (t, e, w) = app.view.as_ref()?.editing()?;
        let (part, x) = e.place(t, w);
        let s = self.code.iter().filter(|s| s.line as usize == e.line).find(|s| s.part as usize == part)?;
        Some((s.x + x as u16, s.y))
    }

    /// Cmd를 누른 채 이름 위에 있으면 밑줄을 긋는다
    fn link(&self, app: &App, buf: &mut Buffer) {
        if !self.held || app.floating() {
            return;
        }
        let Some(m) = self.mouse else { return };
        let Some((line, at)) = self.code_at(app, m) else { return };
        let Some((d, r)) = app.name_at(line, at) else { return };
        let mine = self.code.iter().find(|s| s.y == m.1 && (s.x..s.end).contains(&m.0)).map(|s| s.x);
        for s in self.code.iter().filter(|s| s.line == line && Some(s.x) == mine) {
            let line = fg(theme::LINK).add_modifier(Modifier::UNDERLINED);
            s.tint(buf, &d.b, |at| r.contains(&at).then_some(line));
        }
    }

    fn foot(&self, app: &App, buf: &mut Buffer) {
        let a = buf.area;
        let r = Rect::new(a.x, a.bottom() - 1, a.width, 1);
        paint(buf, r, theme::SIDE);
        let key = if self.command.is_some() { "cmd" } else { "ctrl" };
        let link = format!("{key}+클릭 정의");
        let view = app.view.as_ref();
        let link = (1, app.linked().is_some(), link.as_str());
        let find = [(3, true, "ctrl+p 파일"), (4, true, "ctrl+f 찾기")];
        let keys = if app.floating() {
            vec![(0, true, "↑↓ enter 고르기"), (0, true, "esc 닫기")]
        } else if app.editing() {
            vec![(0, true, "고치는 중"), (0, true, "ctrl+s 저장"), (0, true, "esc 그만두기"), link, find[0], find[1]]
        } else {
            vec![
                link,
                find[0],
                find[1],
                (2, view.is_some_and(View::stepped), "n 다음 변경"),
                (7, true, "tab 메뉴"),
                (6, !self.shut || app.graph.is_some(), "↑↓ 고르기"),
                (5, self.all(app) > app.shape.height as u64, "space 내리기"),
                (8, app.can_back(), "backspace 뒤로"),
                (0, true, "q 끝내기"),
            ]
        };
        put(buf, r.x + 2, r.y, r.right() - 1, &hints(&keys, r.width as usize - 4), fg(theme::SOFT));
    }

    /// 연 파일에서 찾는 동안에는 코드를 가리지 않게 맨 아랫줄에서 글자를 친다. 커서가 놓일 칸을 답한다
    fn here(&self, app: &App, buf: &mut Buffer) -> Option<(u16, u16)> {
        let h = app.here.as_ref()?;
        let a = buf.area;
        let r = Rect::new(a.x, a.bottom() - 1, a.width, 1);
        paint(buf, r, theme::ON);
        let n = match h.hits.len() {
            _ if h.query.is_empty() => String::new(),
            0 => "맞는 곳이 없습니다".into(),
            n => format!("{}곳 중 {}번째", number(n), number(h.pick + 1)),
        };
        let keys = [
            (0, !n.is_empty(), n.as_str()),
            (1, true, "enter 다음"),
            (3, true, "↑ 이전"),
            (2, true, "ctrl+f 전체에서 찾기"),
            (0, true, "esc 닫기"),
        ];
        let t = hints(&keys, r.width as usize / 2);
        let x = r.right() - 1 - width(&t) as u16;
        put(buf, x, r.y, r.right(), &t, fg(theme::SOFT));
        Some((ask(buf, r.x + 2, r.y, x - 1, &h.query, "이 파일에서 찾을 글자"), r.y))
    }

    fn tip(&mut self, app: &App, buf: &mut Buffer) {
        let Some(t) = &app.tip else { return };
        let a = buf.area;
        let style = fg(theme::STRONG).bg(theme::FRESH);
        let s = format!(" {} ", clip(&t.text, a.width as usize - 2));
        let w = width(&s) as u16;
        let (x, y) = match t.at {
            // 누른 이름을 가리지 않게 바로 아랫줄에 둔다
            Some((x, y)) => (x.min(a.right() - w), if y + 1 < a.bottom() { y + 1 } else { y.saturating_sub(1) }),
            None => (a.x, a.bottom() - 1),
        };
        if t.at.is_none() {
            paint(buf, Rect::new(a.x, y, a.width, 1), theme::FRESH);
        }
        put(buf, x, y, a.right(), &s, style);
    }

    /// 떠 있는 창의 바탕과 테두리. 안쪽 자리를 답한다
    fn window(&mut self, buf: &mut Buffer, r: Rect) -> Rect {
        for c in &mut buf.content {
            let dim = |c: Color| {
                let Color::Rgb(r, g, b) = c else { return c };
                Color::Rgb((r as u16 * 3 / 5) as u8, (g as u16 * 3 / 5) as u8, (b as u16 * 3 / 5) as u8)
            };
            (c.fg, c.bg) = (dim(c.fg), dim(c.bg));
        }
        paint(buf, r, theme::SIDE);
        let s = fg(theme::LINE);
        for x in r.left() + 1..r.right() - 1 {
            glyph(buf, x, r.top(), "─", 1, s);
            glyph(buf, x, r.bottom() - 1, "─", 1, s);
        }
        for y in r.top() + 1..r.bottom() - 1 {
            glyph(buf, r.left(), y, "│", 1, s);
            glyph(buf, r.right() - 1, y, "│", 1, s);
        }
        for (x, y, c) in [
            (r.left(), r.top(), "┌"),
            (r.right() - 1, r.top(), "┐"),
            (r.left(), r.bottom() - 1, "└"),
            (r.right() - 1, r.bottom() - 1, "┘"),
        ] {
            glyph(buf, x, y, c, 1, s);
        }
        self.popup = Some(r);
        // 뒤에 있는 것은 눌리지 않는다
        self.hots.clear();
        Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2)
    }

    fn uses(&mut self, app: &mut App, buf: &mut Buffer) {
        let Some(u) = &mut app.uses else { return };
        let a = buf.area;
        let w = 110.min(a.width - 2);
        let h = (u.rows.len().min(1000) as u16 + 4).min((a.height * 3 / 5).max(8)).min(a.height - 2);
        let x = u.at.0.saturating_sub(4).clamp(a.x + 1, a.right() - 1 - w);
        // 누른 줄 아래에, 자리가 없으면 위에 둔다
        let y = if u.at.1 + 1 + h < a.bottom() { u.at.1 + 1 } else { u.at.1.saturating_sub(h) };
        let r = self.window(buf, Rect::new(x, y, w, h));
        let t = format!("{} 사용 {}곳, 파일 {}개", u.word, number(u.count), number(u.files));
        put(buf, r.x + 2, r.y, r.right() - 1, &t, bold(theme::STRONG));
        self.places(buf, Rect::new(r.x, r.y + 2, r.width, r.height - 2), u);
    }

    /// 떠 있는 창에 파일별로 줄을 늘어놓는다
    fn places(&mut self, buf: &mut Buffer, r: Rect, u: &mut Uses) {
        let mouse = self.mouse;
        u.top = u.top.min(u.rows.len().saturating_sub(r.height as usize));
        for (i, y) in (u.top..u.rows.len()).zip(r.top()..r.bottom()) {
            let line = Rect::new(r.x, y, r.width, 1);
            match &u.rows[i] {
                UseRow::File(p, n) => {
                    let (dir, name) = p.rsplit_once('/').unwrap_or(("", p));
                    let x = put(buf, r.x + 2, y, r.right() - 6, name, bold(theme::INK));
                    put(buf, x + 1, y, r.right() - 6, dir, fg(theme::SOFT));
                    let c = number(*n);
                    put(buf, r.right() - 2 - width(&c) as u16, y, r.right(), &c, fg(theme::SOFT));
                }
                UseRow::Line { place, text } => {
                    let over = mouse.is_some_and(|m| line.contains(m.into()));
                    if i == u.pick || over {
                        paint(buf, line, if i == u.pick { theme::ON } else { theme::HOVER });
                    }
                    if i == u.pick {
                        glyph(buf, r.x, y, "❯", 1, fg(theme::POINTER));
                    }
                    let no = (place.line + 1).to_string();
                    put(buf, r.x + 7 - (no.len() as u16).min(5), y, r.right(), &no, fg(theme::DIM));
                    let (s, e) = (place.col as usize, place.end as usize);
                    let (Some(head), Some(word), Some(rest)) = (text.get(..s), text.get(s..e), text.get(e..)) else {
                        continue;
                    };
                    // 이름이 화면 밖에 있으면 앞을 자른다
                    let mut head = head.trim_start().to_string();
                    let room = (r.width as usize).saturating_sub(24 + width(word));
                    if width(&head) > room {
                        let cut = head.char_indices().rev().nth(room.min(40)).map_or(0, |c| c.0);
                        head = format!("…{}", &head[cut..]);
                    }
                    let end = r.right() - 1;
                    let x = put(buf, r.x + 9, y, end, &head, fg(theme::INK));
                    let x = put(buf, x, y, end, word, bold(theme::MATCH));
                    put(buf, x, y, end, rest, fg(theme::INK));
                    self.hots.push((line, Hot::Use(i)));
                }
            }
        }
        bar(buf, Rect::new(r.right() - 1, r.y, 1, r.height), u.top as u64, u.rows.len() as u64, theme::SIDE);
    }

    /// 글자를 치는 줄이 맨 위에 있는 창. 안쪽 자리와 커서가 놓일 칸을 답한다
    fn panel(&mut self, buf: &mut Buffer, query: &str, hint: &str) -> (Rect, u16) {
        let a = buf.area;
        let w = 100.min(a.width - 2);
        let h = (a.height * 3 / 5).clamp(8, 26).min(a.height - 1);
        let r = self.window(buf, Rect::new(a.x + (a.width - w) / 2, a.y + (a.height / 12).min(3), w, h));
        let x = ask(buf, r.x + 1, r.y, r.right() - 1, query, hint);
        (r, x)
    }

    /// 전체에서 글자를 찾는 창
    fn grep(&mut self, app: &mut App, buf: &mut Buffer) -> Option<(u16, u16)> {
        let g = app.grep.as_mut()?;
        let (r, cursor) = self.panel(buf, &g.query, "코드 속 글자");
        let t = match (&g.error, g.list.count) {
            (Some(e), _) => e,
            _ if g.query.is_empty() => "찾을 글자를 치세요.",
            (_, 0) if g.wait => "찾는 중",
            (_, 0) => "그런 글자가 없습니다.",
            _ => "",
        };
        put(buf, r.x + 2, r.y + 2, r.right(), t, fg(theme::SOFT));
        self.places(buf, Rect::new(r.x, r.y + 2, r.width, r.height.saturating_sub(4)), &mut g.list);
        let n = number(g.list.count);
        let t = match (g.wait, g.more) {
            (true, _) => "에서 찾는 중".into(),
            (_, true) => format!("에서 {n}곳 넘게 찾아 앞의 것만 보여 줍니다"),
            _ if g.query.is_empty() => "에서 찾기".into(),
            _ => format!("에서 {n}곳, 파일 {}개", number(g.list.files)),
        };
        put(buf, r.x + 2, r.bottom() - 1, r.right() - 1, &format!("{} 전체{t}", g.name), fg(theme::SOFT));
        Some((cursor, r.y))
    }

    fn find(&mut self, app: &mut App, buf: &mut Buffer) -> Option<(u16, u16)> {
        let mouse = self.mouse;
        let where_ = app.cur.name.clone();
        let f = app.find.as_mut()?;
        let (r, cursor) = self.panel(buf, &f.query, "파일 이름");
        let n = r.height.saturating_sub(4) as usize;
        let max = f.hits.len().saturating_sub(n);
        f.top = f.top.min(max);
        if f.hits.is_empty() {
            let t = match (f.wait, f.query.trim().is_empty()) {
                (true, _) => "불러오는 중",
                (_, true) => "찾을 파일 이름을 치세요.",
                _ => "그런 이름의 파일이 없습니다.",
            };
            put(buf, r.x + 2, r.y + 2, r.right(), t, fg(theme::SOFT));
        }
        let q = f.query.trim().to_lowercase();
        for (i, y) in (f.top..f.hits.len()).zip(r.y + 2..r.y + 2 + n as u16) {
            let line = Rect::new(r.x, y, r.width, 1);
            if i == f.pick || mouse.is_some_and(|m| line.contains(m.into())) {
                paint(buf, line, if i == f.pick { theme::ON } else { theme::HOVER });
            }
            if i == f.pick {
                glyph(buf, r.x, y, "❯", 1, fg(theme::POINTER));
            }
            let p = &f.hits[i];
            let k = f.kinds.get(p).copied();
            if let Some(k) = k {
                put(buf, r.x + 2, y, r.right(), side::letter(k), side::kind_style(Some(k)));
            }
            let (dir, name) = p.rsplit_once('/').unwrap_or(("", p));
            let end = r.right() - 1;
            let style = side::kind_style(k);
            let x = matched(buf, r.x + 5, y, end, name, &q, style);
            let dir = if dir.is_empty() { "최상위 폴더" } else { dir };
            put(buf, x + 2, y, end, &clip(dir, end.saturating_sub(x + 2) as usize), fg(theme::SOFT));
            self.hots.push((line, Hot::Hit(i)));
        }
        let t = format!(
            "{where_}의 파일 {}개 중 {}개{}",
            number(f.total),
            number(f.hits.len()),
            if q.is_empty() { " (고친 파일)" } else { "" }
        );
        put(buf, r.x + 2, r.bottom() - 1, r.right() - 1, &t, fg(theme::SOFT));
        Some((cursor, r.y))
    }

    /// 비교할 다른 브랜치를 고르는 창. 누른 칸 바로 아래에 연다
    fn others(&mut self, app: &mut App, buf: &mut Buffer) -> Option<(u16, u16)> {
        let mouse = self.mouse;
        let o = app.others.as_mut()?;
        let (a, y) = (buf.area, self.list.y + 1);
        let x = self.list.x.min(a.right() - 2);
        let h = (o.all.len().min(1000) as u16 + 6).clamp(7, (a.height * 3 / 5).max(7)).min(a.bottom() - y);
        let r = self.window(buf, Rect::new(x, y, 70.min(a.right() - x), h));
        let cursor = ask(buf, r.x + 1, r.y, r.right() - 1, &o.query, "브랜치 이름");
        let n = r.height.saturating_sub(4) as usize;
        // 처음 열 때도 고른 줄이 보이게 하되, 휠로 내린 자리는 그대로 둔다
        o.top = o.top.min(o.hits.len().saturating_sub(n));
        if o.hits.is_empty() {
            let t = if o.all.is_empty() {
                "다른 브랜치가 없습니다."
            } else {
                "그런 이름의 브랜치가 없습니다."
            };
            put(buf, r.x + 2, r.y + 2, r.right(), t, fg(theme::SOFT));
        }
        let q = o.query.trim().to_lowercase();
        for (i, y) in (o.top..o.hits.len()).zip(r.y + 2..r.y + 2 + n as u16) {
            let line = Rect::new(r.x, y, r.width, 1);
            if i == o.pick || mouse.is_some_and(|m| line.contains(m.into())) {
                paint(buf, line, if i == o.pick { theme::ON } else { theme::HOVER });
            }
            if i == o.pick {
                glyph(buf, r.x, y, "❯", 1, fg(theme::POINTER));
            }
            let b = &o.all[o.hits[i]];
            let places = b.places.join(", ");
            let at = (r.right() - 1).saturating_sub(width(&places) as u16).max(r.x + 2);
            let end = at.saturating_sub(1);
            let name = squeeze(&b.name, end.saturating_sub(r.x + 2) as usize);
            matched(buf, r.x + 2, y, end, &name, &q, fg(theme::INK));
            put(buf, at, y, r.right() - 1, &places, fg(theme::SOFT));
            self.hots.push((line, Hot::Other(i)));
        }
        let t = format!("브랜치 {}개 중 {}개", number(o.all.len()), number(o.hits.len()));
        put(buf, r.x + 2, r.bottom() - 1, r.right() - 1, &t, fg(theme::SOFT));
        Some((cursor, r.y))
    }

    // 입력

    /// 화면을 다시 그려야 하면 참
    pub fn event(&mut self, app: &mut App, e: Event) -> bool {
        match e {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.key(app, k),
            Event::Mouse(m) => return self.mouse(app, m),
            Event::Paste(s) => {
                self.esc = false;
                if let Some(f) = &mut app.find {
                    f.query.extend(s.chars().filter(|c| !c.is_control()));
                    app.search();
                } else if let Some(o) = &mut app.others {
                    o.query.extend(s.chars().filter(|c| !c.is_control()));
                    app.narrow();
                } else if let Some(h) = &mut app.here {
                    h.query.extend(s.chars().filter(|c| !c.is_control() || *c == '\t'));
                    app.look();
                } else if let Some(g) = &mut app.grep {
                    g.query.extend(s.chars().filter(|c| !c.is_control() || *c == '\t'));
                    app.sweep();
                } else if app.uses.is_none() {
                    app.typed(&s);
                }
            }
            Event::Resize(..) => {}
            _ => return false,
        }
        true
    }

    fn mouse(&mut self, app: &mut App, m: MouseEvent) -> bool {
        let at = (m.column, m.row);
        let moved = self.mouse.replace(at) != Some(at);
        let held = m.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER)
            || self.command.is_some_and(|f| f());
        let changed = std::mem::replace(&mut self.held, held) != held;
        let popup = app.floating();
        if app.tab == Tab::Git && self.list.contains(at.into()) && !popup {
            app.hover = Some(Instant::now());
        }
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => self.click(app, at),
            // macOS는 Ctrl+클릭을 오른쪽 클릭으로 보낸다
            MouseEventKind::Down(MouseButton::Right) if held => self.click(app, at),
            MouseEventKind::Down(MouseButton::Middle | MouseButton::Right) => self.back(app),
            MouseEventKind::Drag(MouseButton::Left) if self.drag => self.seek(app, at.1),
            MouseEventKind::Drag(MouseButton::Left) => self.pull(app, at.1),
            MouseEventKind::Up(_) => {
                self.drag = false;
                self.pull(app, at.1);
                // 끄는 사이에 다른 것을 열었으면 그 줄이 아니다
                let id = app.view.as_ref().map(|v| v.id);
                if let Some((_, a, b)) = self.lines.take().filter(|l| Some(l.0) == id) {
                    app.copy_place(a, b);
                }
            }
            MouseEventKind::ScrollDown => self.wheel(app, at, 3),
            MouseEventKind::ScrollUp => self.wheel(app, at, -3),
            _ => return moved || changed,
        }
        true
    }

    /// 하나 뒤로 간다. 떠 있는 창이 있으면 창만 닫는다
    fn back(&mut self, app: &mut App) {
        app.tip = None;
        self.esc = false;
        if app.floating() || app.here.is_some() {
            app.dismiss();
        } else {
            app.go_back();
        }
    }

    fn wheel(&mut self, app: &mut App, at: (u16, u16), by: i64) {
        let step = |v: usize| (v as i64 + by).max(0) as usize;
        if let Some(f) = &mut app.find {
            f.top = step(f.top);
        } else if let Some(o) = &mut app.others {
            o.top = step(o.top);
        } else if let Some(u) = app.uses.as_mut().or(app.grep.as_mut().map(|g| &mut g.list)) {
            u.top = step(u.top);
        } else if at.0 < self.body.x {
            let t = app.tops.entry(app.tab).or_default();
            *t = step(*t);
        } else {
            self.scroll(app, by);
        }
    }

    fn click(&mut self, app: &mut App, at: (u16, u16)) {
        app.tip = None;
        self.esc = false;
        self.lines = None;
        let hot = self.hots.iter().rev().find(|h| h.0.contains(at.into())).map(|h| h.1.clone());
        if app.floating() {
            match hot {
                Some(Hot::Hit(i)) => app.pick_hit(i),
                Some(Hot::Other(i)) => app.pick_other(i),
                Some(Hot::Use(i)) if app.grep.is_some() => app.pick_found(i),
                Some(Hot::Use(i)) => app.pick_use(i),
                _ if self.popup.is_some_and(|p| p.contains(at.into())) => {}
                _ => app.dismiss(),
            }
            return;
        }
        // 맨 아랫줄에서 찾던 것은 닫고, 누른 일을 이어서 한다
        app.dismiss();
        match hot {
            Some(Hot::Tab(t)) => self.choose(app, t),
            Some(Hot::Find) => app.start_find(),
            Some(Hot::Back) => app.go_back(),
            Some(Hot::Act(a)) => {
                app.cursor = None;
                // 고른 뒤에는 목록 순서를 바로 맞춰도 된다
                app.act(a);
            }
            Some(Hot::Bar) => {
                self.drag = true;
                self.seek(app, at.1);
            }
            _ if let Some(l) = self.number_at(app, at) => {
                self.lines = app.view.as_ref().map(|v| (v.id, l, l));
            }
            _ if self.held => {
                if let Some((l, c)) = self.code_at(app, at) {
                    app.define(l, c, at);
                }
            }
            _ => {
                if let Some((l, c)) = self.seat(app, at) {
                    app.edit_at(l, c, at.1 - self.body.y, at);
                }
            }
        }
    }

    fn seek(&mut self, app: &mut App, y: u16) {
        let all = self.all(app);
        let r = self.body;
        let y = y.saturating_sub(r.y).min(r.height - 1) as u64;
        // 누른 자리가 막대의 가운데가 되게 한다
        let at = (all * y / r.height as u64).saturating_sub(r.height as u64 / 2);
        match &mut app.graph {
            Some(g) => g.top = at as usize,
            None => app.seek(at),
        }
    }

    fn key(&mut self, app: &mut App, k: KeyEvent) {
        // Cmd를 알려 주는 터미널에서는 Cmd+P도 듣는다
        let ctrl = k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::SUPER);
        let again = std::mem::take(&mut self.esc);
        app.tip = None;
        match k.code {
            KeyCode::Char('c' | 'ㅊ') if ctrl => return app.close(),
            KeyCode::Char('s' | 'ㄴ') if ctrl => return app.save(),
            _ => {}
        }
        if app.find.is_some() {
            return self.find_key(app, k, ctrl);
        }
        if app.others.is_some() {
            return self.others_key(app, k, ctrl);
        }
        if let Some(h) = &mut app.here {
            return match k.code {
                KeyCode::Esc => app.dismiss(),
                KeyCode::Enter | KeyCode::Down => app.aim(1),
                KeyCode::Up => app.aim(-1),
                KeyCode::Char('f' | 'ㄹ') if ctrl => app.start_search(),
                _ if type_in(&mut h.query, k, ctrl) => app.look(),
                _ => {}
            };
        }
        if let Some(g) = &mut app.grep {
            let n = self.popup.map_or(1, |p| p.height.saturating_sub(6)).max(1);
            return match k.code {
                KeyCode::Esc => app.dismiss(),
                KeyCode::Enter => {
                    let i = g.list.pick;
                    app.pick_found(i);
                }
                KeyCode::Up => move_in(&mut g.list, -1, n),
                KeyCode::Down => move_in(&mut g.list, 1, n),
                KeyCode::PageUp => move_in(&mut g.list, -(n as i64), n),
                KeyCode::PageDown => move_in(&mut g.list, n as i64, n),
                _ if type_in(&mut g.query, k, ctrl) => app.sweep(),
                _ => {}
            };
        }
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        // macOS 터미널은 Option+←를 Alt+B로 보낸다
        let back = alt && matches!(k.code, KeyCode::Left | KeyCode::Char('b' | 'ㅠ'));
        if app.uses.is_some() {
            match k.code {
                KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('q' | 'ㅂ') => app.uses = None,
                _ if back => app.uses = None,
                KeyCode::Enter => {
                    if let Some(u) = &app.uses {
                        app.pick_use(u.pick);
                    }
                }
                KeyCode::Up => self.move_use(app, -1),
                KeyCode::Down => self.move_use(app, 1),
                KeyCode::PageUp => self.move_use(app, -10),
                KeyCode::PageDown => self.move_use(app, 10),
                _ => {}
            }
            return;
        }
        let page = self.body.height.saturating_sub(2) as i64;
        // 고치는 동안에는 ctrl이나 alt와 함께 누른 글자와 ←만 원래 일을 한다
        let plain = !ctrl && !alt;
        if app.editing() && (plain || !matches!(k.code, KeyCode::Char(_) | KeyCode::Left)) {
            if plain && k.code == KeyCode::Esc {
                app.stop_editing(again);
                self.esc = app.editing();
            } else if plain {
                edit_key(app, k.code, page);
            }
            return;
        }
        match k.code {
            KeyCode::Char('p' | 'ㅔ') if ctrl => app.start_find(),
            KeyCode::Char('f' | 'ㄹ') if ctrl => app.start_search(),
            KeyCode::Char('d' | 'ㅇ') if ctrl => self.scroll(app, page / 2),
            KeyCode::Char('u' | 'ㅕ') if ctrl => self.scroll(app, -page / 2),
            _ if back => app.go_back(),
            KeyCode::Char(_) if ctrl || alt => {}
            // 한글을 치는 상태에서도 같은 자리의 키가 듣는다
            KeyCode::Char('q' | 'ㅂ') => app.close(),
            KeyCode::Char('j' | 'ㅓ') => self.scroll(app, 1),
            KeyCode::Char('k' | 'ㅏ') => self.scroll(app, -1),
            // 한글 자판에서는 터미널이 Shift를 알려 줄 때만 이전으로 간다
            KeyCode::Char('n' | 'N' | 'ㅜ') => app.step(!k.modifiers.contains(KeyModifiers::SHIFT)),
            KeyCode::Char(' ') | KeyCode::PageDown => self.scroll(app, page),
            KeyCode::PageUp => self.scroll(app, -page),
            KeyCode::Home => self.scroll(app, -(u32::MAX as i64)),
            KeyCode::End => self.scroll(app, u32::MAX as i64),
            KeyCode::Backspace => app.go_back(),
            KeyCode::Char(c @ '1'..='5') => {
                if let Some(t) = app.tabs().get(c as usize - '1' as usize) {
                    self.choose(app, *t);
                }
            }
            KeyCode::Tab | KeyCode::BackTab => {
                let t = app.tabs();
                let i = t.iter().position(|t| *t == app.tab).unwrap_or(0);
                let n = if k.code == KeyCode::Tab { i + 1 } else { i + t.len() - 1 };
                self.choose(app, t[n % t.len()]);
            }
            k @ (KeyCode::Up | KeyCode::Down | KeyCode::Enter | KeyCode::Left | KeyCode::Right)
                if self.graphing(app) =>
            {
                self.graph_key(app, k);
            }
            // 접힌 목록에서는 고를 것이 보이지 않는다
            KeyCode::Up | KeyCode::Down | KeyCode::Enter | KeyCode::Left | KeyCode::Right if self.shut => {}
            KeyCode::Up => self.step(app, -1),
            KeyCode::Down => self.step(app, 1),
            KeyCode::Enter => {
                if let Some(a) = self.picked(app) {
                    app.act(a);
                }
            }
            KeyCode::Left | KeyCode::Right => self.fold(app, k.code == KeyCode::Right),
            KeyCode::Esc => app.cursor = None,
            _ => {}
        }
    }

    fn picked(&self, app: &App) -> Option<Act> {
        self.items.get(app.cursor?)?.act.clone()
    }

    fn step(&self, app: &mut App, by: i64) {
        // 처음에는 지금 보고 있는 줄에서 시작한다
        let start = app.cursor.or_else(|| self.items.iter().position(|i| i.act.as_ref().is_some_and(|a| app.on(a))));
        let mut i = start.map_or(if by > 0 { -1 } else { self.items.len() as i64 }, |i| i as i64);
        loop {
            i += by;
            match usize::try_from(i).ok().and_then(|i| self.items.get(i)) {
                None => return,
                // 제목이 여러 줄이면 한 번에 넘어간다
                Some(t) if t.act.is_some() && start.is_none_or(|s| self.items[s].act != t.act) => break,
                Some(_) => {}
            }
        }
        // 여러 줄짜리는 첫 줄에 선다
        let mut i = i as usize;
        while i > 0 && self.items[i - 1].act == self.items[i].act {
            i -= 1;
        }
        app.cursor = Some(i);
        app.reveal = true;
    }

    /// 오른쪽 화살표는 펼치고 왼쪽 화살표는 접는다
    fn fold(&self, app: &mut App, open: bool) {
        let Some(a) = self.picked(app) else { return };
        let now = match &a {
            // 열려 있으면 화살표 키가 그래프로 넘어간다
            Act::Graph if open => return app.act(a),
            Act::Fold(k) => app.folds.contains(k),
            Act::Dir(k) => app.dirs.contains(k),
            Act::Shut(k) => !app.shut.contains(k),
            Act::Commit(h) => app.commit.as_ref() == Some(h),
            _ => return,
        };
        if now != open {
            app.act(a);
        }
    }

    fn move_use(&self, app: &mut App, by: i64) {
        let n = self.popup.map_or(1, |p| p.height.saturating_sub(4));
        if let Some(u) = &mut app.uses {
            move_in(u, by, n);
        }
    }

    fn find_key(&mut self, app: &mut App, k: KeyEvent, ctrl: bool) {
        let n = self.popup.map_or(1, |p| p.height.saturating_sub(6)).max(1) as usize;
        let Some(f) = &mut app.find else { return };
        let go = |f: &mut crate::app::Find, by| move_pick(&mut f.pick, &mut f.top, f.hits.len(), by, n);
        match k.code {
            KeyCode::Esc => app.find = None,
            KeyCode::Enter => {
                let i = f.pick;
                app.pick_hit(i);
            }
            KeyCode::Up => go(f, -1),
            KeyCode::Down => go(f, 1),
            KeyCode::PageUp => go(f, -(n as i64)),
            KeyCode::PageDown => go(f, n as i64),
            KeyCode::Char('p' | 'ㅔ') if ctrl => app.find = None,
            _ if type_in(&mut f.query, k, ctrl) => app.search(),
            _ => {}
        }
    }

    fn others_key(&mut self, app: &mut App, k: KeyEvent, ctrl: bool) {
        let n = self.popup.map_or(1, |p| p.height.saturating_sub(6)).max(1) as usize;
        let Some(o) = &mut app.others else { return };
        let go = |o: &mut crate::app::Others, by| move_pick(&mut o.pick, &mut o.top, o.hits.len(), by, n);
        match k.code {
            KeyCode::Esc => app.others = None,
            KeyCode::Enter => {
                let i = o.pick;
                app.pick_other(i);
            }
            KeyCode::Up => go(o, -1),
            KeyCode::Down => go(o, 1),
            KeyCode::PageUp => go(o, -(n as i64)),
            KeyCode::PageDown => go(o, n as i64),
            _ if type_in(&mut o.query, k, ctrl) => app.narrow(),
            _ => {}
        }
    }
}

/// 이름을 놓고 다음 칸을 답한다. 소문자로 친 글자 `q`와 맞은 곳은 눈에 띄게 한다
fn matched(buf: &mut Buffer, x: u16, y: u16, end: u16, name: &str, q: &str, style: Style) -> u16 {
    // 소문자로 바꾸면 길이가 달라지는 글자가 있으면 표시하지 않는다
    let low = name.to_lowercase();
    let at = (!q.is_empty() && low.len() == name.len()).then(|| low.find(q)).flatten();
    match at.and_then(|s| Some((name.get(..s)?, name.get(s..s + q.len())?, name.get(s + q.len()..)?))) {
        Some((h, m, t)) => {
            let x = put(buf, x, y, end, h, style);
            let x = put(buf, x, y, end, m, bold(theme::MATCH));
            put(buf, x, y, end, t, style)
        }
        None => put(buf, x, y, end, name, style),
    }
}

/// `n`줄이 보이는 `all`줄짜리 목록에서 고른 줄을 옮기고, 그 줄이 보이게 한다
fn move_pick(pick: &mut usize, top: &mut usize, all: usize, by: i64, n: usize) {
    *pick = (*pick as i64 + by).clamp(0, all.saturating_sub(1) as i64) as usize;
    *top = (*top).clamp((*pick + 1).saturating_sub(n), *pick);
}

/// 파일별로 묶인 목록에서 고른 줄을 옮기고, 그 줄이 보이게 한다
fn move_in(u: &mut Uses, by: i64, n: u16) {
    u.step(by);
    // 파일의 첫 줄이면 파일 이름도 보이게 한다
    let head = u.pick - usize::from(matches!(u.rows.get(u.pick.wrapping_sub(1)), Some(UseRow::File(..))));
    u.top = if head < u.top { head } else { u.top.max((u.pick + 1).saturating_sub(n as usize)) };
}

/// 찾을 글자를 고친다. 글자가 바뀌는 키면 참
fn type_in(q: &mut String, k: KeyEvent, ctrl: bool) -> bool {
    match k.code {
        KeyCode::Char('u' | 'ㅕ') if ctrl => q.clear(),
        KeyCode::Char(_) if ctrl || k.modifiers.contains(KeyModifiers::ALT) => return false,
        KeyCode::Backspace => drop(q.pop()),
        KeyCode::Char(c) => q.push(c),
        _ => return false,
    }
    true
}

/// 찾을 글자를 치는 줄을 그리고, 커서가 놓일 칸을 답한다
fn ask(buf: &mut Buffer, x: u16, y: u16, end: u16, query: &str, hint: &str) -> u16 {
    let x = put(buf, x, y, end, "⌕ ", fg(theme::SOFT));
    let room = end.saturating_sub(x + 1) as usize;
    // 긴 글자를 치면 끝이 보이게 한다
    let mut q = query;
    while width(q) > room {
        q = &q[q.chars().next().map_or(0, char::len_utf8)..];
    }
    if q.is_empty() {
        put(buf, x, y, end, hint, fg(theme::SOFT));
    }
    put(buf, x, y, end, q, fg(theme::STRONG)).min(end)
}

fn edit_key(app: &mut App, k: KeyCode, page: i64) {
    match k {
        KeyCode::Char(c) => app.typed(c.encode_utf8(&mut [0; 4])),
        KeyCode::Enter => app.typed("\n"),
        KeyCode::Backspace | KeyCode::Delete => app.erase(k == KeyCode::Backspace),
        KeyCode::Left => app.go(Go::Left),
        KeyCode::Right => app.go(Go::Right),
        KeyCode::Up => app.go(Go::Rows(-1)),
        KeyCode::Down => app.go(Go::Rows(1)),
        KeyCode::PageUp => app.go(Go::Rows(-page)),
        KeyCode::PageDown => app.go(Go::Rows(page)),
        KeyCode::Home => app.go(Go::Home),
        KeyCode::End => app.go(Go::End),
        KeyCode::Tab => app.indent(),
        _ => {}
    }
}

/// 전체 가운데 어디를 보는지 보여 주는 막대. 다 보이면 그리지 않는다
fn bar(buf: &mut Buffer, r: Rect, at: u64, all: u64, bg: Color) -> bool {
    let h = r.height as u64;
    if all <= h || h == 0 {
        return false;
    }
    let len = (h * h / all).max(1);
    let top = (at * (h - len)).div_ceil((all - h).max(1)).min(h - len);
    paint(buf, r, bg);
    paint(buf, Rect::new(r.x, r.y + top as u16, 1, len as u16), theme::THUMB);
    true
}

fn divide(buf: &mut Buffer, x: u16, y: u16) {
    if buf[(x, y)].symbol() == " " {
        glyph(buf, x, y, "│", 1, fg(theme::LINE));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Same,
    Hit,
    Old,
    New,
}

/// 코드 한 줄의 한 조각을 그리고, 들여쓴 칸과 그린 글자의 범위를 답한다. `words`는 짝이 되는 줄과 다른 자리다
#[allow(clippy::too_many_arguments)]
fn code_line(
    buf: &mut Buffer,
    r: Rect,
    w: usize,
    t: &Text,
    line: u32,
    part: u32,
    look: Look,
    words: &[Range<usize>],
) -> Option<(u16, usize, usize)> {
    if line == NONE {
        paint(buf, r, theme::NONE_BG);
        return None;
    }
    let bg = match look {
        Look::Same => theme::BG,
        Look::Hit => theme::HIT_BG,
        Look::Old => theme::DEL_BG,
        Look::New => theme::ADD_BG,
    };
    let l = t.line(line as usize);
    let cuts = text::wraps(l, w);
    let part = part as usize;
    if part > cuts.len() {
        // 반대쪽이 더 길어 남은 자리
        paint(buf, r, bg);
        return None;
    }
    paint(buf, r, bg);
    if part == 0 {
        let no = (line + 1).to_string();
        let (color, sign) = match look {
            Look::Same => (theme::DIM, ""),
            Look::Hit => (theme::STRONG, ""),
            Look::Old => (theme::DELETED, "-"),
            Look::New => (theme::ADDED, "+"),
        };
        put(buf, r.x + 5u16.saturating_sub(no.len() as u16), r.y, r.right(), &no, fg(color));
        put(buf, r.x + 6, r.y, r.right(), sign, fg(color));
    }
    let from = if part == 0 { 0 } else { cuts[part - 1] };
    let to = cuts.get(part).copied().unwrap_or(l.len());
    let start = t.start(line as usize);
    let lead = l.len() - l.trim_start_matches([' ', '\t']).len();
    let hang = if part == 0 { 0 } else { text::hang(l, w) as u16 };
    let mut x = r.x + GUTTER + hang;
    let mut col = 0;
    for c in cells(l) {
        if c.at >= to {
            break;
        }
        let w = c.width as u16;
        if c.at >= from {
            glyph(buf, x, r.y, c.text, w, theme::tok(t.tok(start + c.at)));
            if words.iter().any(|r| r.contains(&c.at)) {
                let bg = if look == Look::Old { theme::DEL_HOT } else { theme::ADD_HOT };
                buf.set_style(Rect::new(x, r.y, w, 1), Style::new().bg(bg));
            }
            // 들여쓰기 안내선
            if part == 0 && c.at < lead && lead < l.len() && col % 4 == 0 {
                glyph(buf, x, r.y, "│", 1, fg(theme::GUIDE));
            }
            x += w;
        }
        col += c.width;
    }
    Some((hang, from, to))
}

/// 표준 라이브러리 경로에서 `python3.11/` 뒤의 위치
fn std_root(s: &str) -> Option<usize> {
    let i = s.rfind("/python3").or_else(|| s.rfind("/Lib/"))?;
    Some(i + 1 + s[i + 1..].find('/')? + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_paths_start_after_the_python_folder() {
        for (p, want) in [
            ("/usr/lib/python3.11/json/decoder.py", Some("json/decoder.py")),
            ("C:/Python311/Lib/json/decoder.py", Some("json/decoder.py")),
            ("/somewhere/else.py", None),
        ] {
            assert_eq!(std_root(p).map(|i| &p[i..]), want, "{p}");
        }
    }

    #[test]
    fn the_bar_shows_the_place() {
        let at = |at, all| {
            let mut b = Buffer::empty(Rect::new(0, 0, 1, 10));
            let drawn = bar(&mut b, Rect::new(0, 0, 1, 10), at, all, theme::BG);
            (drawn, (0..10).filter(|&y| b[(0, y)].bg == theme::THUMB).collect::<Vec<_>>())
        };
        assert_eq!(at(0, 10), (false, vec![]), "다 보이면 그리지 않는다");
        assert_eq!(at(0, 50), (true, vec![0, 1]));
        assert_eq!(at(1, 50), (true, vec![1, 2]), "맨 위가 아니면 조금은 내려와 있다");
        assert_eq!(at(40, 50), (true, vec![8, 9]));
        assert_eq!(at(9_990, 10_000), (true, vec![9]));
    }

    #[test]
    fn text_stops_at_the_edge() {
        let mut b = Buffer::empty(Rect::new(0, 0, 6, 1));
        assert_eq!(put(&mut b, 0, 0, 4, "a가나", Style::new()), 3, "반쪽 글자는 놓지 않는다");
        assert_eq!([0, 1, 3, 5].map(|x| b[(x, 0)].symbol()), ["a", "가", " ", " "]);
    }
}
