//! 폴더가 바뀌면 어느 워크트리를 다시 읽을지 알려 준다.

use crate::git;
use notify::{Event, EventKind, EventKindMask, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// 다시 읽어야 하는 것
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Dirty {
    /// 워크트리의 파일
    Tree(PathBuf),
    /// 워크트리 목록, 브랜치, stash
    Repo,
}

/// 변경을 알아채는 방법
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// 폴더 하나를 살피면 그 아래가 모두 따라온다
    Deep,
    /// 폴더마다 하나씩 살펴야 한다
    Folders,
    /// 알림이 오지 않는 곳이라 시간마다 다시 읽는다
    Poll,
}

pub fn how(common: &Path) -> How {
    pick(cfg!(target_os = "linux"), common)
}

fn pick(linux: bool, common: &Path) -> How {
    match (linux, windows_drive(common)) {
        (false, _) => How::Deep,
        (true, false) => How::Folders,
        // WSL에서 Windows 드라이브(/mnt/c)의 변경은 알림이 오지 않는다
        (true, true) => How::Poll,
    }
}

#[derive(Default)]
struct Shared {
    common: PathBuf,
    roots: HashSet<PathBuf>,
    /// 워크트리마다 따로 있는 git 폴더. `.git/worktrees/<이름>` → 워크트리
    gits: HashMap<PathBuf, PathBuf>,
    /// 알렸지만 아직 다시 읽지 않은 것. 같은 알림을 쌓지 않는다
    told: HashSet<Dirty>,
}

impl Shared {
    /// 새로 알릴 것
    fn hear(&mut self, e: &Event) -> Vec<Dirty> {
        if matches!(e.kind, EventKind::Access(_)) {
            return vec![];
        }
        let all: Vec<Dirty> = e.paths.iter().filter_map(|p| self.which(p)).collect();
        all.into_iter().filter(|d| self.told.insert(d.clone())).collect()
    }

    fn which(&self, p: &Path) -> Option<Dirty> {
        if p.extension().is_some_and(|e| e == "lock") && p.starts_with(&self.common) {
            return None;
        }
        if let Ok(r) = p.strip_prefix(&self.common) {
            let mut it = r.iter().map(|c| c.to_string_lossy());
            let first = it.next().unwrap_or_default();
            let (dir, name) = if first == "worktrees" {
                let Some(id) = it.next() else { return Some(Dirty::Repo) };
                let Some(name) = it.next() else { return Some(Dirty::Repo) };
                (self.common.join("worktrees").join(&*id), name.into_owned())
            } else {
                (self.common.clone(), first.into_owned())
            };
            return match name.as_str() {
                // modules에는 서브모듈의 git 폴더가 있다
                "index" | "modules" => self.gits.get(&dir).cloned().map(Dirty::Tree),
                "HEAD" | "refs" | "packed-refs" | "logs" | "gitdir" => Some(Dirty::Repo),
                _ => None,
            };
        }
        let root = p.ancestors().find(|a| self.roots.contains(*a))?;
        // 서브모듈처럼 안에 든 저장소의 .git 폴더
        let inner = p.strip_prefix(root).is_ok_and(|r| r.iter().any(|c| c == ".git") && r.iter().count() > 1);
        (!inner).then(|| Dirty::Tree(root.into()))
    }
}

pub struct Watch {
    watcher: Option<Box<dyn Watcher + Send>>,
    how: How,
    shared: Arc<Mutex<Shared>>,
    watched: HashSet<PathBuf>,
    /// 알림이 오지 않는 곳이라 시간마다 다시 읽어야 한다
    pub poll: bool,
}

/// 기본 설정은 다른 프로그램이 파일을 읽으려고 열 때마다 깨운다
fn config() -> notify::Config {
    notify::Config::default().with_event_kinds(EventKindMask::CORE)
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watch {
    pub fn new(common: &Path, how: How, tell: impl Fn(Dirty) + Send + 'static) -> Self {
        let shared = Arc::new(Mutex::new(Shared { common: common.into(), ..Default::default() }));
        let s = shared.clone();
        let hear = move |e: notify::Result<Event>| {
            let Ok(e) = e else { return };
            lock(&s).hear(&e).into_iter().for_each(&tell);
        };
        let watcher = notify::RecommendedWatcher::new(hear, config());
        let watcher = watcher.ok().map(|w| Box::new(w) as Box<dyn Watcher + Send>);
        let poll = watcher.is_none() || how == How::Poll;
        Self { watcher, how, shared, watched: HashSet::new(), poll }
    }

    /// 폴더마다 하나씩 살펴야 하는지
    pub fn by_folder(&self) -> bool {
        self.how != How::Deep
    }

    /// 다시 읽기 시작한다. 이 뒤의 변경은 새로 알린다.
    pub fn taken(&self, d: &Dirty) {
        lock(&self.shared).told.remove(d);
    }

    /// 살필 워크트리를 정한다
    pub fn roots(&mut self, roots: &[PathBuf]) {
        let common = {
            let mut s = lock(&self.shared);
            s.gits = roots.iter().filter_map(|r| Some((git_dir(r)?, r.clone()))).collect();
            s.roots = roots.iter().cloned().collect();
            s.common.clone()
        };
        if self.by_folder() {
            // git이 아는 폴더만 고른다
            self.add(&common, false);
            for d in ["refs", "logs", "modules"] {
                self.add(&common.join(d), true);
            }
            self.add(&common.join("worktrees"), false);
            let gits: Vec<PathBuf> = lock(&self.shared).gits.keys().cloned().collect();
            for d in gits {
                self.add(&d, false);
            }
        } else {
            let mut all: Vec<&Path> = roots.iter().map(PathBuf::as_path).chain([common.as_path()]).collect();
            all.sort();
            let mut last: Option<&Path> = None;
            for r in all {
                if last.is_none_or(|l| !r.starts_with(l)) {
                    self.add(r, true);
                    last = Some(r);
                }
            }
        }
        let gone: Vec<PathBuf> = self.watched.iter().filter(|p| !p.exists()).cloned().collect();
        for p in gone {
            self.watched.remove(&p);
            if let Some(w) = &mut self.watcher {
                let _ = w.unwatch(&p);
            }
        }
    }

    /// 파일이 들어 있는 폴더를 하나씩 살핀다. 새로 살피기 시작한 폴더가 있으면 참
    pub fn files<'a>(&mut self, root: &Path, files: impl Iterator<Item = &'a str>) -> bool {
        let mut dirs: HashSet<&Path> = HashSet::from([Path::new("")]);
        for f in files {
            for d in Path::new(f).ancestors().skip(1) {
                if !dirs.insert(d) {
                    break;
                }
            }
        }
        let mut new = false;
        for d in dirs {
            new |= self.add(&root.join(d), false);
        }
        new
    }

    fn add(&mut self, p: &Path, deep: bool) -> bool {
        // 붙어 있던 폴더가 지워졌다 다시 생기면 새로 살펴야 한다
        if self.watched.contains(p) || !p.is_dir() {
            return false;
        }
        let Some(w) = &mut self.watcher else { return false };
        let mode = if deep { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive };
        match w.watch(p, mode) {
            Ok(()) => {
                self.watched.insert(p.into());
                true
            }
            Err(_) => {
                self.poll = true;
                false
            }
        }
    }
}

fn windows_drive(p: &Path) -> bool {
    let mut c = p.iter();
    c.next();
    c.next().is_some_and(|c| c == "mnt") && c.next().is_some_and(|d| d.len() == 1)
}

fn git_dir(root: &Path) -> Option<PathBuf> {
    let g = root.join(".git");
    if g.is_dir() {
        return Some(git::canon(&g));
    }
    let s = std::fs::read_to_string(g).ok()?;
    Some(git::canon(&root.join(s.trim().strip_prefix("gitdir:")?.trim())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_traced_to_its_worktree() {
        let s = Shared {
            common: "/r/.git".into(),
            roots: ["/r", "/r/w/a"].map(PathBuf::from).into(),
            gits: [("/r/.git", "/r"), ("/r/.git/worktrees/a", "/r/w/a")].map(|(k, v)| (k.into(), v.into())).into(),
            told: HashSet::new(),
        };
        let tree = |p: &str| Some(Dirty::Tree(p.into()));
        for (p, want) in [
            ("/r/w/a/src/x.py", tree("/r/w/a")),
            ("/r/w/new/x.py", tree("/r")),
            ("/r/.git/index", tree("/r")),
            ("/r/.git/worktrees/a/index", tree("/r/w/a")),
            ("/r/.git/worktrees/a/index.lock", None),
            ("/r/.git/worktrees/a/HEAD", Some(Dirty::Repo)),
            ("/r/.git/worktrees/b", Some(Dirty::Repo)),
            ("/r/.git/refs/stash", Some(Dirty::Repo)),
            ("/r/.git/modules/kit/index", tree("/r")),
            ("/r/.git/worktrees/a/modules/kit/HEAD", tree("/r/w/a")),
            ("/r/.git/objects/12/34", None),
            ("/r/w/a/uv.lock", tree("/r/w/a")),
            ("/r/sub/.git/index", None),
            ("/other", None),
        ] {
            assert_eq!(s.which(Path::new(p)), want, "{p}");
        }
    }

    #[test]
    fn each_system_gets_its_way_of_watching() {
        for (linux, p, want) in [
            (false, "/r/.git", How::Deep),
            (true, "/home/me/r/.git", How::Folders),
            (true, "/mnt/c/r/.git", How::Poll),
            (true, "/mnt/data/r/.git", How::Folders),
        ] {
            assert_eq!(pick(linux, Path::new(p)), want, "{p}");
        }
        assert!(Watch::new(Path::new("/r"), How::Poll, |_| {}).poll);
        assert!(!Watch::new(Path::new("/r"), How::Folders, |_| {}).poll);
    }

    #[test]
    fn a_change_is_told_once_until_it_is_taken() {
        let mut s = Shared { roots: [PathBuf::from("/r")].into(), common: "/r/.git".into(), ..Default::default() };
        let e = |k| Event::new(k).add_path("/r/a.py".into()).add_path("/r/b.py".into());
        let any = EventKind::Any;
        assert_eq!(s.hear(&e(EventKind::Access(notify::event::AccessKind::Any))), []);
        assert_eq!(s.hear(&e(any)), [Dirty::Tree("/r".into())]);
        assert_eq!(s.hear(&e(any)), []);
        let mut w = Watch::new(Path::new("/r/.git"), How::Deep, |_| {});
        w.shared = Arc::new(Mutex::new(s));
        w.taken(&Dirty::Tree("/r".into()));
        assert_eq!(lock(&w.shared).hear(&e(any)), [Dirty::Tree("/r".into())]);
    }

    /// 살필 수 있는 폴더 수를 넘긴 리눅스처럼 모두 거절한다
    struct Full;

    impl Watcher for Full {
        fn new<F: notify::EventHandler>(_: F, _: notify::Config) -> notify::Result<Self> {
            Ok(Full)
        }
        fn watch(&mut self, _: &Path, _: RecursiveMode) -> notify::Result<()> {
            Err(notify::Error::new(notify::ErrorKind::MaxFilesWatch))
        }
        fn unwatch(&mut self, _: &Path) -> notify::Result<()> {
            Ok(())
        }
        fn kind() -> notify::WatcherKind {
            notify::WatcherKind::NullWatcher
        }
    }

    #[test]
    fn a_refused_watch_falls_back_to_reading_again() {
        let d = tempfile::tempdir().unwrap();
        let mut w = Watch::new(d.path(), How::Folders, |_| {});
        w.watcher = Some(Box::new(Full::new(|_| {}, notify::Config::default()).unwrap()));
        assert!(!w.files(d.path(), ["a.py"].into_iter()));
        assert!(w.poll);
        // 없어진 폴더는 더 살피지 않는다
        w.watched.insert(d.path().join("gone"));
        w.roots(&[]);
        assert!(w.watched.is_empty());
        assert_eq!(Full::kind(), notify::WatcherKind::NullWatcher);
        w.watcher = None;
        assert!(!w.files(d.path(), ["a.py"].into_iter()));
    }

    #[test]
    fn folders_are_watched_one_by_one_and_forgotten_when_gone() {
        let d = tempfile::tempdir().unwrap();
        let root = git::canon(d.path());
        for p in [".git/refs", ".git/worktrees", "src/deep", "docs"] {
            std::fs::create_dir_all(root.join(p)).unwrap();
        }
        let mut w = Watch::new(&root.join(".git"), How::Folders, |_| {});
        w.roots(std::slice::from_ref(&root));
        assert!(w.watched.contains(&root.join(".git/refs")) && !w.watched.contains(&root));
        assert!(w.files(&root, ["src/deep/a.py", "src/deep/b.py", "docs/c.md"].into_iter()));
        for p in ["", "src", "src/deep", "docs"] {
            assert!(w.watched.contains(&root.join(p)), "{p}");
        }
        assert!(!w.files(&root, ["src/deep/a.py"].into_iter()), "이미 살피는 폴더");
        std::fs::remove_dir_all(root.join("docs")).unwrap();
        w.roots(std::slice::from_ref(&root));
        assert!(!w.watched.contains(&root.join("docs")) && w.watched.contains(&root.join("src")));
        // 다시 생기면 새로 살핀다
        std::fs::create_dir(root.join("docs")).unwrap();
        assert!(w.files(&root, ["docs/c.md"].into_iter()));
    }

    /// `feat/one`처럼 폴더 안에 있는 브랜치가 바뀐 것도 안다
    #[test]
    fn a_branch_in_a_folder_is_noticed() {
        let d = tempfile::tempdir().unwrap();
        let common = git::canon(d.path()).join(".git");
        std::fs::create_dir_all(common.join("refs/heads/feat")).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = Watch::new(&common, How::Folders, move |x| drop(tx.send(x)));
        w.roots(&[]);
        std::thread::sleep(std::time::Duration::from_millis(200));
        while rx.try_recv().is_ok() {}
        w.taken(&Dirty::Repo);
        std::fs::write(common.join("refs/heads/feat/one"), "1").unwrap();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)), Ok(Dirty::Repo));
    }

    #[test]
    fn opening_a_file_is_not_heard_but_changing_it_is() {
        let d = tempfile::tempdir().unwrap();
        let f = git::canon(d.path()).join("a.py");
        std::fs::write(&f, "1").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = notify::RecommendedWatcher::new(tx, config()).unwrap();
        w.watch(f.parent().unwrap(), RecursiveMode::NonRecursive).unwrap();
        std::fs::read(&f).unwrap();
        std::fs::write(&f, "2").unwrap();
        let wait = std::time::Duration::from_secs(10);
        let mut heard = vec![];
        while !heard.iter().any(|k| matches!(k, EventKind::Modify(_))) {
            heard.push(rx.recv_timeout(wait).unwrap().unwrap().kind);
        }
        assert!(!heard.iter().any(|k| matches!(k, EventKind::Access(_))), "{heard:?}");
    }
}
