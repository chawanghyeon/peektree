//! 앱의 상태와 동작. 읽는 일은 뒤에서 하고, 끝나면 그 결과를 받아 상태를 바꾼다.

use crate::clip;
use crate::diff::{Doc, Line, NONE};
use crate::edit::Go;
use crate::git::{self, Branch, Change, Commit, Kind, Paths, RefKind, Refs, Repo, Res, Side, Status, Worktree};
use crate::lsp::{self, Lsp, Place};
use crate::pool::Pool;
use crate::search;
use crate::store::{self, Files, Store};
use crate::syntax;
use crate::text::{self, Text};
use crate::view::{Anchor, End, Load as Want, Mode, Shape, View};
use crate::watch::{Dirty, How, Watch};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

type Then = Box<dyn FnOnce(&mut App) + Send>;
type FindTy = fn(&Path, &Path) -> Option<PathBuf>;

pub enum Msg {
    Input(crossterm::event::Event),
    Dirty(Dirty),
    Done(Then),
}

/// 왼쪽에서 고른 것
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    Tree(PathBuf),
    Ref(RefKind, String),
    Stash(String),
    Commit(String),
    Submodule(String),
}

impl Id {
    /// 폴더에 꺼내 놓은 지금 파일이 있는지
    pub fn live(&self) -> bool {
        matches!(self, Id::Tree(_) | Id::Submodule(_))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tab {
    Git,
    Files,
    All,
    Changes,
    Commits,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Load<T> {
    #[default]
    No,
    Wait,
    Ok(T),
    Err(String),
}

impl<T> Load<T> {
    pub fn ok(&self) -> Option<&T> {
        if let Load::Ok(t) = self { Some(t) } else { None }
    }

    fn from(r: Res<T>) -> Self {
        r.map_or_else(Load::Err, Load::Ok)
    }

    /// 이미 읽은 것이 있으면 새로 읽는 동안에도 보여 준다
    fn wait(&mut self) {
        if !matches!(self, Load::Ok(_)) {
            *self = Load::Wait;
        }
    }
}

/// 지금 보는 워크트리, 브랜치, stash, 커밋
pub struct Target {
    pub id: Id,
    pub name: String,
    pub dir: PathBuf,
    /// 폴더에 꺼내지 않은 브랜치, stash, 커밋의 해시
    pub rev: Option<String>,
    pub head: String,
    store: Arc<Store>,
    /// 서브모듈은 자기 브랜치들을 따로 가진다
    refs: Option<Refs>,
    pub files: Load<Arc<Paths>>,
    /// 커밋하지 않은 변경, stash에 넣은 변경, 커밋의 변경
    pub changes: Load<Vec<Change>>,
    pub commits: Load<Vec<Commit>>,
    pub all: Load<Vec<Change>>,
    /// `all`을 읽은 기준
    all_of: Option<String>,
    /// 전체 diff를 보지 않는 동안 바뀌어서, 다시 볼 때 새로 읽어야 하는지
    all_old: bool,
    pub opened: HashMap<String, Load<Vec<Change>>>,
}

/// 커밋 그래프에서 보고 있는 자리
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Graph {
    pub top: usize,
    /// 키로 고른 줄
    pub pick: Option<usize>,
}

/// 뒤로 갈 때 돌아올 자리
#[derive(Clone, Debug, PartialEq)]
struct Spot {
    id: Id,
    tab: Tab,
    mode: Option<Mode>,
    graph: Option<Graph>,
    at: Option<Anchor>,
    hit: Option<u32>,
    mark: Option<Line>,
    against: Option<String>,
    commit: Option<String>,
    tops: HashMap<Tab, usize>,
    folds: HashSet<String>,
    dirs: HashSet<String>,
    shut: HashSet<String>,
}

pub struct Find {
    pub query: String,
    files: Arc<Paths>,
    pub kinds: HashMap<String, Kind>,
    pub hits: Vec<String>,
    pub pick: usize,
    pub top: usize,
    pub total: usize,
    pub wait: bool,
}

/// 전체 diff와 비교할 다른 브랜치 고르기
pub struct Others {
    pub query: String,
    /// 창을 연 때의 브랜치들. 고르는 사이 순서가 바뀌지 않게 한다
    pub all: Vec<Branch>,
    /// 친 글자가 든 브랜치. `all`의 번호
    pub hits: Vec<usize>,
    pub pick: usize,
    pub top: usize,
}

/// 연 파일에서 글자 찾기
pub struct Here {
    pub query: String,
    /// 맞은 곳들의 위치
    pub hits: Vec<usize>,
    pub pick: usize,
    /// 찾기 시작한 자리
    from: Spot,
    /// 그때 접힌 줄을 펼쳐 보이고 있었는지와 커서
    unfolded: bool,
    seat: Option<(usize, usize)>,
}

/// 보고 있는 워크트리나 지난 시점의 모든 파일에서 글자 찾기
pub struct Grep {
    pub query: String,
    /// 찾는 곳의 이름
    pub name: String,
    /// 워크트리에서 지난 커밋의 파일을 보고 있었으면 그 커밋
    commit: Option<String>,
    pub list: Uses,
    /// 너무 많아 다 찾지 않았는지
    pub more: bool,
    /// 아직 찾는 중인지
    pub wait: bool,
    pub error: Option<String>,
}

/// 클립보드에 넣는 방법. 터미널에 맡겨야 하면 보낼 글자를 답한다
pub type Copy = dyn Fn(&str) -> Res<Option<String>> + Send + Sync;

pub enum UseRow {
    File(String, usize),
    /// `place`의 칸은 `text`에서 센다
    Line {
        place: Place,
        text: String,
    },
}

#[derive(Default)]
pub struct Uses {
    pub word: String,
    pub rows: Vec<UseRow>,
    pub count: usize,
    pub files: usize,
    pub pick: usize,
    pub top: usize,
    pub at: (u16, u16),
}

impl Uses {
    /// 고른 줄을 옮긴다. 파일 이름은 건너뛴다
    pub fn step(&mut self, by: i64) {
        let step = by.signum();
        let mut i = self.pick as i64;
        for _ in 0..by.abs() {
            let mut n = i + step;
            while matches!(self.rows.get(n as usize), Some(UseRow::File(..))) {
                n += step;
            }
            if n < 0 || n as usize >= self.rows.len() {
                break;
            }
            i = n;
        }
        self.pick = i as usize;
    }
}

pub struct Tip {
    pub text: String,
    /// 누른 자리. 없으면 맨 아래
    pub at: Option<(u16, u16)>,
    pub until: Instant,
}

/// 왼쪽 목록에서 한 줄을 누르면 하는 일
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Git 트리의 항목이나 접힌 커밋을 펼치고 접는다
    Fold(String),
    /// 코드 칸에 커밋 그래프를 연다
    Graph,
    Open(Id),
    /// 전체 파일의 폴더. 처음에는 접혀 있다
    Dir(String),
    /// 바뀐 파일의 폴더. 처음에는 펼쳐져 있다
    Shut(String),
    File(String),
    Change(String),
    InAll(String),
    Commit(String),
    InCommit(String, String),
    Base(String),
    /// 늘 보이는 것 말고 다른 기준을 고르는 창을 연다
    Others,
}

/// 화면에서 누를 수 있는 곳
#[derive(Clone, Debug, PartialEq)]
pub enum Hot {
    Tab(Tab),
    Find,
    Back,
    Act(Act),
    Hit(usize),
    Other(usize),
    Use(usize),
    Bar,
}

/// 정의를 물은 결과
enum Found {
    Jump(Place),
    Uses { rows: Vec<UseRow>, count: usize, files: usize },
    Missing,
}

#[derive(Default)]
struct Wake {
    due: Option<Instant>,
    running: bool,
    /// 읽는 데 오래 걸리는 저장소는 더 띄엄띄엄 읽는다
    rest: Duration,
}

pub struct App {
    pub repo: Repo,
    tx: Sender<Msg>,
    pool: Pool,
    /// 뒤에서 하고 있는 일의 수
    pub pending: usize,
    store: Arc<Store>,
    watch: Option<Arc<Mutex<Watch>>>,
    poll: bool,
    wakes: HashMap<Dirty, Wake>,
    pub trees: Vec<Worktree>,
    /// 화면에 놓는 순서. `trees`의 번호
    pub order: Vec<usize>,
    pub refs: Refs,
    pub refs_ready: bool,
    pub ahead: HashMap<String, (u32, u32)>,
    ahead_of: Option<(Vec<String>, Vec<String>)>,
    pub history: Option<Vec<Commit>>,
    history_of: Vec<String>,
    /// 전체 diff와 커밋의 기준 브랜치
    pub against: Option<String>,
    pub cur: Target,
    /// stash나 커밋을 보는 동안에도 파일 찾기는 이 폴더에서 한다
    last: Id,
    pub tab: Tab,
    /// 메뉴마다 목록을 어디까지 내렸는지
    pub tops: HashMap<Tab, usize>,
    pub cursor: Option<usize>,
    /// Git 트리에서 펼친 항목
    pub folds: HashSet<String>,
    pub dirs: HashSet<String>,
    pub shut: HashSet<String>,
    pub commit: Option<String>,
    pub view: Option<View>,
    /// 코드 대신 커밋 그래프를 보고 있으면 그 자리. 이때 `view`는 없다
    pub graph: Option<Graph>,
    back: Vec<Spot>,
    pub find: Option<Find>,
    pub others: Option<Others>,
    pub uses: Option<Uses>,
    pub here: Option<Here>,
    pub grep: Option<Grep>,
    /// 전체 찾기의 차례. 늘어나면 앞의 찾기는 멈춘다
    turn: Arc<AtomicU64>,
    pub tip: Option<Tip>,
    pub copy: Arc<Copy>,
    /// 다음에 그릴 때 터미널에 그대로 보낼 글자
    pub print: String,
    /// 방금 바뀐 워크트리
    pub fresh: HashMap<PathBuf, Instant>,
    lsp: Arc<Mutex<Option<Lsp>>>,
    /// 목록을 다시 그려야 하는지. 그리는 쪽이 끈다
    pub stale: bool,
    /// 아무 일이 없어도 이만큼 지나면 깨어나 “3분 전” 같은 글자를 고친다
    pub idle: Duration,
    /// 이 자리의 줄이 화면에 들어오게 목록을 옮긴다
    pub reveal: bool,
    pub shape: Shape,
    /// 목록 위에서 마우스가 마지막으로 움직인 때
    pub hover: Option<Instant>,
    pub quit: bool,
    /// 여기서 저장한 파일과 그때의 상태. 밖에서 고친 것과 가려 낸다
    saved: Vec<(PathBuf, String, Side)>,
    seq: u64,
    pub now: fn() -> i64,
    /// ty를 찾는 방법
    pub find_ty: FindTy,
}

fn clock() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    /// `at`이 들어 있는 저장소를 연다
    /// `how`는 변경을 알아채는 방법을 정한다. 없으면 저절로 다시 읽지 않는다
    pub fn open(at: &Path, tx: Sender<Msg>, how: Option<fn(&Path) -> How>) -> Res<Self> {
        let at = git::canon(at);
        let repo = git::open(&at)?;
        let store = Store::new(&repo.dir);
        let trees = git::worktrees(&at)?;
        // 실행한 폴더가 들어 있는 워크트리를 먼저 연다
        let first = trees
            .iter()
            .filter(|w| !w.bare && at.starts_with(git::canon(&w.path)))
            .max_by_key(|w| w.path.as_os_str().len())
            .or_else(|| trees.iter().find(|w| !w.bare))
            .ok_or("이 저장소에는 볼 수 있는 폴더가 없습니다")?;
        let id = Id::Tree(first.path.clone());
        let watch = how.map(|how| {
            let tx = tx.clone();
            // 앱이 끝난 뒤의 알림은 버린다
            Watch::new(&repo.common, how(&repo.common), move |d| drop(tx.send(Msg::Dirty(d))))
        });
        let cur = Target::new(id.clone(), first.name.clone(), first.path.clone(), None, first.head.clone(), &store);
        let mut app = App {
            poll: watch.as_ref().is_some_and(|w| w.poll),
            watch: watch.map(|w| Arc::new(Mutex::new(w))),
            store,
            repo,
            tx,
            pool: Pool::default(),
            pending: 0,
            wakes: HashMap::new(),
            trees: vec![],
            order: vec![],
            refs: Refs::default(),
            refs_ready: false,
            ahead: HashMap::new(),
            ahead_of: None,
            history: None,
            history_of: vec![],
            against: None,
            cur,
            last: id,
            tab: Tab::Git,
            tops: HashMap::new(),
            cursor: None,
            folds: ["l", "w"].map(String::from).into(),
            dirs: HashSet::new(),
            shut: HashSet::new(),
            commit: None,
            view: None,
            graph: None,
            back: vec![],
            find: None,
            others: None,
            uses: None,
            here: None,
            grep: None,
            turn: Arc::default(),
            tip: None,
            copy: Arc::new(clip::copy),
            print: String::new(),
            fresh: HashMap::new(),
            lsp: Arc::default(),
            stale: true,
            idle: Duration::from_secs(20),
            reveal: false,
            shape: Shape { width: 100, height: 40 },
            hover: None,
            quit: false,
            saved: vec![],
            seq: 0,
            now: clock,
            find_ty: lsp::find_ty,
        };
        app.set_trees(trees);
        app.load_refs();
        app.load();
        if app.poll {
            app.wake(Dirty::Repo, Duration::from_secs(5));
        }
        Ok(app)
    }

    /// 뒤에서 읽고 나서 결과를 반영한다
    fn job<R: Send + 'static>(
        &mut self,
        fast: bool,
        work: impl FnOnce() -> R + Send + 'static,
        then: impl FnOnce(&mut App, R) + Send + 'static,
    ) {
        self.pending += 1;
        let tx = self.tx.clone();
        self.pool.run(fast, move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
            let done: Then = Box::new(move |app| {
                app.pending -= 1;
                match r {
                    Ok(r) => then(app, r),
                    Err(_) => app.say("읽는 중에 오류가 나서 일부를 보여 주지 못합니다"),
                }
            });
            // 앱이 끝났으면 받을 곳이 없다
            let _ = tx.send(Msg::Done(done));
        });
    }

    pub fn say(&mut self, t: impl Into<String>) {
        self.tip_at(t, None);
    }

    fn tip_at(&mut self, t: impl Into<String>, at: Option<(u16, u16)>) {
        self.tip = Some(Tip { text: t.into(), at, until: Instant::now() + Duration::from_millis(3500) });
    }

    // 다시 읽기

    pub fn dirty(&mut self, d: Dirty) {
        let rest = self.wakes.get(&d).map_or(Duration::ZERO, |w| w.rest);
        self.wake(d, Duration::from_millis(150).max(rest));
    }

    fn wake(&mut self, d: Dirty, after: Duration) {
        let w = self.wakes.entry(d).or_default();
        w.due.get_or_insert(Instant::now() + after);
    }

    /// 때가 된 일을 하고, 다음에 깨어날 때까지의 시간을 답한다
    pub fn tick(&mut self) -> Duration {
        let now = Instant::now();
        let ready: Vec<Dirty> = self
            .wakes
            .iter()
            .filter(|(_, w)| !w.running && w.due.is_some_and(|d| d <= now))
            .map(|(d, _)| d.clone())
            .collect();
        for d in ready {
            self.refresh(d);
        }
        if self.tip.as_ref().is_some_and(|t| t.until <= now) {
            self.tip = None;
            self.stale = true;
        }
        let n = self.fresh.len();
        self.fresh.retain(|_, t| *t > now);
        if self.fresh.len() != n {
            self.stale = true;
        }
        if self.hover.is_some_and(|t| now >= t + CALM) {
            self.hover = None;
            self.sort();
        }
        let next = self
            .wakes
            .values()
            .filter(|w| !w.running)
            .filter_map(|w| w.due)
            .chain(self.tip.as_ref().map(|t| t.until))
            .chain(self.fresh.values().copied())
            .chain(self.hover.map(|t| t + CALM))
            .min();
        next.map_or(self.idle, |t| t.saturating_duration_since(now).min(self.idle))
    }

    fn refresh(&mut self, d: Dirty) {
        let w = self.wakes.entry(d.clone()).or_default();
        (w.due, w.running) = (None, true);
        let start = Instant::now();
        let watch = self.watch.clone();
        let took = move || {
            if let Some(w) = &watch {
                lock(w).taken(&d);
            }
            d
        };
        let done = move |app: &mut App, d: Dirty| {
            let poll = app.poll.then(|| match &d {
                Dirty::Repo => Duration::from_secs(5),
                Dirty::Tree(p) if app.cur.dir == *p => Duration::from_secs(2),
                Dirty::Tree(_) => Duration::from_secs(20),
            });
            let w = app.wakes.entry(d.clone()).or_default();
            w.running = false;
            w.rest = (start.elapsed() * 5).clamp(Duration::from_millis(150), Duration::from_secs(5));
            if let Some(t) = poll {
                app.wake(d, t);
            }
        };
        match took() {
            d @ Dirty::Repo => {
                let dir = self.repo.dir.clone();
                self.job(
                    false,
                    move || (git::worktrees(&dir), d),
                    move |app, (r, d)| {
                        if let Ok(l) = r {
                            app.set_trees(l);
                        }
                        app.load_refs();
                        done(app, d);
                    },
                );
            }
            Dirty::Tree(p) => {
                let Some(t) = self.trees.iter_mut().find(|t| t.path == p) else {
                    self.wakes.remove(&Dirty::Tree(p));
                    return;
                };
                let head = t.head.clone();
                // 처음이거나 커밋을 옮겼으면 새로 생긴 폴더를 살핀다
                let watch = self.watch.clone().filter(|_| t.watched.as_ref() != Some(&head));
                if watch.is_some() {
                    t.watched = Some(head.clone());
                }
                self.job(
                    false,
                    move || {
                        let watched = watch.map_or(Some(false), |w| Watch::tree(&w, &p));
                        (git::summary(&p, &head), p, watched)
                    },
                    move |app, (s, p, watched)| {
                        app.set_status(&p, s);
                        if let Some(t) = app.trees.iter_mut().find(|t| t.path == p && watched.is_none()) {
                            t.watched = None;
                        }
                        done(app, Dirty::Tree(p));
                        app.watched(watched == Some(true));
                    },
                );
            }
        }
    }

    fn set_trees(&mut self, mut list: Vec<Worktree>) {
        list.retain(|t| !t.bare);
        let mut old: HashMap<PathBuf, Worktree> = self.trees.drain(..).map(|t| (t.path.clone(), t)).collect();
        let first = old.is_empty();
        let had = matches!(&self.cur.id, Id::Tree(p) if old.contains_key(p));
        let paths: Vec<PathBuf> = list.iter().map(|t| t.path.clone()).collect();
        let same = !first && old.len() == list.len() && paths.iter().all(|p| old.contains_key(p));
        let mut read = vec![];
        for t in &mut list {
            let o = old.remove(&t.path);
            let moved = o.as_ref().is_none_or(|o| o.head != t.head);
            (t.status, t.watched) = o.map_or((None, None), |o| (o.status, o.watched));
            if moved {
                read.push(t.path.clone());
            }
            if moved && !first && t.status.is_none() {
                self.fresh.insert(t.path.clone(), Instant::now() + FLASH);
            }
        }
        self.trees = list;
        self.sort();
        for p in read {
            self.wake(Dirty::Tree(p), Duration::ZERO);
        }
        if !same && let Some(w) = self.watch.clone() {
            self.job(
                false,
                move || {
                    let mut w = lock(&w);
                    w.roots(&paths);
                    w.poll
                },
                |app, poll| app.watched(poll),
            );
        }
        if let Id::Tree(p) = &self.cur.id {
            match self.trees.iter().find(|t| t.path == *p) {
                Some(t) if t.head != self.cur.head => {
                    self.cur.head = t.head.clone();
                    self.load();
                    // 다른 커밋으로 옮기면 상태에 나오지 않는 파일도 바뀌므로 ty를 새로 켠다.
                    // 답을 기다리는 일이 잠그고 있을 수 있어 자리째 바꾼다
                    self.lsp = Arc::default();
                }
                Some(t) => self.cur.name.clone_from(&t.name),
                None if had => self.say("보고 있던 워크트리 폴더가 지워졌습니다"),
                None => {}
            }
        }
        if self.graph.is_some() {
            self.load_history();
        }
        self.stale = true;
    }

    /// 살피기 시작한 결과. 알림을 받지 못하면 시간마다 다시 읽는다
    pub fn watched(&mut self, poll: bool) {
        if poll && !self.poll {
            self.poll = true;
            self.say("이 폴더에서는 변경 알림을 받지 못해 몇 초마다 다시 읽습니다");
            self.wake(Dirty::Repo, Duration::from_secs(5));
            // 이미 읽은 워크트리는 알림이 와야 다시 읽으므로 여기서 이어 준다
            for p in self.trees.iter().map(|t| t.path.clone()).collect::<Vec<_>>() {
                self.wake(Dirty::Tree(p), Duration::from_secs(2));
            }
        }
    }

    /// 리눅스에서 파일이 들어 있는 폴더를 살핀다
    fn watch_files(&mut self, dir: PathBuf, files: Arc<Paths>) {
        let Some(w) = self.watch.clone().filter(|w| lock(w).by_folder()) else { return };
        self.job(
            false,
            move || lock(&w).files(&dir, files.iter()).then_some(dir),
            |app, new| {
                // 폴더를 살피기 시작하기 전에 생긴 파일을 놓치지 않는다
                let Some(d) = new else { return };
                if let Some(t) =
                    app.trees.iter().filter(|t| d.starts_with(&t.path)).max_by_key(|t| t.path.as_os_str().len())
                {
                    app.dirty(Dirty::Tree(t.path.clone()));
                }
            },
        );
    }

    fn set_status(&mut self, p: &Path, s: Status) {
        self.watch_files(p.to_path_buf(), Arc::new(s.files.iter().map(|c| c.path.as_str()).collect()));
        self.saved.retain(|(d, path, side)| d != p || git::disk(d, path) == *side);
        let own: HashSet<&str> = self.saved.iter().filter(|x| x.0 == p).map(|x| x.1.as_str()).collect();
        let Some(t) = self.trees.iter_mut().find(|t| t.path == p) else { return };
        let sub = matches!(self.cur.id, Id::Submodule(_)) && self.cur.dir.starts_with(p);
        let mine = self.cur.id == Id::Tree(p.into());
        if t.status.as_ref() == Some(&s) {
            if sub {
                self.reload_submodule();
            } else if mine {
                self.sync();
            }
            return;
        }
        let old = t.status.as_ref().filter(|_| s.error.is_none());
        let changed = old.is_some_and(|o| o.files != s.files);
        // 있던 파일의 내용만 바뀌면 파일 목록은 그대로다
        let names = |s: &Status| s.files.iter().map(|c| (c.path.clone(), c.old.clone(), c.kind)).collect::<Vec<_>>();
        let listed = old.is_none_or(|o| o.gone != s.gone || names(o) != names(&s));
        let others =
            |s: &'_ Status| s.files.iter().filter(|c| !own.contains(c.path.as_str())).cloned().collect::<Vec<_>>();
        let news = old.is_some_and(|o| others(o) != others(&s));
        if news {
            self.fresh.insert(p.into(), Instant::now() + FLASH);
        }
        let before = t.status.replace(s.clone());
        self.sort();
        self.stale = true;
        if sub {
            return self.reload_submodule();
        }
        if !mine {
            return;
        }
        self.tell_ty(before.map(|b| b.files).unwrap_or_default(), &s.files);
        self.put_status(s);
        if listed {
            self.load_files();
        }
        if changed {
            self.renew_all();
        }
    }

    /// 서브모듈은 바깥 저장소의 상태에 무엇이 바뀌었는지 나오지 않으므로 통째로 다시 읽는다
    fn reload_submodule(&mut self) {
        self.fetch(
            |d| (git::line(d, &["rev-parse", "HEAD"]), git::refs(d)),
            |app, (head, refs)| {
                if let (Ok(h), Ok(r)) = (head, refs) {
                    (app.cur.head, app.cur.refs) = (h, Some(r));
                    if app.keep_base() {
                        app.load_ahead();
                    }
                    app.load();
                }
            },
        );
    }

    /// 상태가 달라진 파일을 ty에 알린다
    fn tell_ty(&mut self, old: Vec<Change>, new: &[Change]) {
        let key = |c: &Change| (c.path.clone(), c.b.clone());
        let (a, b): (HashSet<_>, HashSet<_>) = (old.iter().map(key).collect(), new.iter().map(key).collect());
        let dir = self.cur.dir.clone();
        let paths: Vec<PathBuf> = a.symmetric_difference(&b).map(|(p, _)| dir.join(p)).collect();
        if paths.is_empty() {
            return;
        }
        let slot = self.lsp.clone();
        self.job(
            false,
            move || {
                if let Some(l) = lock(&slot).as_ref().filter(|l| l.root == dir) {
                    // ty가 멈췄으면 다음에 물을 때 새로 켠다
                    let _ = l.changed(&paths);
                }
            },
            |_, ()| {},
        );
    }

    /// 워크트리의 변경이나, 읽지 못한 이유를 넣는다
    fn put_status(&mut self, s: Status) {
        let Some(e) = s.error else { return self.set_changes(s.files) };
        self.cur.changes = Load::Err(e);
        self.stale = true;
        self.sync();
    }

    /// 새 변경 목록을 넣는다. 그대로인 파일의 줄 수는 이어서 쓴다
    fn set_changes(&mut self, mut list: Vec<Change>) {
        if let Load::Ok(old) = &self.cur.changes {
            let old: HashMap<&str, &Change> = old.iter().map(|c| (c.path.as_str(), c)).collect();
            for c in &mut list {
                if let Some(o) = old.get(c.path.as_str()).filter(|o| o.b == c.b && o.a == c.a) {
                    c.lines = o.lines;
                }
            }
        }
        let count = list.iter().any(|c| c.lines.is_none());
        self.cur.changes = Load::Ok(list.clone());
        self.stale = true;
        self.sync();
        if count && self.cur.id.live() {
            let (dir, head, id) = (self.cur.dir.clone(), self.cur.head.clone(), self.cur.id.clone());
            self.job(
                true,
                move || {
                    git::count(&dir, &head, &mut list);
                    list
                },
                move |app, list| {
                    if app.cur.id != id {
                        return;
                    }
                    let Load::Ok(now) = &mut app.cur.changes else { return };
                    let new: HashMap<&str, &Change> = list.iter().map(|c| (c.path.as_str(), c)).collect();
                    for c in now {
                        if let Some(n) = new.get(c.path.as_str()).filter(|n| n.b == c.b) {
                            c.lines = n.lines;
                        }
                    }
                    app.stale = true;
                    app.sync();
                },
            );
        }
    }

    /// 메인 폴더를 맨 위에, 나머지는 최근에 고친 순서로 놓는다
    fn sort(&mut self) {
        // 누르려는 줄이 마우스 아래에서 옮겨 가지 않게 한다
        if self.hover.is_some() && self.order.len() == self.trees.len() {
            return;
        }
        let key = |i: usize| {
            let t = &self.trees[i];
            (!t.main, std::cmp::Reverse(t.status.as_ref().map_or(0, |s| s.nanos)))
        };
        let mut o: Vec<usize> = (0..self.trees.len()).collect();
        o.sort_by_key(|&i| key(i));
        if o != self.order {
            self.order = o;
            self.stale = true;
        }
    }

    fn load_refs(&mut self) {
        let dir = self.repo.dir.clone();
        self.job(
            false,
            move || git::refs(&dir),
            |app, r| {
                let Ok(r) = r else { return };
                if app.refs_ready && app.refs == r {
                    return;
                }
                let tips = app.tips();
                let old = std::mem::replace(&mut app.refs, r);
                let moved = app.keep_base() || app.tips() != tips;
                app.stale = true;
                if !app.refs_ready || moved {
                    app.refs_ready = true;
                    app.load_base();
                }
                app.follow_ref(&old);
                app.load_ahead();
                if app.graph.is_some() {
                    app.load_history();
                }
            },
        );
    }

    /// 보고 있는 브랜치에 커밋이 더해지면 따라간다
    fn follow_ref(&mut self, old: &Refs) {
        let Id::Ref(k, n) = &self.cur.id else { return };
        let find = |r: &Refs| r.of(*k).find(|r| r.name == *n).map(|r| r.hash.clone());
        let had = find(old).is_some();
        match find(&self.refs) {
            Some(h) if Some(&h) != self.cur.rev.as_ref() => {
                self.cur.rev = Some(h.clone());
                self.cur.head = h;
                self.load();
                self.sync();
            }
            Some(_) => {}
            None if had => self.say("보고 있던 브랜치가 지워졌습니다"),
            None => {}
        }
    }

    /// 지금 보는 저장소의 브랜치들
    fn own(&self) -> &Refs {
        self.cur.refs.as_ref().unwrap_or(&self.refs)
    }

    /// 기준 브랜치의 끝 커밋들
    fn tips(&self) -> Vec<String> {
        tips_of(self.own(), self.against.as_deref())
    }

    /// 지금 보는 저장소에서 늘 보여 주는 기준
    pub fn bases(&self) -> Vec<String> {
        self.own().bases()
    }

    /// 기준 브랜치가 지금 보는 저장소에 없으면 처음 기준으로 돌린다. 돌렸으면 참
    fn keep_base(&mut self) -> bool {
        if !self.tips().is_empty() {
            return false;
        }
        let first = self.bases().into_iter().next();
        let moved = self.against != first;
        self.against = first;
        moved
    }

    fn load_ahead(&mut self) {
        let base = tips_of(&self.refs, self.against.as_deref());
        let mut hashes: Vec<String> =
            self.refs.refs.iter().filter(|r| r.kind != RefKind::Tag).map(|r| r.hash.clone()).collect();
        hashes.sort();
        hashes.dedup();
        let of = (base, hashes);
        if of.0.is_empty() || self.ahead_of.as_ref() == Some(&of) {
            return;
        }
        self.ahead_of = Some(of.clone());
        let dir = self.repo.dir.clone();
        self.job(
            false,
            move || (git::ahead_all(&dir, &of.0, &of.1), of),
            |app, (m, of)| {
                // 그사이 기준이 또 바뀌었으면 버린다
                if app.ahead_of.as_ref() == Some(&of) {
                    app.ahead = m;
                    app.stale = true;
                }
            },
        );
    }

    fn load_history(&mut self) {
        let pairs: HashSet<String> = self.paired().into_iter().collect();
        let mut heads: Vec<String> = self.trees.iter().map(|t| t.head.clone()).collect();
        heads.extend(
            self.refs
                .refs
                .iter()
                .filter(|r| r.kind == RefKind::Remote || r.kind == RefKind::Local && !pairs.contains(&r.name))
                .map(|r| r.hash.clone()),
        );
        heads.extend(self.refs.stash.iter().map(|s| s.base.clone()));
        heads.retain(|h| !h.is_empty());
        heads.sort();
        heads.dedup();
        if self.history.is_some() && heads == self.history_of {
            return;
        }
        self.history_of.clone_from(&heads);
        let dir = self.repo.dir.clone();
        self.job(
            true,
            move || (git::history(&dir, &heads), heads),
            |app, (r, heads)| {
                if app.history_of == heads {
                    app.history = Some(r.unwrap_or_default());
                    app.stale = true;
                }
            },
        );
    }

    /// 워크트리마다 하나씩 만들어진 브랜치
    pub fn paired(&self) -> Vec<String> {
        let names: HashSet<String> =
            self.trees.iter().map(|t| format!("worktree-{}", git::base_name(&t.path))).collect();
        self.refs.of(RefKind::Local).filter(|r| names.contains(&r.name)).map(|r| r.name.clone()).collect()
    }

    // 고른 것 읽기

    fn load(&mut self) {
        self.load_files();
        self.load_changes();
        self.load_base();
    }

    /// 고른 것이 그대로일 때만 결과를 넣는다
    fn fetch<R: Send + 'static>(
        &mut self,
        work: impl FnOnce(&Path) -> R + Send + 'static,
        then: impl FnOnce(&mut App, R) + Send + 'static,
    ) {
        let (dir, id, head) = (self.cur.dir.clone(), self.cur.id.clone(), self.cur.head.clone());
        self.job(
            true,
            move || work(&dir),
            move |app, r| {
                if app.cur.id == id && app.cur.head == head {
                    then(app, r);
                    app.stale = true;
                }
            },
        );
    }

    fn load_files(&mut self) {
        if matches!(self.cur.id, Id::Stash(_) | Id::Commit(_)) {
            return;
        }
        self.cur.files.wait();
        let rev = self.cur.rev.clone();
        let mut known = None;
        if let Id::Tree(p) = &self.cur.id {
            known = self.trees.iter().find(|t| t.path == *p).and_then(|t| t.status.clone());
            if known.is_none() {
                // 상태를 읽으면 다시 부른다
                return;
            }
        }
        self.fetch(
            move |d| match known {
                Some(s) if s.error.is_none() => git::listed(d, &s),
                _ => git::files(d, rev.as_deref()),
            },
            |app, r| {
                let r = r.map(Arc::new);
                if let (Ok(l), Id::Submodule(_)) = (&r, &app.cur.id) {
                    app.watch_files(app.cur.dir.clone(), l.clone());
                }
                app.cur.files = Load::from(r);
                if app.find.as_ref().is_some_and(|f| f.wait) {
                    app.start_find();
                }
                if app.grep.as_ref().is_some_and(|g| g.wait) {
                    app.sweep();
                }
            },
        );
    }

    fn load_changes(&mut self) {
        match self.cur.id.clone() {
            Id::Ref(..) => {}
            Id::Tree(p) => {
                let known = self.trees.iter().find(|t| t.path == p).and_then(|t| t.status.clone());
                match known {
                    Some(s) => self.put_status(s),
                    None => {
                        self.cur.changes.wait();
                        self.wake(Dirty::Tree(p), Duration::ZERO);
                    }
                }
            }
            id => {
                self.cur.changes.wait();
                let rev = self.cur.head.clone();
                self.fetch(
                    move |d| match id {
                        Id::Stash(_) => git::stash_diff(d, &rev),
                        Id::Commit(_) => git::commit_diff(d, &rev),
                        _ => git::status(d),
                    },
                    |app, r| match r {
                        Ok(l) => {
                            if app.cur.id.live() {
                                app.tell_ty(app.cur.changes.ok().cloned().unwrap_or_default(), &l);
                            }
                            app.set_changes(l);
                            app.show_first();
                        }
                        Err(e) => app.cur.changes = Load::Err(e),
                    },
                );
            }
        }
    }

    /// stash와 커밋은 고르자마자 첫 파일의 변경을 보여 준다
    fn show_first(&mut self) {
        if self.view.is_some() || self.graph.is_some() || self.cur.id.live() {
            return;
        }
        let Some(l) = self.cur.changes.ok() else { return };
        let Some(c) = l.iter().find(|c| c.path.ends_with(".py")).or(l.first()) else { return };
        let m = Mode::Diff(c.path.clone());
        self.show(m, None, None);
    }

    /// 기준 브랜치에 따라 달라지는 것
    fn load_base(&mut self) {
        if matches!(self.cur.id, Id::Stash(_) | Id::Commit(_)) || !self.refs_ready {
            return;
        }
        let (tips, head) = (self.tips(), self.cur.head.clone());
        if tips.is_empty() || head.is_empty() {
            self.cur.commits = Load::Ok(vec![]);
        } else {
            self.cur.commits.wait();
            self.fetch(move |d| git::commits(d, &tips, &head), |app, r| app.cur.commits = Load::from(r));
        }
        self.renew_all();
    }

    /// 전체 diff를 보고 있으면 바로, 아니면 다시 볼 때 읽는다
    fn renew_all(&mut self) {
        if self.tab == Tab::All || self.view.as_ref().is_some_and(|v| matches!(v.mode, Mode::Since(_))) {
            self.load_all();
        } else {
            self.cur.all_old = true;
        }
    }

    fn load_all(&mut self) {
        self.cur.all_old = false;
        let base = self.against.clone();
        if self.cur.all_of != base {
            self.cur.all = Load::No;
        }
        self.cur.all.wait();
        self.cur.all_of.clone_from(&base);
        if !self.refs_ready {
            return;
        }
        let (tips, head, rev) = (self.tips(), self.cur.head.clone(), self.cur.rev.clone());
        if tips.is_empty() {
            self.cur.all = Load::Err("기준인 main, staging이 없습니다.".into());
            return self.sync();
        }
        self.fetch(
            move |d| {
                let from = git::merge_base(d, &tips, &head).ok_or("기준과 이어진 커밋이 없습니다.")?;
                git::diff(d, &from, rev.as_deref())
            },
            move |app, r| {
                if app.cur.all_of == base {
                    app.cur.all = Load::from(r);
                    app.sync();
                }
            },
        );
    }

    // 고르기와 이동

    fn spot(&self) -> Spot {
        Spot {
            id: self.cur.id.clone(),
            tab: self.tab,
            mode: self.view.as_ref().map(|v| v.mode.clone()),
            graph: self.graph.clone(),
            at: self.view.as_ref().and_then(View::anchor),
            hit: self.view.as_ref().and_then(|v| v.hit),
            mark: self.view.as_ref().and_then(|v| v.mark),
            against: self.against.clone(),
            commit: self.commit.clone(),
            tops: self.tops.clone(),
            folds: self.folds.clone(),
            dirs: self.dirs.clone(),
            shut: self.shut.clone(),
        }
    }

    /// 지금 자리를 기억한다. 메뉴를 먼저 바꾼 경우에는 바꾸기 전 메뉴를 넘긴다
    fn remember(&mut self, tab: Tab) {
        self.push(Spot { tab, ..self.spot() });
    }

    fn push(&mut self, s: Spot) {
        if self.back.last() != Some(&s) {
            self.back.push(s);
        }
        if self.back.len() > 200 {
            self.back.remove(0);
        }
    }

    pub fn can_back(&self) -> bool {
        self.depth() > 0
    }

    /// 뒤로 갈 수 있는 횟수
    pub fn depth(&self) -> usize {
        self.back.len()
    }

    pub fn go_back(&mut self) {
        if self.can_back() && self.held() {
            return;
        }
        while let Some(s) = self.back.pop() {
            if s.id != self.cur.id && !self.switch(s.id.clone()) {
                // 그사이 지워진 워크트리나 브랜치는 건너뛴다
                continue;
            }
            if self.against != s.against && s.against.as_ref().is_none_or(|a| !self.own().tips(a).is_empty()) {
                self.against = s.against;
                self.load_base();
                self.load_ahead();
            }
            self.tab = s.tab;
            self.commit = s.commit;
            if let Some(h) = self.commit.clone() {
                self.load_commit(&h);
            }
            (self.tops, self.folds, self.dirs, self.shut) = (s.tops, s.folds, s.dirs, s.shut);
            self.cursor = None;
            self.reveal = false;
            self.stale = true;
            if (s.tab == Tab::All || matches!(s.mode, Some(Mode::Since(_))))
                && (self.cur.all_old || matches!(self.cur.all, Load::No))
            {
                self.load_all();
            }
            if let Some(Mode::Commit(h, _)) = &s.mode {
                self.load_commit(h);
            }
            match s.mode {
                Some(m) => {
                    self.show(m, s.at, None);
                    if let Some(v) = &mut self.view {
                        (v.hit, v.mark) = (s.hit, s.mark);
                    }
                }
                None => (self.view, self.graph) = (None, s.graph),
            }
            if self.graph.is_some() {
                self.load_history();
            }
            return;
        }
    }

    /// 워크트리, 브랜치, stash, 커밋을 고른다
    pub fn select(&mut self, id: Id) {
        if id == self.cur.id {
            // 보던 것을 다시 고르면 읽던 자리로 돌아간다
            let t = if self.has(Tab::Files) { Tab::Files } else { Tab::Changes };
            return self.set_tab(t);
        }
        if self.held() {
            return;
        }
        let tab = self.tab;
        self.remember(tab);
        if !self.switch(id) {
            self.back.pop();
            return;
        }
        self.tab = if self.has(Tab::Files) { Tab::Files } else { Tab::Changes };
    }

    fn switch(&mut self, id: Id) -> bool {
        debug_assert!(self.view.as_ref().is_none_or(|v| !v.dirty()), "저장하지 않은 글자를 잃는다");
        let find = |k: RefKind, n: &str| self.refs.of(k).find(|r| r.name == n).map(|r| r.hash.clone());
        let main = &self.repo.dir;
        let t = match &id {
            Id::Tree(p) => {
                let Some(t) = self.trees.iter().find(|t| t.path == *p) else {
                    self.say("지워진 워크트리입니다");
                    return false;
                };
                Target::new(id.clone(), t.name.clone(), p.clone(), None, t.head.clone(), &self.store)
            }
            Id::Ref(k, n) => {
                let Some(h) = find(*k, n) else {
                    self.say("지워진 브랜치입니다");
                    return false;
                };
                Target::new(id.clone(), n.clone(), main.clone(), Some(h.clone()), h, &self.store)
            }
            Id::Stash(h) => {
                let Some(s) = self.refs.stash.iter().find(|s| s.hash == *h) else {
                    self.say("지워진 stash입니다");
                    return false;
                };
                Target::new(id.clone(), s.name.clone(), main.clone(), Some(h.clone()), h.clone(), &self.store)
            }
            Id::Commit(h) => {
                let name = format!("커밋 {}", short(h));
                Target::new(id.clone(), name, main.clone(), Some(h.clone()), h.clone(), &self.store)
            }
            Id::Submodule(p) => {
                let dir = main.join(p);
                let head = git::line(&dir, &["rev-parse", "HEAD"]).unwrap_or_default();
                if !dir.join(".git").exists() || head.is_empty() {
                    self.say("아직 받지 않은 서브모듈입니다");
                    return false;
                }
                let mut t = Target::new(id.clone(), p.clone(), dir.clone(), None, head, &Store::new(&dir));
                t.refs = Some(git::refs(&dir).unwrap_or_default());
                t
            }
        };
        if matches!(id, Id::Tree(_) | Id::Ref(..) | Id::Submodule(_)) {
            self.last = id;
        }
        self.cur = t;
        if self.refs_ready && self.keep_base() {
            self.load_ahead();
        }
        (self.view, self.graph) = (None, None);
        self.commit = None;
        self.cursor = None;
        self.uses = None;
        self.tops.retain(|t, _| *t == Tab::Git);
        self.stale = true;
        self.load();
        true
    }

    /// 지금 메뉴의 목록을 아직 읽는 중인지
    pub fn waiting(&self) -> bool {
        fn wait<T>(l: &Load<T>) -> bool {
            matches!(l, Load::No | Load::Wait)
        }
        match self.tab {
            Tab::Git => false,
            Tab::Files => wait(&self.cur.files),
            Tab::All => wait(&self.cur.all),
            Tab::Changes => wait(&self.cur.changes),
            Tab::Commits => {
                wait(&self.cur.commits) || self.commit.as_ref().is_some_and(|h| self.cur.opened.get(h).is_none_or(wait))
            }
        }
    }

    /// 고른 것에 이 메뉴가 있는지
    pub fn has(&self, t: Tab) -> bool {
        match self.cur.id {
            Id::Tree(_) | Id::Submodule(_) => true,
            Id::Ref(..) => t != Tab::Changes,
            Id::Stash(_) | Id::Commit(_) => matches!(t, Tab::Git | Tab::Changes),
        }
    }

    pub fn tabs(&self) -> Vec<Tab> {
        [Tab::Git, Tab::Files, Tab::All, Tab::Changes, Tab::Commits].into_iter().filter(|t| self.has(*t)).collect()
    }

    /// 목록만 바뀌고 읽던 코드는 그대로 있다
    pub fn set_tab(&mut self, t: Tab) {
        if t == self.tab || !self.has(t) {
            return;
        }
        self.tab = t;
        self.cursor = None;
        self.stale = true;
        let cur = &self.cur;
        if t == Tab::All && (cur.all_old || cur.all_of != self.against || !matches!(cur.all, Load::Ok(_))) {
            self.load_all();
        }
    }

    pub fn change(&self, p: &str) -> Option<&Change> {
        self.cur.changes.ok()?.iter().find(|c| c.path == p)
    }

    /// 파일이 들어 있는 폴더를 모두 펼친다
    fn unfold(&mut self, p: &str) {
        for (i, _) in p.match_indices('/') {
            self.dirs.insert(p[..i].into());
        }
        self.reveal = true;
    }

    pub fn act(&mut self, a: Act) {
        let flip = |s: &mut HashSet<String>, k: String| {
            if !s.remove(&k) {
                s.insert(k);
            }
        };
        self.stale = true;
        match a {
            Act::Fold(k) => flip(&mut self.folds, k),
            Act::Graph => {
                self.cursor = None;
                if self.graph.is_some() || self.held() {
                    return;
                }
                self.remember(self.tab);
                (self.view, self.graph) = (None, Some(Graph::default()));
                self.load_history();
            }
            Act::Dir(k) => flip(&mut self.dirs, k),
            Act::Shut(k) => flip(&mut self.shut, k),
            Act::Open(id) => self.select(id),
            Act::File(p) => self.visit(Mode::File(p)),
            Act::Change(p) => self.visit(Mode::Diff(p)),
            Act::InCommit(h, p) => self.visit(Mode::Commit(h, p)),
            Act::InAll(p) => self.visit(Mode::Since(p)),
            Act::Base(_) if self.held() => {}
            Act::Commit(h) => {
                if self.commit.as_ref() == Some(&h) {
                    self.commit = None;
                } else {
                    self.load_commit(&h);
                    self.commit = Some(h);
                }
            }
            Act::Others => self.start_others(),
            Act::Base(b) => {
                if self.against.as_ref() == Some(&b) {
                    return;
                }
                self.remember(self.tab);
                self.against = Some(b);
                self.load_base();
                self.load_ahead();
                // 전체 diff에서 읽던 파일은 새 기준으로 이어서 보여 준다
                if let Some(v) = self.view.as_ref().filter(|v| matches!(v.mode, Mode::Since(_))) {
                    self.show(v.mode.clone(), v.anchor(), None);
                }
            }
        }
    }

    fn load_commit(&mut self, h: &str) {
        if self.cur.opened.get(h).is_some_and(|l| l.ok().is_some()) {
            return;
        }
        self.cur.opened.insert(h.into(), Load::Wait);
        let h = h.to_string();
        let k = h.clone();
        self.fetch(
            move |d| git::commit_diff(d, &h),
            move |app, r| {
                app.cur.opened.insert(k, Load::from(r));
                app.sync();
            },
        );
    }

    /// 지금 자리를 기억하고 다른 코드를 연다
    fn visit(&mut self, m: Mode) {
        if self.view.as_ref().is_some_and(|v| v.mode == m) || self.held() {
            return;
        }
        self.remember(self.tab);
        self.show(m, None, None);
    }

    /// diff에서 다음이나 이전 변경으로 간다. 파일의 끝이면 목록의 옆 파일로 넘어간다
    pub fn step(&mut self, down: bool) {
        let Some(v) = &mut self.view else { return };
        if v.waiting() || v.step(down) {
            return;
        }
        let (list, path, tab) = match &v.mode {
            Mode::Diff(p) => (self.cur.changes.ok(), p, Tab::Changes),
            Mode::Since(p) => (self.cur.all.ok(), p, Tab::All),
            Mode::Commit(h, p) => (self.cur.opened.get(h).and_then(Load::ok), p, Tab::Commits),
            Mode::File(_) | Mode::Outside(_) | Mode::Past(..) => return,
        };
        let side = |c: &&Change| git::order(&c.path, path).is_gt() == down && c.path != *path;
        let to = list.and_then(|l| if down { l.iter().find(side) } else { l.iter().rfind(side) });
        let Some(p) = to.map(|c| c.path.clone()) else { return };
        let m = match &v.mode {
            Mode::Commit(h, _) => Mode::Commit(h.clone(), p.clone()),
            Mode::Since(_) => Mode::Since(p.clone()),
            _ => Mode::Diff(p.clone()),
        };
        self.remember(self.tab);
        self.cursor = None;
        self.stale = true;
        if self.tab == tab {
            self.unshut(&p);
        }
        self.show(m, None, None);
        if let Some(v) = &mut self.view {
            v.start(if down { End::First } else { End::Last });
        }
    }

    /// 바뀐 파일의 목록에서 이 파일이 보이게 접힌 폴더를 펼친다
    fn unshut(&mut self, p: &str) {
        self.shut.retain(|d| !p.starts_with(d.as_str()));
        self.reveal = true;
    }

    fn show(&mut self, m: Mode, at: Option<Anchor>, hit: Option<u32>) {
        debug_assert!(self.view.as_ref().is_none_or(|v| !v.dirty()), "저장하지 않은 글자를 잃는다");
        self.seq += 1;
        let mut v = View::new(self.seq, m, self.shape).at(at);
        if let Some(n) = hit {
            v = v.hit(n);
        }
        (self.view, self.graph) = (Some(v), None);
        self.uses = None;
        self.sync();
    }

    /// 읽어 둔 목록에 맞춰 코드 칸을 고친다
    fn sync(&mut self) {
        let Some(mode) = self.view.as_ref().map(|v| v.mode.clone()) else { return };
        let one = |c: &Change| (c.path.clone(), Some(c.clone()), (c.a.clone(), c.b.clone()));
        let wait = "불러오는 중".to_string();
        let r = match &mode {
            Mode::File(p) => {
                let b = match &self.cur.rev {
                    Some(r) => Side::Blob(r.clone()),
                    None => git::disk(&self.cur.dir, p),
                };
                Ok((p.clone(), None, (Side::None, b)))
            }
            Mode::Outside(p) => Ok((p.to_string_lossy().into_owned(), None, (Side::None, git::disk(p, "")))),
            Mode::Past(h, p) => Ok((p.clone(), None, (Side::None, Side::Blob(h.clone())))),
            Mode::Diff(p) => match &self.cur.changes {
                Load::Ok(l) => match l.iter().find(|c| c.path == *p) {
                    Some(c) => Ok(one(c)),
                    None => Err("이 파일에는 이제 커밋하지 않은 변경이 없습니다.".into()),
                },
                Load::Err(e) => Err(e.clone()),
                _ => Err(wait),
            },
            Mode::Commit(h, p) => match self.cur.opened.get(h) {
                Some(Load::Ok(l)) => l.iter().find(|c| c.path == *p).map(one).ok_or(wait),
                Some(Load::Err(e)) => Err(e.clone()),
                _ => Err(wait),
            },
            Mode::Since(p) => match &self.cur.all {
                Load::Ok(l) => l.iter().find(|c| c.path == *p).map(one).ok_or_else(|| {
                    format!("이 파일은 {}에서 갈라진 뒤 바뀌지 않았습니다.", self.against.as_deref().unwrap_or("기준"))
                }),
                Load::Err(e) => Err(e.clone()),
                _ => Err(wait),
            },
        };
        let Some(v) = &mut self.view else { return };
        match r {
            Ok((path, change, want)) => v.set(path, change, want),
            // 다시 읽는 동안에는 보던 코드를 그대로 둔다
            Err(e) => v.say(e),
        }
        self.fill();
    }

    /// 보여 줄 파일을 읽는다
    fn fill(&mut self) {
        let Some(v) = &mut self.view else { return };
        let (id, mode) = (v.id, v.mode.clone());
        let Some(Want { path, change, want }) = v.wanted() else { return };
        let (store, dir, rev) = (self.cur.store.clone(), self.cur.dir.clone(), self.cur.rev.clone());
        let warm = self.cur.id.live() && python(&path);
        self.job(
            true,
            move || {
                let r = match (&change, mode) {
                    (Some(c), _) => store.diff(&dir, c),
                    (None, Mode::Outside(p)) => store::outside(&p),
                    (None, Mode::Past(h, _)) => store.file(&dir, &path, Some(&h)),
                    (None, _) => store.file(&dir, &path, rev.as_deref()),
                };
                (want, r)
            },
            move |app, (want, r)| {
                if let Some(v) = app.view.as_mut().filter(|v| v.id == id) {
                    v.loaded(want, r);
                    app.found_again();
                }
                if warm {
                    app.warm();
                }
            },
        );
    }

    /// 코드가 놓일 크기를 정한다
    pub fn resize(&mut self, s: Shape) {
        self.shape = s;
        if let Some(v) = &mut self.view {
            v.resize(s);
        }
        self.fill();
    }

    // 고치기

    pub fn editing(&self) -> bool {
        self.view.as_ref().is_some_and(|v| v.edit.is_some())
    }

    /// 떠 있는 창이 있는지
    pub fn floating(&self) -> bool {
        self.find.is_some() || self.uses.is_some() || self.grep.is_some() || self.others.is_some()
    }

    /// 떠 있는 창을 닫는다
    pub fn dismiss(&mut self) {
        (self.find, self.uses, self.grep, self.others) = (None, None, None, None);
        self.turn.fetch_add(1, Ordering::Relaxed);
        let Some((h, v)) = self.here.take().zip(self.view.as_ref()) else { return };
        // 찾다가 읽던 자리를 벗어났으면 돌아갈 수 있게 한다
        let folds = v.hit != h.from.hit && (v.unfolded() || h.unfolded);
        if v.anchor() != h.from.at || folds {
            self.push(h.from);
        }
    }

    /// 저장하지 않은 글자가 있으면 멈추고 알린다. 보던 코드를 치우는 일은 모두 먼저 물어본다
    fn held(&mut self) -> bool {
        let yes = self.view.as_ref().is_some_and(View::dirty);
        if yes {
            // 떠 있는 창을 닫아야 저장하거나 버릴 수 있다
            self.dismiss();
            self.say("저장하지 않은 수정이 있습니다. Ctrl+S 저장, Esc 두 번 버리기");
        }
        yes
    }

    pub fn close(&mut self) {
        self.quit = !self.held();
    }

    /// 지금 코드의 이 자리에 커서를 둔다. diff에서는 그 파일 전체를 연다. `y`는 누른 줄의 화면 위치
    pub fn edit_at(&mut self, line: u32, at: usize, y: u16, click: (u16, u16)) {
        let live = self.cur.id.live();
        let Some(v) = self.view.as_mut().filter(|_| live) else { return };
        let r = match v.mode {
            Mode::File(_) => v.edit_at(line as usize, at).map(|()| None),
            Mode::Diff(_) | Mode::Since(_) => v.enter(self.seq + 1, line as usize, at, y as u32).map(Some),
            Mode::Outside(_) | Mode::Commit(..) | Mode::Past(..) => return,
        };
        match r {
            Err(why) => return self.tip_at(why, Some(click)),
            Ok(None) => {}
            Ok(Some(v)) => {
                self.remember(self.tab);
                self.seq += 1;
                self.view = Some(v);
                self.sync();
            }
        }
        self.cursor = None;
    }

    /// 고친 글자를 파일에 쓴다
    pub fn save(&mut self) {
        let dir = self.cur.dir.clone();
        let Some(v) = self.view.as_mut().filter(|v| v.dirty()) else { return };
        if let Err(e) = v.save(&dir) {
            return self.say(e);
        }
        let path = v.page.as_ref().map_or_else(String::new, |p| p.path.clone());
        let now = git::disk(&dir, &path);
        self.saved.retain(|x| (&x.0, &x.1) != (&dir, &path));
        self.saved.push((dir, path, now));
        self.say("저장했습니다");
        // 서브모듈은 메인 폴더의 상태를 따라 다시 읽는다
        let tree = if let Id::Tree(p) = &self.cur.id { p.clone() } else { self.repo.dir.clone() };
        self.wake(Dirty::Tree(tree), Duration::ZERO);
    }

    /// 들여쓰기 한 번
    pub fn indent(&mut self) {
        let t = self.view.as_ref().and_then(|v| v.editing()).map_or("", |x| x.0.indent());
        self.typed(t);
    }

    pub fn go(&mut self, to: Go) {
        if let Some(v) = &mut self.view {
            v.go(to);
        }
    }

    pub fn typed(&mut self, s: &str) {
        // 터미널은 붙여넣은 글의 줄바꿈을 \r로 보낸다
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let s: String = s.chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
        if let Some(v) = &mut self.view {
            v.insert(&s);
        }
        self.paint();
    }

    pub fn erase(&mut self, back: bool) {
        if let Some(v) = &mut self.view {
            v.erase(back);
        }
        self.paint();
    }

    /// 커서를 없앤다. 저장하지 않은 글자는 이어서 두 번째 물었을 때 버린다
    pub fn stop_editing(&mut self, again: bool) {
        if !again && self.view.as_ref().is_some_and(View::dirty) {
            return self.say("Esc를 한 번 더 누르면 저장하지 않은 글자를 버립니다. Ctrl+S 저장");
        }
        if let Some(v) = &mut self.view {
            v.leave();
        }
        self.sync();
    }

    /// 고친 코드의 색을 뒤에서 다시 입힌다. 큰 파일에서도 치는 것이 밀리지 않는다
    fn paint(&mut self) {
        let Some(v) = &mut self.view else { return };
        let Some((t, mut e, _)) = v.editing().filter(|x| x.1.stale && !x.1.painting) else { return };
        let (id, src, path) = (v.id, t.src.clone(), v.page.as_ref().map_or_else(String::new, |p| p.path.clone()));
        e.painting = true;
        v.edit = Some(e);
        self.job(
            true,
            move || syntax::highlight(&path, src),
            move |app, t| {
                if app.view.as_mut().filter(|v| v.id == id).is_some_and(|v| !v.painted(t)) {
                    app.paint();
                }
            },
        );
    }

    pub fn scroll(&mut self, by: i64) {
        if let Some(v) = &mut self.view {
            v.scroll(by);
        }
        self.fill();
    }

    pub fn seek(&mut self, at: u64) {
        if let Some(v) = &mut self.view {
            v.seek(at);
        }
        self.fill();
    }

    // 위치 복사

    /// 지금 코드의 줄이 워크트리에서 어디인지. 지난 코드와 라이브러리의 줄에는 없다
    pub fn place(&self, a: u32, b: u32) -> Option<String> {
        let v = self.view.as_ref().filter(|v| self.cur.id.live() && !matches!(v.mode, Mode::Outside(_)))?;
        let p = v.page.as_ref().filter(|p| matches!(p.want, Some((_, Side::Disk { .. }))))?;
        let sub = if let Id::Submodule(s) = &self.cur.id { format!("{s}/") } else { String::new() };
        let (a, b) = (a.min(b) + 1, a.max(b) + 1);
        let end = if a == b { String::new() } else { format!("-{b}") };
        Some(format!("{sub}{}:{a}{end}", p.path))
    }

    pub fn copy_place(&mut self, a: u32, b: u32) {
        let Some(t) = self.place(a, b) else { return };
        let (copy, text) = (self.copy.clone(), t.clone());
        self.job(
            true,
            move || copy(&text),
            move |app, r| match r {
                Ok(p) => {
                    app.print.extend(p);
                    app.say(format!("{t} 복사했습니다"));
                }
                Err(e) => app.say(format!("복사하지 못했습니다: {e}")),
            },
        );
    }

    // 정의와 사용하는 곳

    /// 처음 누를 때 기다리지 않게 ty를 미리 켜 둔다
    fn warm(&mut self) {
        let (slot, find, root, main) = (self.lsp.clone(), self.find_ty, self.cur.dir.clone(), self.repo.dir.clone());
        if slot.try_lock().is_ok_and(|l| l.as_ref().is_some_and(|l| l.root == root)) {
            return;
        }
        // 켜지 못한 이유는 이름을 눌렀을 때 알려 준다
        self.job(false, move || drop(with_ty(&slot, find, &root, &main, |_| Ok(()))), |_, ()| {});
    }

    /// 누르면 이동할 수 있는 이름. 지운 줄, 지난 커밋, 브랜치의 코드에는 없다
    pub fn name_at(&self, line: u32, at: usize) -> Option<(Arc<Doc>, std::ops::Range<usize>)> {
        let d = self.linked().filter(|_| line != NONE)?;
        Some((d.clone(), d.b.word(line as usize, at)?))
    }

    /// 이름을 눌러 정의로 갈 수 있는 코드. ty가 아는 지금의 Python 코드뿐이다
    pub fn linked(&self) -> Option<&Arc<Doc>> {
        let v = self.view.as_ref()?;
        let past = !self.cur.id.live() || matches!(v.mode, Mode::Commit(..) | Mode::Past(..));
        v.doc().filter(|_| !past && v.page.as_ref().is_some_and(|p| python(&p.path)))
    }

    /// 이름의 정의로 간다. 정의한 자리에서 누르면 사용하는 곳을 보여 준다
    pub fn define(&mut self, line: u32, at: usize, click: (u16, u16)) {
        let Some((doc, r)) = self.name_at(line, at) else {
            if matches!(self.cur.id, Id::Ref(..)) {
                self.tip_at("브랜치의 코드에서는 정의로 이동하지 않습니다. 워크트리에서 열어 주세요", Some(click));
            }
            return;
        };
        let Some(v) = &self.view else { return };
        let word = doc.b.line(line as usize)[r.clone()].to_string();
        let path = match &v.mode {
            Mode::Outside(p) => p.clone(),
            _ => self.cur.dir.join(v.page.as_ref().map_or("", |p| &p.path)),
        };
        let (id, slot, find) = (v.id, self.lsp.clone(), self.find_ty);
        let (root, main) = (self.cur.dir.clone(), self.repo.dir.clone());
        self.job(
            true,
            move || with_ty(&slot, find, &root, &main, |l| ask(l, &path, &doc.b, line, r.start as u32)),
            move |app, r| {
                if app.view.as_ref().is_none_or(|v| v.id != id) {
                    return;
                }
                match r {
                    Err(e) => app.tip_at(e, Some(click)),
                    Ok(Found::Missing) => app.tip_at(format!("{word}의 정의를 찾지 못했습니다"), Some(click)),
                    Ok(Found::Uses { count: 0, .. }) => {
                        app.tip_at(
                            format!("{word}{} 사용하는 곳이 없습니다", text::josa(&word, "을", "를")),
                            Some(click),
                        );
                    }
                    Ok(Found::Uses { rows, count, files }) => {
                        app.uses = Some(Uses { word, rows, count, files, pick: 1, top: 0, at: click });
                    }
                    Ok(Found::Jump(p)) => app.jump(&p),
                }
            },
        );
    }

    fn jump(&mut self, p: &Place) {
        let m = match p.path.strip_prefix(&self.cur.dir) {
            // 워크트리 안에 있어도 가상환경의 파일은 목록에 없는 외부 파일이다
            Ok(r) if !r.starts_with(".venv") => Mode::File(r.to_string_lossy().replace('\\', "/")),
            _ => Mode::Outside(p.path.clone()),
        };
        self.open_at(m, p.line);
    }

    /// 지금 자리를 기억하고, 코드를 열어 이 줄로 간다
    fn open_at(&mut self, m: Mode, line: u32) {
        if self.held() {
            return;
        }
        self.remember(self.tab);
        if let (Mode::File(f), Tab::Files) = (&m, self.tab) {
            self.unfold(&f.clone());
            self.stale = true;
        }
        self.show(m, None, Some(line));
    }

    pub fn pick_use(&mut self, i: usize) {
        let Some(UseRow::Line { place, .. }) = self.uses.as_ref().and_then(|u| u.rows.get(i)) else { return };
        let p = place.clone();
        self.uses = None;
        self.jump(&p);
    }

    // 글자 찾기

    /// 연 파일에서 찾는다. 연 파일이 없거나 이미 거기서 찾고 있으면 전체에서 찾는다
    pub fn start_search(&mut self) {
        if let Some(h) = self.here.take() {
            // 고른 뒤 한 번만 뒤로 가도 찾기 전에 읽던 자리로 돌아오게 한다
            if let Some(v) = &mut self.view {
                v.restore(h.from.at, h.from.hit, h.seat);
            }
            return self.start_grep(h.query);
        }
        let Some(v) = self.view.as_ref().filter(|v| v.waiting() || v.doc().is_some()) else {
            return self.start_grep(String::new());
        };
        let (unfolded, seat) = (v.unfolded(), v.edit.map(|e| (e.line, e.at)));
        self.here = Some(Here { query: String::new(), hits: vec![], pick: 0, from: self.spot(), unfolded, seat });
    }

    fn start_grep(&mut self, query: String) {
        let commit = match self.view.as_ref().map(|v| &v.mode) {
            Some(Mode::Commit(h, _) | Mode::Past(h, _)) => Some(h.clone()),
            _ => None,
        };
        let name = commit.as_ref().map_or_else(|| self.cur.name.clone(), |h| format!("커밋 {}", short(h)));
        let list = Uses::default();
        self.grep = Some(Grep { query, name, commit, list, more: false, wait: false, error: None });
        self.sweep();
    }

    /// 친 글자를 뒤에서 찾는다. 답이 올 때까지는 앞의 답을 그대로 보여 준다
    pub fn sweep(&mut self) {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let Some(g) = &mut self.grep else { return };
        (g.wait, g.error) = (!g.query.is_empty(), None);
        if !g.wait {
            (g.list, g.more) = (Uses::default(), false);
            return;
        }
        let files = match (g.commit.as_ref().or(self.cur.rev.as_ref()), &self.cur.files) {
            // stash의 새 파일은 세 번째 부모에 있다
            (Some(h), _) if matches!(self.cur.id, Id::Stash(_)) => Files::Then(vec![h.clone(), format!("{h}^3")]),
            (Some(h), _) => Files::Then(vec![h.clone()]),
            (None, Load::Ok(l)) => Files::Now(l.clone()),
            (None, Load::Err(e)) => {
                (g.wait, g.error, g.list) = (false, Some(e.clone()), Uses::default());
                return;
            }
            // 목록을 다 읽으면 다시 부른다
            (None, _) => return,
        };
        let (store, dir, query, now) =
            (self.cur.store.clone(), self.cur.dir.clone(), g.query.clone(), self.turn.clone());
        self.job(
            true,
            move || search::sweep(&store, &dir, &files, &query, || now.load(Ordering::Relaxed) != turn),
            move |app, r| {
                let Some(g) = app.grep.as_mut().filter(|_| app.turn.load(Ordering::Relaxed) == turn) else { return };
                g.wait = false;
                match r {
                    Ok((list, more)) => (g.list, g.more) = (list, more),
                    Err(e) => (g.error, g.list) = (Some(e), Uses::default()),
                }
            },
        );
    }

    /// 전체에서 찾은 줄로 간다
    pub fn pick_found(&mut self, i: usize) {
        let Some(g) = self.grep.as_ref().filter(|g| !g.wait) else { return };
        let Some(UseRow::Line { place, .. }) = g.list.rows.get(i) else { return };
        let (p, line) = (place.path.to_string_lossy().into_owned(), place.line);
        let new = matches!(self.cur.id, Id::Stash(_)) && self.change(&p).is_some_and(|c| c.kind == Kind::Added);
        let m = match &g.commit {
            Some(h) => Mode::Past(h.clone(), p),
            // stash의 새 파일은 stash의 커밋에 없어 변경으로만 볼 수 있다
            None if new => Mode::Diff(p),
            None => Mode::File(p),
        };
        self.dismiss();
        self.open_at(m, line);
    }

    /// 찾기 시작한 자리로 돌아가, 거기서부터 처음 맞은 곳으로 간다
    pub fn look(&mut self) {
        let (Some(h), Some(v)) = (&mut self.here, &mut self.view) else { return };
        v.restore(h.from.at, h.from.hit, h.seat);
        let Some(d) = v.doc() else { return };
        h.hits = search::find(&d.b.src, &h.query);
        let from = v.reading();
        h.pick = h.hits.iter().position(|at| *at >= from).unwrap_or(0);
        self.aim(0);
    }

    /// 맞은 곳을 옮긴다. 끝에서는 처음으로 돌아간다
    pub fn aim(&mut self, by: i64) {
        let (Some(h), Some(v)) = (&mut self.here, &mut self.view) else { return };
        if !h.hits.is_empty() {
            h.pick = (h.pick as i64 + by).rem_euclid(h.hits.len() as i64) as usize;
            v.aim(h.hits[h.pick]);
        }
    }

    /// 찾는 동안 코드를 새로 읽었으면 다시 찾는다. 맞은 곳을 보고 있었으면 자리는 그대로다
    fn found_again(&mut self) {
        let now = self.spot();
        let (Some(h), Some(v)) = (&mut self.here, &self.view) else { return };
        if h.from.at.is_none() {
            h.from = now;
        }
        let first = h.hits.is_empty();
        h.hits = v.doc().map(|d| search::find(&d.b.src, &h.query)).unwrap_or_default();
        if h.hits.is_empty() {
            return;
        }
        if first {
            return self.look();
        }
        let line = v.hit.unwrap_or(0) as usize;
        let on = v.doc().and_then(|d| h.hits.iter().position(|at| d.b.line_of(*at) >= line));
        h.pick = on.unwrap_or(0);
    }

    // 파일 찾기

    pub fn start_find(&mut self) {
        // stash나 커밋을 보는 중이면 그 전에 보던 폴더에서 찾는다
        if !self.has(Tab::Files) {
            let id = self.last.clone();
            let tab = self.tab;
            self.remember(tab);
            if !self.switch(id) {
                self.back.pop();
                return;
            }
            self.tab = Tab::Files;
        }
        let query = self.find.take().map(|f| f.query).unwrap_or_default();
        let kinds: HashMap<String, Kind> =
            self.cur.changes.ok().map(|l| l.iter().map(|c| (c.path.clone(), c.kind)).collect()).unwrap_or_default();
        let files = self.cur.files.ok().cloned();
        let gone = kinds.iter().filter(|k| *k.1 == Kind::Deleted).count();
        let wait = files.is_none();
        let files = files.unwrap_or_default();
        let total = files.len() + gone;
        self.find = Some(Find { query, files, kinds, hits: vec![], pick: 0, top: 0, total, wait });
        self.search();
    }

    pub fn search(&mut self) {
        let Some(f) = &mut self.find else { return };
        let q = f.query.trim().to_lowercase();
        let gone = f.kinds.iter().filter(|k| *k.1 == Kind::Deleted).map(|k| k.0.as_str());
        let mut hits: Vec<(u8, usize, &str)> = f
            .files
            .iter()
            .chain(gone)
            .filter_map(|p| {
                let changed = f.kinds.contains_key(p);
                if q.is_empty() {
                    return changed.then_some((0, 0, p));
                }
                let low = p.to_lowercase();
                if !low.contains(&q) {
                    return None;
                }
                let base = low.rsplit('/').next().unwrap_or(&low);
                let near = if base.starts_with(&q) {
                    0
                } else if base.contains(&q) {
                    1
                } else {
                    2
                };
                Some((near + if changed { 0 } else { 4 }, p.len(), p))
            })
            .collect();
        hits.sort();
        f.hits = hits.into_iter().map(|h| h.2.to_string()).collect();
        (f.pick, f.top) = (0, 0);
    }

    pub fn pick_hit(&mut self, i: usize) {
        let Some(f) = &self.find else { return };
        let Some(p) = f.hits.get(i).cloned() else { return };
        let changed = f.kinds.contains_key(&p);
        if self.held() {
            return;
        }
        self.find = None;
        let was = self.tab;
        self.remember(was);
        self.cursor = None;
        self.stale = true;
        if changed {
            self.tab = Tab::Changes;
            self.unshut(&p);
            self.show(Mode::Diff(p), None, None);
        } else {
            self.tab = Tab::Files;
            self.unfold(&p);
            self.show(Mode::File(p), None, None);
        }
    }

    // 다른 기준 고르기

    fn start_others(&mut self) {
        // 지금 보는 브랜치는 자기와 비교할 것이 없다
        let mine = match &self.cur.id {
            Id::Tree(p) => self.trees.iter().find(|t| t.path == *p).and_then(|t| t.branch.as_deref()),
            Id::Ref(k, n) => self.refs.of(*k).find(|r| r.name == *n && r.kind != RefKind::Tag).map(git::branch_name),
            _ => None,
        };
        let bases = self.bases();
        let mut all = self.own().branches();
        all.retain(|b| Some(b.name.as_str()) != mine && !bases.contains(&b.name));
        let pick = all.iter().position(|b| Some(&b.name) == self.against.as_ref()).unwrap_or(0);
        let hits = (0..all.len()).collect();
        self.others = Some(Others { query: String::new(), all, hits, pick, top: pick });
    }

    /// 친 글자가 든 브랜치만 남긴다
    pub fn narrow(&mut self) {
        let Some(o) = &mut self.others else { return };
        let q = o.query.trim().to_lowercase();
        o.hits = (0..o.all.len()).filter(|i| o.all[*i].name.to_lowercase().contains(&q)).collect();
        (o.pick, o.top) = (0, 0);
    }

    pub fn pick_other(&mut self, i: usize) {
        let Some(o) = &self.others else { return };
        let Some(b) = o.hits.get(i).map(|i| o.all[*i].name.clone()) else { return };
        self.others = None;
        if self.own().tips(&b).is_empty() {
            return self.say("지워진 브랜치입니다");
        }
        self.act(Act::Base(b));
    }

    /// 목록의 이 줄이 지금 보고 있는 것인지
    pub fn on(&self, a: &Act) -> bool {
        let mode = self.view.as_ref().map(|v| &v.mode);
        match (a, mode) {
            (Act::Open(id), _) => *id == self.cur.id,
            (Act::Graph, _) => self.graph.is_some(),
            // 메뉴를 바꾸거나 diff를 눌러 고치는 동안에도 목록에서 어느 파일인지 보인다
            (Act::File(p) | Act::Change(p) | Act::InAll(p), Some(Mode::File(q) | Mode::Diff(q) | Mode::Since(q))) => {
                p == q
            }
            (Act::InCommit(h, p), Some(Mode::Commit(g, q) | Mode::Past(g, q))) => h == g && p == q,
            _ => false,
        }
    }

    /// 뒤에서 하던 일을 모두 반영한다. 시험에서 쓴다
    pub fn settle(&mut self, rx: &std::sync::mpsc::Receiver<Msg>) {
        loop {
            self.tick();
            let busy = self.pending > 0 || self.wakes.values().any(|w| w.due.is_some()) && !self.poll;
            match rx.recv_timeout(Duration::from_millis(if busy { 20 } else { 1 })) {
                Ok(Msg::Done(f)) => f(self),
                Ok(Msg::Dirty(d)) => self.dirty(d),
                Err(_) if !busy => return,
                _ => {}
            }
        }
    }
}

const FLASH: Duration = Duration::from_millis(2000);
/// 마우스가 목록 위에서 이만큼 쉬면 순서를 다시 맞춘다
const CALM: Duration = Duration::from_millis(1500);

impl Target {
    fn new(id: Id, name: String, dir: PathBuf, rev: Option<String>, head: String, store: &Arc<Store>) -> Self {
        Self {
            id,
            name,
            dir,
            rev,
            head,
            store: store.clone(),
            refs: None,
            files: Load::No,
            changes: Load::No,
            commits: Load::No,
            all: Load::No,
            all_of: None,
            all_old: false,
            opened: HashMap::new(),
        }
    }
}

pub fn short(h: &str) -> &str {
    h.get(..7).unwrap_or(h)
}

pub fn python(p: &str) -> bool {
    p.ends_with(".py") || p.ends_with(".pyi")
}

fn tips_of(r: &Refs, base: Option<&str>) -> Vec<String> {
    base.map(|b| r.tips(b)).unwrap_or_default()
}

fn with_ty<T>(
    slot: &Mutex<Option<Lsp>>,
    find: FindTy,
    root: &Path,
    main: &Path,
    f: impl FnOnce(&mut Lsp) -> Res<T>,
) -> Res<T> {
    let mut l = lock(slot);
    let ready = match l.take().and_then(|mut l| (l.root == root && l.alive()).then_some(l)) {
        Some(l) => l,
        None => {
            let ty = find(root, main)
                .ok_or("ty를 찾지 못했습니다. `uv tool install ty`로 설치하면 정의로 이동할 수 있습니다")?;
            Lsp::start(&ty, root, lsp::python(root, main).as_deref())?
        }
    };
    f(l.insert(ready))
}

fn ask(l: &mut Lsp, path: &Path, src: &Text, line: u32, col: u32) -> Res<Found> {
    l.show(path, &src.src)?;
    let defs = l.define(path, line, col)?;
    let Some(p) = defs.first() else { return Ok(Found::Missing) };
    // 없는 패키지의 이름을 물으면 ty는 그 이름을 가져온 import 문을 답한다
    let other;
    let t = if same(&p.path, path) {
        src
    } else {
        other = plain(&p.path);
        &other
    };
    let row = p.line as usize;
    if row < t.len() && p.end > p.col && syntax::imported(&t.src, t.start(row) + p.col as usize) {
        return Ok(Found::Missing);
    }
    let here = |p: &Place| p.line == line && (p.col..=p.end).contains(&col) && same(&p.path, path);
    if !defs.iter().any(here) {
        return Ok(Found::Jump(p.clone()));
    }
    let list = l.uses(path, line, col)?;
    let count = list.len();
    let mut rows = vec![];
    let mut files = 0;
    for g in list.chunk_by(|a, b| a.path == b.path) {
        files += 1;
        let name = g[0].path.strip_prefix(&l.root).unwrap_or(&g[0].path).to_string_lossy().replace('\\', "/");
        rows.push(UseRow::File(name, g.len()));
        let t = plain(&g[0].path);
        rows.extend(g.iter().map(|p| UseRow::Line { place: p.clone(), text: t.line(p.line as usize).into() }));
    }
    Ok(Found::Uses { rows, count, files })
}

/// 색 없는 글자. 그사이 지워진 파일이면 비어 있다
fn plain(p: &Path) -> Text {
    std::fs::read(p).map(|b| Text::new(String::from_utf8_lossy(&b).into_owned())).unwrap_or_default()
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || git::canon(a) == git::canon(b)
}
