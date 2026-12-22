//! 폴더가 바뀌면 어느 워크트리를 다시 읽을지 알려 준다.

use crate::git;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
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
    watcher: Option<RecommendedWatcher>,
    shared: Arc<Mutex<Shared>>,
    watched: HashSet<PathBuf>,
    /// 알림이 오지 않는 곳이라 시간마다 다시 읽어야 한다
    pub poll: bool,
}

fn lock(s: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watch {
    pub fn new(common: &Path, tell: impl Fn(Dirty) + Send + 'static) -> Self {
        let shared = Arc::new(Mutex::new(Shared { common: common.into(), ..Default::default() }));
        let s = shared.clone();
        let watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            let Ok(e) = e else { return };
            if matches!(e.kind, EventKind::Access(_)) {
                return;
            }
            let mut s = lock(&s);
            for p in &e.paths {
                if let Some(d) = s.which(p)
                    && s.told.insert(d.clone())
                {
                    tell(d);
                }
            }
        });
        // WSL에서 Windows 드라이브(/mnt/c)의 변경은 알림이 오지 않는다
        let poll = watcher.is_err() || cfg!(target_os = "linux") && windows_drive(common);
        Self { watcher: watcher.ok(), shared, watched: HashSet::new(), poll }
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
        if cfg!(target_os = "linux") {
            // 리눅스는 폴더마다 하나씩 살펴야 하므로 git이 아는 폴더만 고른다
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

    /// 리눅스에서 파일이 들어 있는 폴더를 살핀다. 새로 살피기 시작한 폴더가 있으면 참
    pub fn files<'a>(&mut self, root: &Path, files: impl Iterator<Item = &'a str>) -> bool {
        if !cfg!(target_os = "linux") {
            return false;
        }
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
}
