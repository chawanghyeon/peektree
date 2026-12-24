//! 왼쪽 목록의 줄을 만든다. Git 트리, 파일 트리, 커밋 목록이 같은 모양의 줄을 쓴다.

use crate::app::{Act, App, Id, Load, Tab, short};
use crate::git::{self, Change, Kind, Ref, RefKind};
use crate::graph::{self, Leaf, Mark, What};
use crate::icons::{self, Icon};
use crate::text::{clip, number, squeeze, width};
use crate::theme::{self, bold, fg};
use ratatui::style::{Modifier, Style};
use std::collections::{HashMap, HashSet};

pub struct Seg {
    pub text: String,
    pub style: Style,
    pub act: Option<Act>,
    /// 고른 줄에서 밝아지는 이름
    pub name: bool,
    /// 이름이 아니라 문장이라 넘치면 가운데가 아니라 끝을 줄인다
    pub prose: bool,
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
    /// 옅은 띠로 묶음의 시작을 알리는 줄
    pub band: bool,
    /// 목록을 내려도 맨 위에 남는 줄
    pub pin: bool,
}

fn seg(text: impl Into<String>, style: Style) -> Seg {
    Seg { text: text.into(), style, act: None, name: false, prose: false, icon: None }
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

    fn prose(mut self, t: impl Into<String>, s: Style) -> Self {
        self.left.push(Seg { name: true, prose: true, ..seg(t, s) });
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
        Self::default().left(format!(" {}", t.into()), fg(theme::SOFT))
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
        Tab::Git => Tree { app, now: (app.now)(), out: vec![], w, pictures }.draw(),
        Tab::Files => files(app, pictures),
        Tab::All => all(app, w, pictures),
        Tab::Changes => changes(app, w, pictures),
        Tab::Commits => commits(app, w, pictures),
    }
}

struct Tree<'a> {
    app: &'a App,
    now: i64,
    out: Vec<Item>,
    w: usize,
    pictures: bool,
}

impl Tree<'_> {
    fn draw(mut self) -> Vec<Item> {
        let app = self.app;
        let wait = |n: usize| if app.refs_ready { number(n) } else { String::new() };
        let pairs: HashSet<String> = app.paired().into_iter().collect();
        let (pair, own): (Vec<&Ref>, Vec<&Ref>) = app.refs.of(RefKind::Local).partition(|r| pairs.contains(&r.name));

        if self.node(0, "git", "브랜치", "l", &wait(own.len() + pair.len())) {
            self.branches(&own);
            if !pair.is_empty() && self.node(1, "folder", "워크트리용 브랜치", "pairs", &number(pair.len())) {
                for r in pair {
                    self.branch(r, 2, &r.name);
                }
            }
        }
        let remote: Vec<&Ref> = app.refs.of(RefKind::Remote).collect();
        if self.node(0, "cloud", "원격", "r", &wait(remote.len())) {
            self.branches(&remote);
            if remote.is_empty() && app.refs_ready {
                self.out.push(Item::note("   원격 브랜치가 없습니다"));
            }
        }
        // 비어 있으면 줄을 두지 않는다
        if !app.refs.stash.is_empty() && self.node(0, "stash", "stash", "s", &wait(app.refs.stash.len())) {
            for s in &app.refs.stash {
                let i = self
                    .leaf(1, "stash", Act::Open(Id::Stash(s.hash.clone())))
                    .prose(s.subject.clone(), fg(theme::INK));
                self.out.push(when(i, self.now, s.files, s.time));
            }
        }
        let tags: Vec<&Ref> = app.refs.of(RefKind::Tag).collect();
        if !tags.is_empty() && self.node(0, "tag", "태그", "t", &wait(tags.len())) {
            for r in &tags {
                self.branch(r, 1, &r.name);
            }
        }
        if !app.refs.subs.is_empty() && self.node(0, "module", "서브모듈", "m", &wait(app.refs.subs.len())) {
            for s in &app.refs.subs {
                let sub = if s.ready { short(&s.hash) } else { "아직 받지 않음" };
                self.out.push(
                    self.leaf(1, "module", Act::Open(Id::Submodule(s.path.clone())))
                        .name(s.path.as_str(), fg(theme::INK))
                        .left(format!("  {sub}"), fg(theme::SOFT)),
                );
            }
        }
        // 펼치지 않고 오른쪽에 연다
        let mut graph = Item { band: true, ..Item::new(Act::Graph) }.left(self.gap(0) + "  ", Style::new());
        if self.pictures {
            graph = graph.icon(icons::line("graph"));
        }
        self.out.push(graph.left("커밋 그래프", bold(theme::STRONG)));
        if self.node(0, "tree", "워크트리", "w", &number(app.trees.len())) {
            for &i in &app.order {
                self.worktree(i);
            }
        }
        self.out
    }

    /// 펼치는 줄. 펼쳐져 있으면 참
    fn node(&mut self, depth: usize, icon: &str, name: &str, key: &str, n: &str) -> bool {
        let open = self.app.folds.contains(key);
        let style = if depth == 0 { bold(theme::STRONG) } else { fg(theme::STRONG) };
        let mut i = Item { band: depth == 0, ..Item::new(Act::Fold(key.into())) }
            .left(format!("{}{}", self.gap(depth), if open { "▾ " } else { "▸ " }), fg(theme::INK));
        if self.pictures {
            i = i.icon(icons::line(icon));
        }
        self.out.push(i.left(name, style).right(n, fg(theme::SOFT)));
        open
    }

    /// 화살표 앞의 빈칸. 그림이 있으면 띠와 그림이 묶음을 알려 주므로 한 단계 덜 들여쓴다
    fn gap(&self, depth: usize) -> String {
        " ".repeat(if self.pictures { depth.max(1) } else { depth + 1 })
    }

    /// 펼치지 않는 줄. 화살표 자리를 비운다
    fn leaf(&self, depth: usize, icon: &str, act: Act) -> Item {
        let i = Item::new(act).left(self.gap(depth) + "  ", Style::new());
        if self.pictures { i.icon(icons::line(icon)) } else { i }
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
                if self.node(1, "folder", k, &key, &number(l.len())) {
                    for r in l {
                        self.branch(r, 2, &r.name[k.len() + 1..]);
                    }
                }
            }
        }
    }

    fn branch(&mut self, r: &Ref, depth: usize, name: &str) {
        let main = self.app.trees.iter().find(|t| t.main).and_then(|t| t.branch.as_ref());
        let here = r.kind == RefKind::Local && main == Some(&r.name);
        let icon = match r.kind {
            RefKind::Local if here => "branch-main",
            RefKind::Local => "branch",
            RefKind::Remote => "branch-remote",
            RefKind::Tag => "tag",
        };
        let mut i = self.leaf(depth, icon, Act::Open(Id::Ref(r.kind, r.name.clone())));
        // 그림이 있으면 메인 폴더에 꺼낸 브랜치를 그림의 색으로 알린다
        if here && !self.pictures {
            i.left[0].text = self.gap(depth) + "● ";
        }
        i = i.name(name, fg(theme::INK));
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
        self.out.push(i);
    }

    fn worktree(&mut self, i: usize) {
        let t = &self.app.trees[i];
        let mut o = self.leaf(1, "folder", Act::Open(Id::Tree(t.path.clone())));
        // 긴 이름이 뒤에 붙는 점을 밀어내지 않게 줄여 둔다
        let used: usize = o.left.iter().map(|s| width(&s.text)).sum();
        o = o.name(squeeze(&t.name, self.w.saturating_sub(used + 3)), fg(theme::INK));
        (o.pin, o.fresh) = (t.main, self.app.fresh.contains_key(&t.path));
        if let Some(s) = &t.status {
            if let Some(e) = &s.error {
                o = o.left(format!("  {e}"), fg(theme::SOFT));
            } else if !s.files.is_empty() {
                o = o.left(" •", fg(theme::MODIFIED));
            }
        }
        self.out.push(o);
    }
}

fn when(i: Item, now: i64, files: usize, t: i64) -> Item {
    let i = if files > 0 { i.right(format!("{}개", number(files)), fg(theme::MODIFIED)) } else { i };
    i.right(format!(" {}", ago(now, t)), fg(theme::SOFT))
}

/// 커밋 그래프의 줄들. 아직 읽지 않았으면 없다
pub fn graph(app: &App, w: usize) -> Option<Vec<Item>> {
    let log = app.history.as_ref()?;
    let (now, mut out) = ((app.now)(), vec![]);
    let pairs: HashSet<String> = app.paired().into_iter().collect();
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
    let max = (w * 2 / 5).max(8);
    let wide = lines.iter().map(|l| l.cells.len()).max().unwrap_or(0).min(max);
    for l in lines {
        let mut i = Item { left: vec![seg(" ", Style::new())], ..Item::default() };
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
                    let time = t.status.as_ref().map_or(0, |s| s.time());
                    let name = if t.main { "메인 폴더" } else { &t.name };
                    when(i.name(name, fg(theme::INK)), now, 0, time)
                }
                On::Stash(s) => {
                    i.act = Some(Act::Open(Id::Stash(s.hash.clone())));
                    when(i.prose(s.subject.clone(), fg(theme::INK)), now, s.files, s.time)
                }
            },
            What::Commit(n) => {
                let c = &log[n];
                i.act = Some(Act::Open(Id::Commit(c.hash.clone())));
                for r in tips.get(c.hash.as_str()).into_iter().flatten() {
                    let color = if r.kind == RefKind::Remote { theme::REMOTE } else { theme::POINTER };
                    i = i.left(format!("{} ", clip(&r.name, 26)), fg(color));
                }
                when(i.prose(c.subject.clone(), fg(theme::SOFT)), now, 0, c.time)
            }
        };
        out.push(i);
    }
    Some(out)
}

/// 파일 트리를 만드는 방법
struct Folders<'a, T> {
    path: fn(&T) -> &str,
    /// 펼쳐진 폴더인지와 누르면 할 일
    open: &'a dyn Fn(&str) -> (bool, Act),
    file: &'a dyn Fn(&T, Item) -> Item,
    /// 그림으로 종류를 알린다. 아니면 이모지로 알린다
    pictures: bool,
}

impl<T> Folders<'_, T> {
    fn mark(&self, i: Item, icon: Icon) -> Item {
        if self.pictures { i.icon(icon) } else { i.left(format!("{} ", icon.emoji()), Style::new()) }
    }

    /// `list`는 폴더를 앞에 두고 정렬되어 있어야 한다. `at`은 이미 그린 경로의 길이다
    fn draw(&self, list: &[T], at: usize, depth: usize, out: &mut Vec<Item>) {
        let mut i = 0;
        while i < list.len() {
            let p = (self.path)(&list[i]);
            let Some(n) = p[at..].find('/') else {
                let base = Item { guides: depth, ..Item::default() };
                let (gap, icon) = (" ".repeat(depth + 1), icons::file(p));
                let base = self.mark(base.left(gap + "  ", Style::new()), icon);
                out.push((self.file)(&list[i], base));
                i += 1;
                continue;
            };
            let mut end = at + n;
            let len = list[i..].partition_point(|x| (self.path)(x).starts_with(&p[..=end]));
            let inner = &list[i..i + len];
            // 파일 없이 이어지는 폴더는 한 줄로 합친다
            let last = (self.path)(&inner[len - 1]);
            while let Some(n) = p[end + 1..].find('/') {
                if !last.starts_with(&p[..=end + 1 + n]) {
                    break;
                }
                end += 1 + n;
            }
            let (open, act) = (self.open)(&p[..end]);
            let mut o = Item::new(act)
                .left(format!("{}{}", " ".repeat(depth + 1), if open { "▾ " } else { "▸ " }), fg(theme::INK));
            o = self.mark(o, icons::folder(&p[..end], open)).name(&p[at..end], fg(theme::INK));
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
    i.right = vec![];
    i = mark(i, c.kind);
    i.right.extend(count(c));
    i
}

/// 고친 것과 더한 것은 이름의 색으로 알 수 있어, 나머지만 글자로 알린다
fn mark(i: Item, k: Kind) -> Item {
    match k {
        Kind::Added | Kind::Modified => i,
        Kind::Deleted | Kind::Renamed => i.right(format!(" {}", letter(k)), kind_style(Some(k))),
    }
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
    let f = Folders::<&str> {
        path: |p| p,
        open: &|d| (app.dirs.contains(d), Act::Dir(d.into())),
        file: &|p, mut i| {
            let k = kinds.get(p).copied();
            i.act = Some(Act::File(p.to_string()));
            i = i.name(base(p), kind_style(k));
            match k {
                Some(k) => mark(i, k),
                None => i,
            }
        },
        pictures,
    };
    f.draw(&list.iter().collect::<Vec<_>>(), 0, 0, &mut out);
    out
}

fn all(app: &App, w: usize, pictures: bool) -> Vec<Item> {
    // 어느 브랜치에서 갈라진 뒤의 변경인지
    let mut head = Item { pin: true, ..Item::default() };
    let pick = |t: &str, on: bool, act: Act| {
        let style = if on { fg(theme::STRONG).bg(theme::ON) } else { fg(theme::SOFT) };
        Seg { act: Some(act), ..seg(format!(" {t} "), style) }
    };
    let bases = app.bases();
    for b in &bases {
        head.left.push(pick(b, app.against.as_ref() == Some(b), Act::Base(b.clone())));
    }
    // 나머지 브랜치는 한 칸에서 고른다. 오른쪽 끝 한 칸과 이름 둘레의 ` ▾ `를 뺀 만큼 이름을 보인다
    let used: usize = head.left.iter().map(|s| width(&s.text)).sum();
    let room = w.saturating_sub(used + 5);
    let other = app.against.as_ref().filter(|a| !bases.contains(a));
    let name = match other {
        Some(a) => squeeze(a, room),
        None if width("다른 브랜치") <= room => "다른 브랜치".into(),
        None => "다른".into(),
    };
    head.left.push(pick(&format!("{name} ▾"), other.is_some(), Act::Others));
    let mut out = vec![head];
    let list = match &app.cur.all {
        Load::Ok(l) => l,
        Load::Err(e) => {
            out.push(Item::note(e));
            return out;
        }
        _ => {
            out.push(Item::note("불러오는 중"));
            return out;
        }
    };
    let (a, d) = list.iter().filter_map(|c| c.lines).fold((0, 0), |s, l| (s.0 + l.0 as usize, s.1 + l.1 as usize));
    out.push(
        Item { pin: true, ..Item::default() }
            .left(format!(" {}개 파일", number(list.len())), fg(theme::SOFT))
            .left(format!(" +{}", number(a)), fg(theme::ADDED))
            .left(format!(" -{}", number(d)), fg(theme::DELETED)),
    );
    if list.is_empty() {
        out.push(Item::note(format!("{}과 같습니다.", app.against.as_deref().unwrap_or("기준"))));
    }
    let f = Folders::<Change> {
        path: |c| &c.path,
        open: &|d| (!app.shut.contains(d), Act::Shut(d.into())),
        file: &|c, i| changed_file(c, Act::InAll(c.path.clone()), i),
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
            }
        }
        Id::Stash(h) => {
            if let Some(s) = app.refs.stash.iter().find(|s| s.hash == *h) {
                let sub = format!("{}, {}, {}개 파일", s.name, ago((app.now)(), s.time), number(list.len()));
                title(&s.subject, &sub, w, bold(theme::STRONG), None, &mut out);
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
    let room = w.saturating_sub(3).max(10);
    let mut line = String::new();
    let mut put = |line: &mut String| {
        let i = Item { act: act.cloned(), ..Item::default() };
        out.push(i.left(" ", Style::new()).left(std::mem::take(line), style));
    };
    for word in t.split_inclusive(' ') {
        if !line.is_empty() && width(&line) + width(word.trim_end()) > room {
            put(&mut line);
        }
        let mut word = word;
        // 한 줄보다 긴 낱말은 가운데를 자른다
        while width(&line) + width(word.trim_end()) > room {
            let n = crate::text::fit(word, room);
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
    out.push(i.left(format!(" {sub}"), fg(theme::SOFT)));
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
            None => "기준인 main, staging이 없습니다.".into(),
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
