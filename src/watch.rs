//! 폴더가 바뀌면 어느 워크트리를 다시 읽을지 알려 준다.

use crate::git;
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
    #[cfg(target_os = "linux")]
    known: ears::Known,
}

impl Shared {
    /// 새로 알릴 것이면 답한다
    fn fresh(&mut self, d: Option<Dirty>) -> Option<Dirty> {
        d.filter(|d| self.told.insert(d.clone()))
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
    ears: Option<ears::Ears>,
    how: How,
    shared: Arc<Mutex<Shared>>,
    /// 알림이 오지 않는 곳이라 시간마다 다시 읽어야 한다
    pub poll: bool,
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watch {
    pub fn new(common: &Path, how: How, tell: impl Fn(Dirty) + Send + 'static) -> Self {
        let shared = Arc::new(Mutex::new(Shared { common: common.into(), ..Default::default() }));
        let ears = ears::Ears::new(shared.clone(), tell).ok();
        let poll = ears.is_none() || how == How::Poll;
        Self { ears, how, shared, poll }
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
        if let Some(e) = &mut self.ears {
            self.poll |= !e.roots(&common, roots);
        }
    }

    /// 워크트리의 폴더를 살핀다. 그 상태를 읽기 전에 불러야 읽은 뒤에 바뀐 것을 놓치지 않는다.
    /// 알림을 받지 못하면 참, 폴더 목록을 읽지 못하면 `None`
    pub fn tree(watch: &Mutex<Self>, root: &Path) -> Option<bool> {
        {
            let w = watch.lock().unwrap_or_else(PoisonError::into_inner);
            if !w.by_folder() {
                return Some(w.poll);
            }
            let mut s = lock(&w.shared);
            s.roots.insert(root.into());
            s.gits.extend(git_dir(root).map(|g| (g, root.into())));
        }
        let all = git::tracked(root).ok()?;
        let mut w = watch.lock().unwrap_or_else(PoisonError::into_inner);
        if let (Some(e), Some(g)) = (&mut w.ears, git_dir(root)) {
            let ok = e.git(g);
            w.poll |= !ok;
        }
        w.files(root, git::zero(&all));
        Some(w.poll)
    }

    /// 파일이 들어 있는 폴더를 하나씩 살핀다. 새로 살피기 시작한 폴더가 있으면 참
    pub fn files<'a>(&mut self, root: &Path, files: impl Iterator<Item = &'a str>) -> bool {
        let Some(e) = &mut self.ears else { return false };
        let mut dirs: HashSet<&Path> = HashSet::from([Path::new("")]);
        for f in files {
            for d in Path::new(f).ancestors().skip(1) {
                if !dirs.insert(d) {
                    break;
                }
            }
        }
        let (new, ok) = e.folders(root, dirs.into_iter());
        self.poll |= !ok;
        new
    }
}

/// 리눅스는 폴더마다 하나씩 살펴야 하고 그 수가 수만 개다. 폴더의 경로를 들고 있지 않고
/// 커널이 준 번호마다 어느 워크트리인지만 적어 둔다. 이미 살피는지, 지워졌는지도 커널이 안다.
#[cfg(target_os = "linux")]
mod ears {
    use super::{Dirty, Shared, lock};
    use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
    use rustix::fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags};
    use rustix::io::Errno;
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::os::fd::OwnedFd;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub struct Known {
        /// 커널이 준 번호 → `trees`의 자리
        pub folders: HashMap<i32, u32>,
        trees: Vec<PathBuf>,
        /// git 폴더. 참이면 그 아래에 새로 생기는 폴더도 살핀다
        pub gits: HashMap<i32, (PathBuf, bool)>,
    }

    pub struct Ears {
        pub fd: Arc<OwnedFd>,
        stop: Arc<OwnedFd>,
        shared: Arc<Mutex<Shared>>,
    }

    impl Drop for Ears {
        fn drop(&mut self) {
            let _ = rustix::io::write(&self.stop, &1u64.to_ne_bytes());
        }
    }

    impl Ears {
        pub fn new(shared: Arc<Mutex<Shared>>, tell: impl Fn(Dirty) + Send + 'static) -> rustix::io::Result<Self> {
            let fd = Arc::new(inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?);
            let stop = Arc::new(eventfd(0, EventfdFlags::CLOEXEC)?);
            let (f, s, k) = (fd.clone(), stop.clone(), shared.clone());
            std::thread::spawn(move || listen(&f, &s, &k, tell));
            Ok(Self { fd, stop, shared })
        }

        /// git이 아는 폴더만 고른다. 거절당하면 거짓
        pub fn roots(&mut self, common: &Path, _: &[PathBuf]) -> bool {
            let mut all: Vec<(PathBuf, bool)> = vec![(common.into(), false), (common.join("worktrees"), false)];
            all.extend(["refs", "logs", "modules"].map(|d| (common.join(d), true)));
            all.into_iter().fold(true, |ok, (p, deep)| git(&self.fd, &self.shared, p, deep) && ok)
        }

        /// 워크트리마다 따로 있는 git 폴더를 살핀다. 거절당하면 거짓
        pub fn git(&mut self, dir: PathBuf) -> bool {
            git(&self.fd, &self.shared, dir, false)
        }

        /// 새로 살피기 시작한 폴더가 있는지와, 거절당하지 않았는지
        pub fn folders<'a>(&mut self, dir: &Path, all: impl Iterator<Item = &'a Path>) -> (bool, bool) {
            let i = {
                let mut s = lock(&self.shared);
                // 서브모듈은 그것이 든 워크트리로 알린다
                let root = dir.ancestors().find(|a| s.roots.contains(*a)).unwrap_or(dir).to_path_buf();
                let trees = &mut s.known.trees;
                trees.iter().position(|t| *t == root).unwrap_or_else(|| {
                    trees.push(root);
                    trees.len() - 1
                }) as u32
            };
            let (mut new, mut ok) = (false, true);
            for d in all {
                // 번호를 적기 전에 알림이 먼저 처리되지 않게 잠근 채로 살핀다
                let mut s = lock(&self.shared);
                match watch(&self.fd, &dir.join(d)) {
                    Ok(Some(n)) => new |= s.known.folders.insert(n, i) != Some(i),
                    Ok(None) => {}
                    Err(_) => ok = false,
                }
            }
            (new, ok)
        }
    }

    /// 이미 살피는 폴더면 커널이 같은 번호를 준다. 없는 폴더면 `None`
    fn watch(fd: &OwnedFd, p: &Path) -> rustix::io::Result<Option<i32>> {
        // 다른 프로그램이 파일을 읽으려고 열 때는 깨우지 않는다
        let what = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::DELETE_SELF
            | WatchFlags::MODIFY
            | WatchFlags::ATTRIB
            | WatchFlags::MOVE
            | WatchFlags::ONLYDIR;
        match inotify::add_watch(fd, p, what) {
            Ok(n) => Ok(Some(n)),
            Err(Errno::NOENT | Errno::NOTDIR) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn git(fd: &OwnedFd, shared: &Mutex<Shared>, p: PathBuf, deep: bool) -> bool {
        {
            let mut s = lock(shared);
            match watch(fd, &p) {
                Ok(Some(n)) => s.known.gits.insert(n, (p.clone(), deep)),
                Ok(None) => return true,
                Err(_) => return false,
            };
        }
        let mut ok = true;
        for e in std::fs::read_dir(p).ok().filter(|_| deep).into_iter().flatten().flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                ok &= git(fd, shared, e.path(), true);
            }
        }
        ok
    }

    fn listen(fd: &OwnedFd, stop: &OwnedFd, shared: &Mutex<Shared>, tell: impl Fn(Dirty)) {
        let mut buf = [std::mem::MaybeUninit::uninit(); 4096];
        let mut r = Reader::new(fd, &mut buf);
        loop {
            match r.next() {
                Ok(e) => {
                    let name = OsStr::from_bytes(e.file_name().map_or(b"", |n| n.to_bytes()));
                    let (born, all) = hear(&mut lock(shared), e.wd(), e.events(), name);
                    // 알리기 전에 살펴야 그 사이에 생긴 것을 놓치지 않는다
                    if let Some(p) = born {
                        git(fd, shared, p, true);
                    }
                    all.into_iter().for_each(&tell);
                }
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => {
                    let mut on = [PollFd::new(fd, PollFlags::IN), PollFd::new(stop, PollFlags::IN)];
                    let _ = poll(&mut on, None);
                    if !on[1].revents().is_empty() {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
    }

    /// 새로 살펴야 할 git 폴더와 새로 알릴 것
    pub fn hear(s: &mut Shared, n: i32, what: ReadFlags, name: &OsStr) -> (Option<PathBuf>, Vec<Dirty>) {
        if what.contains(ReadFlags::QUEUE_OVERFLOW) {
            // 놓친 알림이 무엇인지 모르므로 모두 다시 읽는다
            let all: Vec<Dirty> = s.roots.iter().cloned().map(Dirty::Tree).chain([Dirty::Repo]).collect();
            return (None, all.into_iter().filter_map(|d| s.fresh(Some(d))).collect());
        }
        if what.contains(ReadFlags::IGNORED) {
            s.known.folders.remove(&n);
            s.known.gits.remove(&n);
            return (None, vec![]);
        }
        if let Some((p, deep)) = s.known.gits.get(&n) {
            let (p, deep) = (if name.is_empty() { p.clone() } else { p.join(name) }, *deep);
            let d = s.which(&p);
            let born =
                deep && what.contains(ReadFlags::ISDIR) && what.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO);
            return (born.then_some(p), s.fresh(d).into_iter().collect());
        }
        let tree = s.known.folders.get(&n).map(|i| &s.known.trees[*i as usize]);
        // 서브모듈처럼 안에 든 저장소의 .git 폴더는 뺀다
        let d = tree.filter(|t| name != ".git" && s.roots.contains(*t)).map(|t| Dirty::Tree(t.clone()));
        (None, s.fresh(d).into_iter().collect())
    }
}

/// 다른 운영체제는 폴더 하나를 살피면 그 아래가 모두 따라온다
#[cfg(not(target_os = "linux"))]
mod ears {
    use super::{Dirty, Shared, lock};
    use notify::{Event, EventKind, EventKindMask, RecursiveMode, Watcher};
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    pub struct Ears {
        watcher: notify::RecommendedWatcher,
        watched: HashSet<PathBuf>,
    }

    impl Ears {
        pub fn new(shared: Arc<Mutex<Shared>>, tell: impl Fn(Dirty) + Send + 'static) -> notify::Result<Self> {
            let hear = move |e: notify::Result<Event>| {
                let Ok(e) = e else { return };
                if matches!(e.kind, EventKind::Access(_)) {
                    return;
                }
                let mut s = lock(&shared);
                for p in &e.paths {
                    let d = s.which(p);
                    s.fresh(d).into_iter().for_each(&tell);
                }
            };
            let config = notify::Config::default().with_event_kinds(EventKindMask::CORE);
            Ok(Self { watcher: notify::RecommendedWatcher::new(hear, config)?, watched: HashSet::new() })
        }

        /// 거절당하면 거짓
        pub fn roots(&mut self, common: &Path, roots: &[PathBuf]) -> bool {
            let gone: Vec<PathBuf> = self.watched.iter().filter(|p| !p.exists()).cloned().collect();
            for p in gone {
                self.watched.remove(&p);
                let _ = self.watcher.unwatch(&p);
            }
            let mut all: Vec<&Path> = roots.iter().map(PathBuf::as_path).chain([common]).collect();
            all.sort();
            let (mut last, mut ok): (Option<&Path>, bool) = (None, true);
            for r in all {
                if last.is_some_and(|l| r.starts_with(l)) {
                    continue;
                }
                last = Some(r);
                if !self.watched.contains(r) && r.is_dir() {
                    match self.watcher.watch(r, RecursiveMode::Recursive) {
                        Ok(()) => drop(self.watched.insert(r.into())),
                        Err(_) => ok = false,
                    }
                }
            }
            ok
        }

        pub fn git(&mut self, _: PathBuf) -> bool {
            true
        }

        pub fn folders<'a>(&mut self, _: &Path, _: impl Iterator<Item = &'a Path>) -> (bool, bool) {
            (false, true)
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
            ..Default::default()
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
        let d = Dirty::Tree("/r".into());
        assert_eq!(s.fresh(None), None);
        assert_eq!(s.fresh(Some(d.clone())), Some(d.clone()));
        assert_eq!(s.fresh(Some(d.clone())), None);
        let mut w = Watch::new(Path::new("/r/.git"), How::Deep, |_| {});
        w.shared = Arc::new(Mutex::new(s));
        w.taken(&d);
        assert_eq!(lock(&w.shared).fresh(Some(d.clone())), Some(d));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_refused_watch_falls_back_to_reading_again() {
        let d = tempfile::tempdir().unwrap();
        let mut w = Watch::new(d.path(), How::Folders, |_| {});
        assert!(w.files(d.path(), ["a.py"].into_iter()) && !w.poll);
        // 살필 수 있는 폴더 수를 넘긴 것처럼 모두 거절한다
        w.ears.as_mut().unwrap().fd = Arc::new(std::fs::File::open(d.path()).unwrap().into());
        assert!(!w.files(d.path(), ["a.py"].into_iter()));
        assert!(w.poll);
        w.ears = None;
        assert!(!w.files(d.path(), ["a.py"].into_iter()));
    }

    #[cfg(target_os = "linux")]
    fn within(what: &str, mut ok: impl FnMut() -> bool) {
        for _ in 0..1000 {
            if ok() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("10초 안에 되지 않음: {what}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn folders_are_watched_one_by_one_and_forgotten_when_gone() {
        let d = tempfile::tempdir().unwrap();
        let root = git::canon(d.path());
        for p in [".git/refs", ".git/worktrees", "src/deep", "docs"] {
            std::fs::create_dir_all(root.join(p)).unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = Watch::new(&root.join(".git"), How::Folders, move |x| drop(tx.send(x)));
        w.roots(std::slice::from_ref(&root));
        let count = |w: &Watch| {
            let s = lock(&w.shared);
            (s.known.folders.len(), s.known.gits.len())
        };
        assert_eq!(count(&w), (0, 3));
        assert!(w.files(&root, ["src/deep/a.py", "src/deep/b.py", "docs/c.md"].into_iter()));
        assert_eq!(count(&w), (4, 3));
        assert!(!w.files(&root, ["src/deep/a.py", "gone/a.py"].into_iter()), "이미 살피는 폴더와 없는 폴더");
        // 서브모듈 안의 폴더는 그것이 든 워크트리로 알린다
        std::fs::create_dir_all(root.join("src/kit/in")).unwrap();
        assert!(w.files(&root.join("src/kit"), ["in/a.py"].into_iter()));
        let tree = Dirty::Tree(root.clone());
        let told = |p: &str| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            while rx.try_recv().is_ok() {}
            w.taken(&tree);
            std::fs::write(root.join(p), "1").unwrap();
            assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)), Ok(tree.clone()), "{p}");
        };
        for p in ["a.py", "src/deep/a.py", "src/kit/in/a.py"] {
            told(p);
        }
        std::fs::remove_dir_all(root.join("docs")).unwrap();
        within("지워진 폴더를 잊음", || count(&w).0 == 5);
        // 다시 생기면 새로 살핀다
        std::fs::create_dir(root.join("docs")).unwrap();
        assert!(w.files(&root, ["docs/c.md"].into_iter()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn missed_notices_read_everything_again() {
        use rustix::fs::inotify::ReadFlags;
        let mut s = Shared { roots: [PathBuf::from("/r")].into(), ..Default::default() };
        let (_, all) = ears::hear(&mut s, -1, ReadFlags::QUEUE_OVERFLOW, "".as_ref());
        assert_eq!(all, [Dirty::Tree("/r".into()), Dirty::Repo]);
        // 번호를 모르는 알림은 버린다
        assert_eq!(ears::hear(&mut s, 7, ReadFlags::MODIFY, "a".as_ref()).1, []);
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
        // 나중에 생긴 폴더 안도 같다
        for p in ["refs/heads/fix/deep", "refs/heads/fix/deep/two"] {
            std::thread::sleep(std::time::Duration::from_millis(200));
            while rx.try_recv().is_ok() {}
            w.taken(&Dirty::Repo);
            let p = common.join(p);
            if p.ends_with("two") {
                std::fs::write(p, "2").unwrap()
            } else {
                std::fs::create_dir_all(p).unwrap()
            }
            assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)), Ok(Dirty::Repo));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn opening_a_file_is_not_heard_but_changing_it_is() {
        let d = tempfile::tempdir().unwrap();
        let root = git::canon(d.path());
        std::fs::write(root.join("a.py"), "1").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut w = Watch::new(&root.join(".git"), How::Folders, move |x| drop(tx.send(x)));
        w.roots(std::slice::from_ref(&root));
        w.files(&root, ["a.py"].into_iter());
        std::fs::read(root.join("a.py")).unwrap();
        assert!(rx.recv_timeout(std::time::Duration::from_millis(300)).is_err());
        std::fs::write(root.join("a.py"), "2").unwrap();
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(10)), Ok(Dirty::Tree(root)));
    }
}
