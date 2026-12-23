//! 왼쪽 목록의 줄을 만든다. Git 트리, 파일 트리, 커밋 목록이 같은 모양의 줄을 쓴다.

use crate::app::{Act, App, Id, Load, Tab, short};
use crate::git::{self, Change, Kind, Ref, RefKind};
use crate::graph::{self, Leaf, Mark, What};
use crate::icons::{self, Icon};
use crate::text::{clip, number, width};
use crate::theme::{self, bold, fg};
use ratatui::style::{Modifier, Style};
use std::collections::{HashMap, HashSet};

pub struct Seg {
    pub text: String,
    pub style: Style,
    pub act: Option<Act>,
    /// 고른 줄에서 밝아지는 이름
    pub name: bool,
    /// 이 글자의 처음 두 칸에 놓는 그림
    pub icon: Option<Icon>,
}

#[derive(Default)]
pub struct Item {
    pub act: Option<Act>,
    pub left: Vec<Seg>,
    pub right: Vec<Seg>,
    /// 파일 트리의 안내선 수
    pub guides: usize,
    pub fresh: bool,
    /// 목록을 내려도 맨 위에 남는 줄
    pub pin: bool,
}

fn seg(text: impl Into<String>, style: Style) -> Seg {
    Seg { text: text.into(), style, act: None, name: false, icon: None }
}

impl Item {
    fn new(act: Act) -> Self {
        Self { act: Some(act), ..Self::default() }
    }

    fn left(mut self, t: impl Into<String>, s: Style) -> Self {
        self.left.push(seg(t, s));
        self
    }

    fn name(mut self, t: impl Into<String>, s: Style) -> Self {
        self.left.push(Seg { name: true, ..seg(t, s) });
        self
    }

    fn icon(mut self, i: Icon) -> Self {
        self.left.push(Seg { icon: Some(i), ..seg("   ", Style::new()) });
        self
    }

    fn right(mut self, t: impl Into<String>, s: Style) -> Self {
        self.right.push(seg(t, s));
        self
    }

    fn note(t: impl Into<String>) -> Self {
        Self::default().left(format!("  {}", t.into()), fg(theme::SOFT))
    }
}

pub fn ago(now: i64, t: i64) -> String {
    let m = (now - t).max(0) / 60;
    match m {
        _ if t == 0 => String::new(),
        0 => "방금".into(),
        1..60 => format!("{m}분 전"),
        60..1440 => format!("{}시간 전", m / 60),
        1440..525_600 => format!("{}일 전", m / 1440),
        _ => format!("{}년 전", m / 525_600),
    }
}

/// 오른쪽 끝을 맞춘 글자
fn end(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(width(s))))
}

/// 왼쪽을 맞추고, 넘치면 줄인다
fn pad(s: &str, min: usize, max: usize) -> String {
    let s = clip(s, max);
    let n = min.saturating_sub(width(&s));
    s + &" ".repeat(n)
}

pub fn kind_style(k: Option<Kind>) -> Style {
    fg(match k {
        Some(Kind::Added) => theme::ADDED,
        Some(Kind::Deleted) => theme::DELETED,
        Some(_) => theme::MODIFIED,
        None => theme::INK,
    })
}

pub fn letter(k: Kind) -> &'static str {
    match k {
        Kind::Added => "A",
        Kind::Modified => "M",
        Kind::Deleted => "D",
        Kind::Renamed => "R",
    }
}

/// 더하고 뺀 줄 수
pub fn count(c: &Change) -> Vec<Seg> {
    let (a, d) = c.lines.unwrap_or_default();
    let mut o = vec![];
    if a > 0 {
        o.push(seg(format!(" +{}", number(a as usize)), fg(theme::ADDED)));
    }
    if d > 0 {
        o.push(seg(format!(" -{}", number(d as usize)), fg(theme::DELETED)));
    }
    o
}

/// `pictures`는 터미널이 그림을 그릴 수 있는지다
pub fn items(app: &App, w: usize, pictures: bool) -> Vec<Item> {
    match app.tab {
        Tab::Git => Tree { app, now: (app.now)(), out: vec![], w }.draw(),
        Tab::Files => files(app, pictures),
        Tab::All => all(app, pictures),
        Tab::Changes => changes(app, w, pictures),
        Tab::Commits => commits(app, w, pictures),
    }
}

struct Tree<'a> {
    app: &'a App,
    now: i64,
    out: Vec<Item>,
    w: usize,
}

impl Tree<'_> {
    fn draw(mut self) -> Vec<Item> {
        let app = self.app;
        let wait = |n: usize| if app.refs_ready { number(n) } else { String::new() };
        let pairs: HashSet<String> = app.paired().into_iter().collect();
        let (pair, own): (Vec<&Ref>, Vec<&Ref>) = app.refs.of(RefKind::Local).partition(|r| pairs.contains(&r.name));

        if self.node(0, "브랜치", "l", &wait(own.len() + pair.len())) {
            self.branches(&own);
            if !pair.is_empty() && self.node(1, "워크트리용 브랜치", "pairs", &number(pair.len())) {
                for r in pair {
                    self.branch(r, 2, &r.name);
                }
            }
        }
        let remote: Vec<&Ref> = app.refs.of(RefKind::Remote).collect();
        if self.node(0, "원격", "r", &wait(remote.len())) {
            self.branches(&remote);
            self.empty(remote.is_empty(), "원격 브랜치가 없습니다");
        }
        if self.node(0, "stash", "s", &wait(app.refs.stash.len())) {
            for s in &app.refs.stash {
                let i = Item::new(Act::Open(Id::Stash(s.hash.clone())))
                    .left(indent(1), Style::new())
                    .name(s.subject.clone(), fg(theme::INK));
                self.out.push(self.when(i, s.files, s.time));
            }
            self.empty(app.refs.stash.is_empty(), "stash가 없습니다");
        }
        let tags: Vec<&Ref> = app.refs.of(RefKind::Tag).collect();
        if self.node(0, "태그", "t", &wait(tags.len())) {
            for r in &tags {
                self.branch(r, 1, &r.name);
            }
            self.empty(tags.is_empty(), "태그가 없습니다");
        }
        if self.node(0, "서브모듈", "m", &wait(app.refs.subs.len())) {
            for s in &app.refs.subs {
                let sub = if s.ready { short(&s.hash) } else { "아직 받지 않음" };
                self.out.push(
                    Item::new(Act::Open(Id::Submodule(s.path.clone())))
                        .left(indent(1), Style::new())
                        .name(pad(&s.path, 15, 40), fg(theme::INK))
                        .left(format!("  {sub}"), fg(theme::SOFT)),
                );
            }
            self.empty(app.refs.subs.is_empty(), "서브모듈이 없습니다");
        }
        if self.node(0, "커밋 그래프", "g", "") {
            self.graph(&pairs);
        }
        if self.node(0, "워크트리", "w", &number(app.trees.len())) {
            for &i in &app.order {
                self.worktree(i);
            }
        }
        self.out
    }

    /// 펼치는 줄. 펼쳐져 있으면 참
    fn node(&mut self, depth: usize, name: &str, key: &str, n: &str) -> bool {
        let open = self.app.folds.contains(key);
        let style = if depth == 0 { bold(theme::STRONG) } else { fg(theme::STRONG) };
        self.out.push(
            Item::new(Act::Fold(key.into()))
                .left(format!("{}{}", " ".repeat(depth * 2 + 1), if open { "▾ " } else { "▸ " }), fg(theme::INK))
                .left(name, style)
                .left(format!(" {n}"), fg(theme::SOFT)),
        );
        open
    }

    fn empty(&mut self, none: bool, t: &str) {
        if none && self.app.refs_ready {
            self.out.push(Item::default().left(format!("     {t}"), fg(theme::SOFT)));
        }
    }

    fn when(&self, i: Item, files: usize, t: i64) -> Item {
        let i = if files > 0 { i.right(format!("{}개", number(files)), fg(theme::MODIFIED)) } else { i };
        i.right(end(&ago(self.now, t), 10), fg(theme::SOFT))
    }

    /// 앞부분이 같은 브랜치가 둘 이상이면 폴더로 묶는다
    fn branches(&mut self, list: &[&Ref]) {
        let mut groups: Vec<(&str, Vec<&Ref>)> = vec![];
        for r in list {
            let k = r.name.split_once('/').map_or("", |x| x.0);
            match groups.iter_mut().find(|g| g.0 == k) {
                Some(g) => g.1.push(r),
                None => groups.push((k, vec![r])),
            }
        }
        for (k, l) in groups {
            if k.is_empty() || l.len() == 1 {
                for r in l {
                    self.branch(r, 1, &r.name);
                }
            } else {
                let key = format!("b:{:?}:{k}", l[0].kind);
                if self.node(1, k, &key, &number(l.len())) {
                    for r in l {
                        self.branch(r, 2, &r.name[k.len() + 1..]);
                    }
                }
            }
        }
    }

    fn branch(&mut self, r: &Ref, depth: usize, name: &str) {
        let used = (r.kind == RefKind::Local)
            .then(|| self.app.trees.iter().find(|t| t.branch.as_ref() == Some(&r.name)))
            .flatten();
        let mark = if used.is_some_and(|t| t.main) { "● " } else { "  " };
        let mut i = Item::new(Act::Open(Id::Ref(r.kind, r.name.clone())))
            .left(format!("{}{mark}", " ".repeat(depth * 2 + 1)), fg(theme::INK))
            .name(pad(name, 15, 26), fg(theme::INK));
        if let Some(t) = used {
            i = i.left(format!("  {}", if t.main { "메인 폴더" } else { &t.name }), fg(theme::POINTER));
        }
        i = i.left(format!("  {}", r.subject), fg(theme::SOFT));
        if r.kind != RefKind::Tag
            && let Some(&(a, d)) = self.app.ahead.get(&r.hash)
        {
            let mut s = vec![];
            if a > 0 {
                s.push(format!("{}↑", number(a as usize)));
            }
            if d > 0 {
                s.push(format!("{}↓", number(d as usize)));
            }
            i = i.right(s.join(" "), fg(theme::MODIFIED));
        }
        self.out.push(self.when(i, 0, r.time));
    }

    fn worktree(&mut self, i: usize) {
        let t = &self.app.trees[i];
        let mut o = Item::new(Act::Open(Id::Tree(t.path.clone())))
            .left(indent(1), Style::new())
            .name(pad(&t.name, 15, 26), fg(theme::INK));
        (o.pin, o.fresh) = (t.main, self.app.fresh.contains_key(&t.path));
        if t.main {
            o = o.left("  메인 폴더", fg(theme::POINTER));
        }
        let Some(s) = &t.status else {
            self.out.push(o.left("  읽는 중", fg(theme::SOFT)));
            return;
        };
        let sub = match (&s.error, s.files.is_empty()) {
            (Some(e), _) => e.clone(),
            (None, true) => "미커밋 없음".into(),
            _ if t.main => t.branch.clone().unwrap_or_default(),
            _ => s.top.iter().map(|d| d.rsplit('/').next().unwrap_or(d)).collect::<Vec<_>>().join(", "),
        };
        let (n, time) = (s.files.len(), s.time());
        self.out.push(self.when(o.left(format!("  {sub}"), fg(theme::SOFT)), n, time));
    }

    fn graph(&mut self, pairs: &HashSet<String>) {
        let app = self.app;
        let Some(log) = &app.history else { return self.out.push(Item::note("   불러오는 중")) };
        enum On<'a> {
            Tree(usize),
            Stash(&'a git::Stash),
        }
        let mut on: Vec<(u64, On, Leaf)> = vec![];
        for &i in &app.order {
            let t = &app.trees[i];
            let s = t.status.as_ref();
            let mark = if s.is_some_and(|s| !s.files.is_empty()) { Mark::Dirty } else { Mark::Clean };
            on.push((s.map_or(0, |s| s.nanos), On::Tree(i), Leaf { commit: t.head.clone(), mark }));
        }
        for s in &app.refs.stash {
            on.push((s.time as u64 * 1_000_000_000, On::Stash(s), Leaf { commit: s.base.clone(), mark: Mark::Stash }));
        }
        on.sort_by_key(|x| std::cmp::Reverse(x.0));
        let (on, leaves): (Vec<On>, Vec<Leaf>) = on.into_iter().map(|x| (x.1, x.2)).unzip();
        let mut tips: HashMap<&str, Vec<&Ref>> = HashMap::new();
        for r in app.refs.refs.iter().filter(|r| r.kind != RefKind::Tag && !pairs.contains(&r.name)) {
            tips.entry(&r.hash).or_default().push(r);
        }
        let named: HashSet<&str> = tips.keys().copied().collect();
        let lines = graph::lines(log, &leaves, &named, &app.folds);
        // 가지가 많은 저장소에서도 이름이 보일 자리를 남긴다
        let max = (self.w * 2 / 5).max(8);
        let wide = lines.iter().map(|l| l.cells.len()).max().unwrap_or(0).min(max);
        for l in lines {
            let mut i = Item { left: vec![seg("  ", Style::new())], ..Item::default() };
            for x in 0..wide {
                let (ch, c) = l.cells.get(x).copied().unwrap_or((' ', 0));
                let cut = x + 1 == wide && l.cells.len() > wide;
                i.left.push(seg(if cut { '…' } else { ch }, fg(theme::lane(c))));
            }
            i = i.left("  ", Style::new());
            let link = fg(theme::SOFT).add_modifier(Modifier::UNDERLINED);
            i = match l.what {
                What::Run(k, open, n) => {
                    i.act = Some(Act::Fold(k));
                    i.left(format!("커밋 {n}개 {}", if open { "접기" } else { "펼치기" }), link)
                }
                What::More(k, all, n) => {
                    i.act = Some(Act::Fold(k));
                    i.left(if all { "워크트리 접기".into() } else { format!("워크트리 {n}개 더 보기") }, link)
                }
                What::Leaf(n) => match &on[n] {
                    On::Tree(t) => {
                        let t = &app.trees[*t];
                        i.act = Some(Act::Open(Id::Tree(t.path.clone())));
                        i.fresh = app.fresh.contains_key(&t.path);
                        let (n, time) = t.status.as_ref().map_or((0, 0), |s| (s.files.len(), s.time()));
                        let name = if t.main { "메인 폴더" } else { &t.name };
                        self.when(i.name(name, fg(theme::INK)), n, time)
                    }
                    On::Stash(s) => {
                        i.act = Some(Act::Open(Id::Stash(s.hash.clone())));
                        self.when(i.name(s.subject.clone(), fg(theme::INK)), s.files, s.time)
                    }
                },
                What::Commit(n) => {
                    let c = &log[n];
                    i.act = Some(Act::Open(Id::Commit(c.hash.clone())));
                    for r in tips.get(c.hash.as_str()).into_iter().flatten() {
                        let color = if r.kind == RefKind::Remote { theme::REMOTE } else { theme::POINTER };
                        i = i.left(format!("{} ", clip(&r.name, 26)), fg(color));
                    }
                    self.when(i.name(c.subject.clone(), fg(theme::SOFT)), 0, c.time)
                }
            };
            self.out.push(i);
        }
    }
}

fn indent(depth: usize) -> String {
    " ".repeat(depth * 2 + 3)
}

/// 파일 트리를 만드는 방법
struct Folders<'a, T> {
    path: fn(&T) -> &str,
    /// 펼쳐진 폴더인지와 누르면 할 일
    open: &'a dyn Fn(&str) -> (bool, Act),
    file: &'a dyn Fn(&T, Item) -> Item,
    /// 파일 없이 이어지는 폴더를 한 줄로 합친다
    join: bool,
    /// 그림으로 종류를 알린다. 아니면 파일은 색 네모, 폴더는 굵은 이름으로 알린다
    pictures: bool,
}

impl<T> Folders<'_, T> {
    /// `list`는 폴더를 앞에 두고 정렬되어 있어야 한다. `at`은 이미 그린 경로의 길이다
    fn draw(&self, list: &[T], at: usize, depth: usize, out: &mut Vec<Item>) {
        let mut i = 0;
        while i < list.len() {
            let p = (self.path)(&list[i]);
            let Some(n) = p[at..].find('/') else {
                let base = Item { guides: depth, ..Item::default() };
                let (gap, icon) = (" ".repeat(depth * 2 + 2), icons::file(p));
                let base = if self.pictures {
                    base.left(gap + "  ", Style::new()).icon(icon)
                } else {
                    base.left(gap, Style::new()).left("■ ", fg(icon.color()))
                };
                out.push((self.file)(&list[i], base));
                i += 1;
                continue;
            };
            let mut end = at + n;
            let len = list[i..].partition_point(|x| (self.path)(x).starts_with(&p[..=end]));
            let inner = &list[i..i + len];
            if self.join {
                let last = (self.path)(&inner[len - 1]);
                while let Some(n) = p[end + 1..].find('/') {
                    if !last.starts_with(&p[..=end + 1 + n]) {
                        break;
                    }
                    end += 1 + n;
                }
            }
            let (open, act) = (self.open)(&p[..end]);
            let mut o = Item::new(act)
                .left(format!("{}{}", " ".repeat(depth * 2 + 2), if open { "▾ " } else { "▸ " }), fg(theme::INK))
                .right(number(len), fg(theme::SOFT));
            o = if self.pictures {
                o.icon(icons::folder(&p[..end], open)).name(&p[at..end], fg(theme::INK))
            } else {
                o.name(&p[at..end], bold(theme::STRONG))
            };
            o.guides = depth;
            out.push(o);
            if open {
                self.draw(inner, end + 1, depth + 1, out);
            }
            i += len;
        }
    }
}

fn base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

fn changed_file(c: &Change, act: Act, mut i: Item) -> Item {
    i.act = Some(act);
    i = i.name(base(&c.path), kind_style(Some(c.kind)));
    i.right = count(c);
    i.right(format!("  {}", letter(c.kind)), kind_style(Some(c.kind)))
}

fn files(app: &App, pictures: bool) -> Vec<Item> {
    let list = match &app.cur.files {
        Load::Ok(l) if l.is_empty() => return vec![Item::note("파일이 없습니다.")],
        Load::Ok(l) => l,
        Load::Err(e) => return vec![Item::note(e)],
        _ => return vec![Item::note("불러오는 중")],
    };
    let kinds: HashMap<&str, Kind> =
        app.cur.changes.ok().map(|l| l.iter().map(|c| (c.path.as_str(), c.kind)).collect()).unwrap_or_default();
    let mut out = vec![];
    let f = Folders::<String> {
        path: |p| p,
        open: &|d| (app.dirs.contains(d), Act::Dir(d.into())),
        file: &|p, mut i| {
            let k = kinds.get(p.as_str()).copied();
            i.act = Some(Act::File(p.clone()));
            i = i.name(base(p), kind_style(k));
            match k {
                Some(k) => i.right(letter(k), kind_style(Some(k))),
                None => i,
            }
        },
        join: false,
        pictures,
    };
    f.draw(list, 0, 0, &mut out);
    out
}

fn all(app: &App, pictures: bool) -> Vec<Item> {
    let mut head = Item { pin: true, ..Item::default() }.left("  기준 ", fg(theme::SOFT));
    for b in app.bases() {
        let on = app.against.as_ref() == Some(&b);
        let style = if on { fg(theme::STRONG).bg(theme::ON) } else { fg(theme::SOFT) };
        head.left.push(Seg { act: Some(Act::Base(b.clone())), ..seg(format!(" {b} "), style) });
    }
    let mut out = vec![head];
    let blank = || Item { pin: true, ..Item::default() };
    let list = match &app.cur.all {
        Load::Ok(l) => l,
        Load::Err(e) => {
            out.extend([blank(), Item::note(e)]);
            return out;
        }
        _ => {
            out.extend([blank(), Item::note("불러오는 중")]);
            return out;
        }
    };
    let (a, d) = list.iter().filter_map(|c| c.lines).fold((0, 0), |s, l| (s.0 + l.0 as usize, s.1 + l.1 as usize));
    out.push(
        blank()
            .left(format!("  {}개 파일", number(list.len())), fg(theme::SOFT))
            .left(format!(" +{}", number(a)), fg(theme::ADDED))
            .left(format!(" -{}", number(d)), fg(theme::DELETED)),
    );
    out.push(blank());
    if list.is_empty() {
        out.push(Item::note(format!("{}과 같습니다.", app.against.as_deref().unwrap_or("기준"))));
    }
    let f = Folders::<Change> {
        path: |c| &c.path,
        open: &|d| (!app.shut.contains(d), Act::Shut(d.into())),
        file: &|c, i| changed_file(c, Act::InAll(c.path.clone()), i),
        join: true,
        pictures,
    };
    f.draw(list, 0, 0, &mut out);
    out
}

fn changed(
    app: &App,
    list: &[Change],
    depth: usize,
    pictures: bool,
    act: &dyn Fn(&Change) -> Act,
    out: &mut Vec<Item>,
) {
    let f = Folders::<Change> {
        path: |c| &c.path,
        open: &|d| (!app.shut.contains(d), Act::Shut(d.into())),
        file: &|c, i| changed_file(c, act(c), i),
        join: true,
        pictures,
    };
    f.draw(list, 0, depth, out);
}

fn changes(app: &App, w: usize, pictures: bool) -> Vec<Item> {
    let list = match &app.cur.changes {
        Load::Ok(l) => l,
        Load::Err(e) => return vec![Item::note(e)],
        _ => return vec![Item::note("불러오는 중")],
    };
    let mut out = vec![];
    match &app.cur.id {
        Id::Commit(h) => {
            if let Some(c) =
                app.history.iter().flatten().chain(app.cur.commits.ok().into_iter().flatten()).find(|c| c.hash == *h)
            {
                let sub = format!("{}, {}, {}개 파일", short(h), ago((app.now)(), c.time), number(list.len()));
                title(&c.subject, &sub, w, bold(theme::STRONG), None, &mut out);
                out.push(Item::default());
            }
        }
        Id::Stash(h) => {
            if let Some(s) = app.refs.stash.iter().find(|s| s.hash == *h) {
                let sub = format!("{}, {}, {}개 파일", s.name, ago((app.now)(), s.time), number(list.len()));
                title(&s.subject, &sub, w, bold(theme::STRONG), None, &mut out);
                out.push(Item::default());
            }
        }
        _ => {}
    }
    if list.is_empty() {
        out.push(Item::note(if app.cur.id.live() {
            "커밋하지 않은 변경이 없습니다."
        } else {
            "바뀐 파일이 없습니다."
        }));
    }
    changed(app, list, 0, pictures, &|c| Act::Change(c.path.clone()), &mut out);
    out
}

/// 제목은 줄바꿈하고, 그 아래에 흐린 설명 한 줄을 둔다
fn title(t: &str, sub: &str, w: usize, style: Style, act: Option<&Act>, out: &mut Vec<Item>) {
    let room = w.saturating_sub(4).max(10);
    let mut line = String::new();
    let mut put = |line: &mut String| {
        let i = Item { act: act.cloned(), ..Item::default() };
        out.push(i.left("  ", Style::new()).left(std::mem::take(line), style));
    };
    for word in t.split_inclusive(' ') {
        if !line.is_empty() && width(&line) + width(word.trim_end()) > room {
            put(&mut line);
        }
        let mut word = word;
        // 한 줄보다 긴 낱말은 가운데를 자른다
        while width(&line) + width(word.trim_end()) > room {
            let n = crate::text::wraps(word, room).first().copied().unwrap_or(word.len());
            line += &word[..n];
            word = &word[n..];
            put(&mut line);
        }
        line += word;
    }
    if !line.is_empty() {
        put(&mut line);
    }
    let i = Item { act: act.cloned(), ..Item::default() };
    out.push(i.left(format!("  {sub}"), fg(theme::SOFT)));
}

fn commits(app: &App, w: usize, pictures: bool) -> Vec<Item> {
    let list = match &app.cur.commits {
        Load::Ok(l) => l,
        Load::Err(e) => return vec![Item::note(e)],
        _ => return vec![Item::note("불러오는 중")],
    };
    if list.is_empty() {
        return vec![Item::note(match &app.against {
            Some(b) => format!("{b} 이후의 커밋이 없습니다."),
            None => "기준으로 삼을 main이나 staging 브랜치가 없습니다.".into(),
        })];
    }
    let mut out = vec![];
    for c in list {
        let open = app.commit.as_ref() == Some(&c.hash);
        let n = c.files.map_or("병합".into(), |n| format!("{}개 파일", number(n)));
        let sub = format!("{}, {}, {n}", short(&c.hash), ago((app.now)(), c.time));
        let style = if open { bold(theme::STRONG) } else { fg(theme::INK) };
        title(&c.subject, &sub, w, style, Some(&Act::Commit(c.hash.clone())), &mut out);
        if open {
            match app.cur.opened.get(&c.hash) {
                Some(Load::Ok(l)) if l.is_empty() => out.push(Item::note("바뀐 파일이 없습니다.")),
                Some(Load::Ok(l)) => {
                    changed(app, l, 1, pictures, &|f| Act::InCommit(c.hash.clone(), f.path.clone()), &mut out);
                }
                Some(Load::Err(e)) => out.push(Item::note(e)),
                _ => out.push(Item::note("불러오는 중")),
            }
        }
        out.push(Item::default());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_told_in_the_largest_unit() {
        let (m, h, d) = (60, 3600, 86400);
        for (s, want) in [
            (59, "방금"),
            (m, "1분 전"),
            (h - 1, "59분 전"),
            (h, "1시간 전"),
            (d - 1, "23시간 전"),
            (3 * d, "3일 전"),
            (400 * d, "1년 전"),
            (-5, "방금"),
        ] {
            assert_eq!(ago(1_000_000_000, 1_000_000_000 - s), want, "{s}초");
        }
        assert_eq!(ago(1_000_000_000, 0), "", "모르는 시각");
    }
}
