//! 설치된 git을 읽기 전용으로 부르고 답을 해석한다.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::UNIX_EPOCH;

pub type Res<T> = Result<T, String>;

/// 부를 git. macOS의 /usr/bin/git은 부를 때마다 진짜 git을 다시 찾아 두 배 넘게 걸리므로
/// 한 번만 묻고 진짜 git을 바로 부른다
pub fn program() -> &'static Path {
    static GIT: OnceLock<PathBuf> = OnceLock::new();
    GIT.get_or_init(|| {
        let real = cfg!(target_os = "macos").then(|| Command::new("git").arg("--exec-path").output().ok()).flatten();
        real.map(|o| Path::new(text(o.stdout).trim_end()).join("git"))
            .filter(|p| p.is_absolute() && p.is_file())
            .unwrap_or_else(|| "git".into())
    })
}

/// git에 넘길 명령. 저장소의 잠금 파일을 만들지 않게 해 에이전트의 작업을 방해하지 않는다.
pub fn command(dir: &Path) -> Command {
    let mut c = Command::new(program());
    // fsmonitor가 켜져 있으면 상태를 볼 때마다 워크트리마다 감시 프로그램이 새로 뜬다
    c.args(["-c", "core.fsmonitor=false", "-c", "log.showSignature=false"])
        .current_dir(dir)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    // git 훅이나 다른 git 명령 안에서 실행되면 이 값들이 엉뚱한 저장소를 가리킨다
    for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_PREFIX", "GIT_COMMON_DIR"] {
        c.env_remove(k);
    }
    c
}

pub fn run(dir: &Path, args: &[&str]) -> Res<Vec<u8>> {
    let o = command(dir).args(args).output().map_err(|e| failed(dir, &e))?;
    if o.status.success() {
        return Ok(o.stdout);
    }
    let e = String::from_utf8_lossy(&o.stderr);
    Err(e.lines().next().unwrap_or("git이 이유 없이 실패했습니다").to_string())
}

/// git을 켜지 못한 이유
fn failed(dir: &Path, e: &std::io::Error) -> String {
    if dir.is_dir() {
        format!("git을 실행하지 못했습니다: {e}")
    } else {
        format!("{} 폴더가 없습니다", dir.display())
    }
}

fn text(b: Vec<u8>) -> String {
    String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

pub fn line(dir: &Path, args: &[&str]) -> Res<String> {
    Ok(text(run(dir, args)?).trim_end().to_string())
}

/// NUL로 끝나는 항목들
pub fn zero(s: &str) -> impl Iterator<Item = &str> {
    s.split('\0').filter(|x| !x.is_empty())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    /// 메인 폴더. 메인 폴더가 없는 bare 저장소면 저장소 폴더
    pub dir: PathBuf,
    /// 워크트리들이 함께 쓰는 .git 폴더
    pub common: PathBuf,
    pub name: String,
}

pub fn open(at: &Path) -> Res<Repo> {
    if !at.is_dir() {
        return Err(format!("{} 폴더가 없습니다", at.display()));
    }
    let common = line(at, &["rev-parse", "--git-common-dir"])
        .map_err(|_| format!("{}은(는) git 저장소가 아닙니다", at.display()))?;
    let common = canon(&at.join(common));
    let list = worktrees(at)?;
    let dir = list.first().map_or_else(|| at.to_path_buf(), |w| w.path.clone());
    let name = base_name(&dir).trim_end_matches(".git").to_string();
    Ok(Repo { dir, common, name })
}

/// 심볼릭 링크를 푼 경로. Windows의 `\\?\` 앞부분은 git과 ty가 모르므로 뗀다.
pub fn canon(p: &Path) -> PathBuf {
    short(p.canonicalize().unwrap_or_else(|_| p.to_path_buf()))
}

fn short(c: PathBuf) -> PathBuf {
    match c.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
        Some(s) if !s.starts_with("UNC") => PathBuf::from(s),
        _ => c,
    }
}

pub fn base_name(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Worktree {
    pub path: PathBuf,
    /// 목록에 보이는 이름
    pub name: String,
    pub head: String,
    pub branch: Option<String>,
    pub main: bool,
    pub bare: bool,
    pub status: Option<Status>,
    /// 폴더를 살피기 시작한 때의 커밋
    pub watched: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub files: Vec<Change>,
    /// 색인에는 있지만 폴더에는 없는 파일
    pub gone: Vec<String>,
    /// 마지막으로 고친 시각. 고친 파일이 없으면 마지막 커밋 시각 (나노초)
    pub nanos: u64,
    /// 폴더가 지워졌거나 읽지 못한 이유
    pub error: Option<String>,
}

pub fn worktrees(dir: &Path) -> Res<Vec<Worktree>> {
    // -z는 2.36부터 있다. 그 전 버전은 줄로 나뉜 답을 준다
    let out = run(dir, &["worktree", "list", "--porcelain", "-z"])
        .or_else(|_| run(dir, &["worktree", "list", "--porcelain"]))?;
    let mut list = parse_worktrees(&text(out));
    short_names(&mut list);
    Ok(list)
}

pub fn parse_worktrees(s: &str) -> Vec<Worktree> {
    let sep = if s.contains('\0') { '\0' } else { '\n' };
    let mut out: Vec<Worktree> = vec![];
    for l in s.split(sep) {
        let (k, v) = l.split_once(' ').unwrap_or((l, ""));
        if k == "worktree" {
            out.push(Worktree { path: PathBuf::from(v), main: out.is_empty(), ..Default::default() });
        } else if let Some(w) = out.last_mut() {
            match k {
                "HEAD" if v.bytes().any(|b| b != b'0') => w.head = v.to_string(),
                "branch" => w.branch = Some(v.strip_prefix("refs/heads/").unwrap_or(v).to_string()),
                "bare" => w.bare = true,
                _ => {}
            }
        }
    }
    out
}

/// 에이전트가 붙인 긴 16진수 이름은 앞 8자리만 보인다. 이름이 겹치면 윗폴더를 붙여 구분한다.
fn short_names(list: &mut [Worktree]) {
    let short = |full: &str| {
        let hex = full.bytes().rev().take_while(u8::is_ascii_hexdigit).count();
        let head = full.len() - hex;
        if hex > 12 && (head == 0 || full[..head].ends_with(['-', '_', '.'])) {
            full[..head + 8].to_string()
        } else {
            full.to_string()
        }
    };
    let full: Vec<String> = list.iter().map(|w| base_name(&w.path)).collect();
    let mut n: HashMap<String, usize> = HashMap::new();
    let mut m: HashMap<&str, usize> = HashMap::new();
    for f in &full {
        *n.entry(short(f)).or_default() += 1;
        *m.entry(f).or_default() += 1;
    }
    for (w, f) in list.iter_mut().zip(&full) {
        w.name = if n[&short(f)] == 1 {
            short(f)
        } else if m[f.as_str()] == 1 || w.main {
            f.clone()
        } else {
            format!("{}/{f}", w.path.parent().map(base_name).unwrap_or_default())
        };
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// 비교하는 한쪽 내용이 있는 곳
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    None,
    Blob(String),
    /// 워크트리에 있는 파일. 고친 시각과 크기로 달라졌는지 안다
    Disk {
        time: u64,
        len: u64,
    },
    Submodule(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Change {
    pub path: String,
    pub old: Option<String>,
    pub kind: Kind,
    /// 더하고 뺀 줄 수. 아직 세지 않았거나 글자 파일이 아니면 None
    pub lines: Option<(u32, u32)>,
    pub a: Side,
    pub b: Side,
}

/// 파일의 지금 상태를 값 하나로 나타낸다. 없는 파일이면 None
pub fn disk(dir: &Path, path: &str) -> Side {
    match dir.join(path).symlink_metadata() {
        Ok(m) if m.is_dir() => Side::Submodule(head_of(&dir.join(path))),
        Ok(m) => Side::Disk { time: mtime(&m), len: m.len() },
        Err(_) => Side::None,
    }
}

/// 서브모듈이 지금 있는 커밋. 받지 않은 폴더에서 물으면 바깥 저장소의 커밋이 나오므로 묻지 않는다
fn head_of(dir: &Path) -> String {
    if dir.join(".git").exists() { line(dir, &["rev-parse", "HEAD"]).unwrap_or_default() } else { String::new() }
}

fn mtime(m: &std::fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64)
}

/// 커밋하지 않은 변경. 새 파일도 넣는다. 줄 수는 `count`가 따로 센다.
pub fn status(dir: &Path) -> Res<Vec<Change>> {
    Ok(changes(dir)?.0)
}

/// 커밋하지 않은 변경과, 색인에는 있지만 폴더에는 없는 파일
fn changes(dir: &Path) -> Res<(Vec<Change>, Vec<String>)> {
    let out = run(dir, &["status", "--porcelain=v2", "-z", "--untracked-files=all", "--find-renames"])?;
    let (mut list, mut gone) = parse_status(&text(out));
    on_disk(dir, &mut list, &mut gone);
    list.sort_by(|a, b| order(&a.path, &b.path));
    Ok((list, gone))
}

/// 고친 파일의 지금 상태를 채운다
fn on_disk(dir: &Path, list: &mut Vec<Change>, gone: &mut Vec<String>) {
    list.retain_mut(|c| {
        if c.kind != Kind::Deleted {
            c.b = disk(dir, &c.path);
            // 목록을 받은 사이에 지워진 파일
            if c.b == Side::None {
                gone.push(c.path.clone());
                return false;
            }
        }
        true
    });
}

fn parse_status(s: &str) -> (Vec<Change>, Vec<String>) {
    let (mut out, mut lost): (Vec<Change>, Vec<String>) = (vec![], vec![]);
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut it = s.split('\0');
    let none = Side::Disk { time: 0, len: 0 };
    while let Some(e) = it.next() {
        let mut push = |c: Change| {
            // 색인에서만 뺀 파일은 삭제와 새 파일로 두 번 나온다. 내용이 바뀐 한 파일로 본다
            if let Some(&i) = at.get(&c.path) {
                let o: &mut Change = &mut out[i];
                if o.kind == Kind::Deleted && c.kind == Kind::Added {
                    (o.kind, o.b) = (Kind::Modified, c.b);
                }
                return;
            }
            at.insert(c.path.clone(), out.len());
            out.push(c);
        };
        match e.as_bytes().first() {
            Some(b'?') => {
                // 끝이 /이면 안에 든 다른 저장소나 워크트리다
                let p = &e[2..];
                if !p.ends_with('/') {
                    push(Change {
                        path: p.into(),
                        old: None,
                        kind: Kind::Added,
                        lines: None,
                        a: Side::None,
                        b: none.clone(),
                    });
                }
            }
            Some(b'1' | b'2') => {
                let two = e.starts_with('2');
                let f: Vec<&str> = e.splitn(if two { 10 } else { 9 }, ' ').collect();
                let (xy, sub, mode, hash, path) = (f[1], f[2], f[3], f[6], f[f.len() - 1]);
                let old = if two { it.next() } else { None };
                let gone = xy.ends_with('D') || xy == "D.";
                if xy.ends_with('D') {
                    lost.push(path.into());
                }
                let new = mode == "000000" && !two;
                if new && gone {
                    continue;
                }
                // C는 복사다. 원래 파일이 그대로 있으므로 새 파일로 본다
                let copy = two && f[8].starts_with('C');
                let kind = if gone {
                    Kind::Deleted
                } else if new || copy {
                    Kind::Added
                } else if two {
                    Kind::Renamed
                } else {
                    Kind::Modified
                };
                let subm = sub.starts_with('S');
                let a = match kind {
                    Kind::Added => Side::None,
                    _ if subm => Side::Submodule(hash.into()),
                    _ => Side::Blob(hash.into()),
                };
                let b = match kind {
                    Kind::Deleted => Side::None,
                    _ if subm => Side::Submodule(f[7].into()),
                    _ => none.clone(),
                };
                // 이름을 바꾼 뒤 지웠으면 원래 이름이 지워진 것이다
                let (path, old) = match (gone, old) {
                    (true, Some(o)) => (o, None),
                    (_, o) if kind == Kind::Renamed => (path, o),
                    _ => (path, None),
                };
                push(Change { path: path.into(), old: old.map(Into::into), kind, lines: None, a, b });
            }
            Some(b'u') => {
                // 병합 충돌. 내 쪽(stage 2)과 지금 파일을 비교한다
                let f: Vec<&str> = e.splitn(11, ' ').collect();
                let a = if f[8].bytes().all(|b| b == b'0') { Side::None } else { Side::Blob(f[8].into()) };
                let kind = if a == Side::None { Kind::Added } else { Kind::Modified };
                push(Change { path: f[10].into(), old: None, kind, lines: None, a, b: none.clone() });
            }
            _ => {}
        }
    }
    (out, lost)
}

/// 고친 파일과 그 시각 중 가장 늦은 것을 구한다
pub fn summary(dir: &Path, head: &str) -> Status {
    let (files, gone) = match changes(dir) {
        Ok(f) => f,
        Err(e) => return Status { error: Some(e), ..Default::default() },
    };
    let mut nanos = 0;
    for c in &files {
        nanos = nanos.max(match c.b {
            Side::Disk { time, .. } => time,
            // 지운 파일은 시각이 없으므로 들어 있던 폴더의 시각을 쓴다
            _ => dir.join(&c.path).parent().and_then(|p| p.metadata().ok()).map_or(0, |m| mtime(&m)),
        });
    }
    if nanos == 0 && !head.is_empty() {
        let secs = line(dir, &["show", "-s", "--format=%ct", head]).ok().and_then(|t| t.parse::<u64>().ok());
        nanos = secs.unwrap_or(0) * 1_000_000_000;
    }
    Status { files, gone, nanos, error: None }
}

impl Status {
    /// 마지막으로 고친 시각의 초
    pub fn time(&self) -> i64 {
        (self.nanos / 1_000_000_000) as i64
    }
}

/// 아직 줄 수를 모르는 파일의 줄 수를 채운다
pub fn count(dir: &Path, head: &str, list: &mut [Change]) {
    let base = if head.is_empty() { empty_tree(dir) } else { head.to_string() };
    let mut args = DIFF.to_vec();
    args.extend(["--raw", "--numstat", &base, "--"]);
    let (now, n) = run(dir, &args).map(|o| parse_diff(&text(o))).unwrap_or_default();
    let out: HashSet<&str> = now.iter().filter(|c| c.kind == Kind::Deleted).map(|c| c.path.as_str()).collect();
    for c in list {
        c.lines = match n.get(&c.path) {
            _ if c.kind == Kind::Modified && out.contains(c.path.as_str()) => recount(dir, &base, &c.path),
            Some(n) => *n,
            None if c.kind == Kind::Added => disk_lines(&dir.join(&c.path)).map(|n| (n, 0)),
            None => c.lines,
        };
    }
}

/// 색인에서는 빠졌지만 폴더에 남은 파일의 줄 수. git은 지운 파일로 세므로 지금 파일과 따로 비교한다
fn recount(dir: &Path, from: &str, path: &str) -> Option<(u32, u32)> {
    let old = format!("{from}:{path}");
    let mut args = DIFF.to_vec();
    args.extend(["--numstat", &old, "--", path]);
    let n = parse_diff(&text(run(dir, &args).ok()?)).1;
    // 내용이 같으면 답이 비어 있다
    n.into_values().next().unwrap_or(Some((0, 0)))
}

/// 글자 파일의 줄 수
fn disk_lines(p: &Path) -> Option<u32> {
    if p.symlink_metadata().ok()?.is_symlink() {
        return Some(1);
    }
    let b = std::fs::read(p).ok()?;
    (!binary(&b)).then(|| {
        (b.iter().filter(|&&c| c == b'\n').count() + usize::from(b.last().is_some_and(|&c| c != b'\n'))) as u32
    })
}

/// git과 같은 기준: 앞쪽 8000바이트 안에 NUL이 있으면 글자 파일이 아니다
pub fn binary(b: &[u8]) -> bool {
    b[..b.len().min(8000)].contains(&0)
}

const DIFF: [&str; 8] =
    ["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--histogram", "-M", "-z", "--ignore-submodules=dirty"];

type Lines = HashMap<String, Option<(u32, u32)>>;

/// `git diff --raw --numstat -z`의 답
pub fn parse_diff(s: &str) -> (Vec<Change>, Lines) {
    let (mut list, mut n): (Vec<Change>, Lines) = (vec![], HashMap::new());
    let mut it = s.split('\0');
    while let Some(e) = it.next() {
        if let Some(r) = e.strip_prefix(':') {
            let f: Vec<&str> = r.split(' ').collect();
            let (Some(&[ma, mb, ha, hb, st]), Some(p)) = (f.get(..5).and_then(|f| f.first_chunk()), it.next()) else {
                break;
            };
            let side = |mode: &str, h: &str| match mode {
                "000000" => Side::None,
                "160000" => Side::Submodule(h.into()),
                _ if h.bytes().all(|b| b == b'0') => Side::Disk { time: 0, len: 0 },
                _ => Side::Blob(h.into()),
            };
            let (a, b) = (side(ma, ha), side(mb, hb));
            let kind = match st.as_bytes()[0] {
                b'A' => Kind::Added,
                b'D' => Kind::Deleted,
                b'R' => Kind::Renamed,
                _ => Kind::Modified,
            };
            let two = matches!(st.as_bytes()[0], b'R' | b'C');
            let (path, old) = if two { (it.next().unwrap_or(p), Some(p.to_string())) } else { (p, None) };
            // 충돌한 파일은 U와 M으로 두 번 나온다
            if st == "U" {
                continue;
            }
            list.push(Change { path: path.into(), old, kind, lines: None, a, b });
        } else if let Some((a, r)) = e.split_once('\t')
            && let Some((d, p)) = r.split_once('\t')
        {
            let v = a.parse().ok().zip(d.parse().ok());
            let p = if p.is_empty() {
                it.next();
                it.next().unwrap_or("")
            } else {
                p
            };
            n.insert(p.to_string(), v);
        }
    }
    for c in &mut list {
        c.lines = n.get(&c.path).copied().flatten();
    }
    (list, n)
}

fn empty_tree(dir: &Path) -> String {
    let sha256 = line(dir, &["rev-parse", "--show-object-format"]).is_ok_and(|f| f == "sha256");
    if sha256 {
        "6ef19b41225c5369f1c104d45d8d85efa9b057b53b14b4b9b939dd74decc5321".into()
    } else {
        "4b825dc642cb6eb9a060e54bf8d69288fbee4904".into()
    }
}

/// `from`부터 `to`까지의 변경. `to`가 없으면 워크트리의 지금 상태까지이고 새 파일도 넣는다.
pub fn diff(dir: &Path, from: &str, to: Option<&str>) -> Res<Vec<Change>> {
    let mut args = DIFF.to_vec();
    args.extend(["--raw", "--no-abbrev", "--numstat", from]);
    args.extend(to);
    args.push("--");
    let mut list = parse_diff(&text(run(dir, &args)?)).0;
    if to.is_none() {
        let new = text(run(dir, &["ls-files", "-z", "--others", "--exclude-standard"])?);
        let at: HashMap<String, usize> = list.iter().enumerate().map(|(i, c)| (c.path.clone(), i)).collect();
        for p in zero(&new).filter(|p| !p.ends_with('/')) {
            match at.get(p) {
                // 기준에는 있고 지금은 색인에서 빠진 파일
                Some(&i) => {
                    (list[i].kind, list[i].b, list[i].lines) = (Kind::Modified, disk(dir, p), recount(dir, from, p))
                }
                None => list.push(Change {
                    path: p.into(),
                    old: None,
                    kind: Kind::Added,
                    lines: disk_lines(&dir.join(p)).map(|n| (n, 0)),
                    a: Side::None,
                    b: Side::None,
                }),
            }
        }
        for c in &mut list {
            if c.kind != Kind::Deleted {
                c.b = disk(dir, &c.path);
            }
        }
        list.retain(|c| c.kind == Kind::Deleted || c.b != Side::None);
    }
    list.sort_by(|a, b| order(&a.path, &b.path));
    Ok(list)
}

/// 폴더를 파일보다 먼저 두는 순서
pub fn order(a: &str, b: &str) -> std::cmp::Ordering {
    // 파일이 수만 개라 처음 달라지는 자리를 바이트로 바로 찾고, 그 자리의 이름만 견준다
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let from = a[..same].iter().rposition(|c| *c == b'/').map_or(0, |i| i + 1);
    let name = |p: &'_ [u8]| p[from..].iter().position(|c| *c == b'/').map_or((true, p.len()), |n| (false, from + n));
    let ((x, i), (y, j)) = (name(a), name(b));
    x.cmp(&y).then_with(|| a[from..i].cmp(&b[from..j]))
}

/// 커밋 하나의 변경. 병합 커밋은 첫 부모와 비교한다.
pub fn commit_diff(dir: &Path, hash: &str) -> Res<Vec<Change>> {
    let p = line(dir, &["rev-list", "--parents", "-n1", hash, "--"])?;
    let from = p.split(' ').nth(1).map_or_else(|| empty_tree(dir), Into::into);
    diff(dir, &from, Some(hash))
}

/// stash에 넣어 둔 변경. 새 파일은 세 번째 부모에 따로 들어 있다.
pub fn stash_diff(dir: &Path, hash: &str) -> Res<Vec<Change>> {
    let p = line(dir, &["rev-list", "--parents", "-n1", hash, "--"])?;
    let p: Vec<&str> = p.split(' ').collect();
    let mut list = diff(dir, p.get(1).ok_or("stash의 시작 커밋을 찾지 못했습니다")?, Some(hash))?;
    if let Some(new) = p.get(3) {
        list.extend(diff(dir, &empty_tree(dir), Some(new))?);
        list.sort_by(|a, b| order(&a.path, &b.path));
    }
    Ok(list)
}

/// 경로 목록. 파일이 수만 개라 글자를 한 덩어리로 이어 두고 끝나는 자리만 적는다
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Paths {
    text: Box<str>,
    ends: Box<[u32]>,
}

impl Paths {
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        let mut from = 0;
        self.ends.iter().map(move |&end| &self.text[std::mem::replace(&mut from, end as usize)..end as usize])
    }

    pub fn len(&self) -> usize {
        self.ends.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }
}

impl<'a> FromIterator<&'a str> for Paths {
    fn from_iter<I: IntoIterator<Item = &'a str>>(all: I) -> Self {
        let mut text = String::new();
        let ends = all.into_iter().map(|p| {
            text.push_str(p);
            text.len() as u32
        });
        let ends = ends.collect();
        Self { text: text.into(), ends }
    }
}

/// git이 관리하는 파일을 `zero`로 읽을 글자로 답한다. 폴더를 뒤지지 않아 `files`보다 열 배쯤 빠르다
pub fn tracked(dir: &Path) -> Res<String> {
    Ok(text(run(dir, &["ls-files", "-z", "--cached"])?))
}

/// 읽을 수 있는 모든 파일을 이미 읽은 상태로 알아낸다. 폴더를 뒤지지 않아 `files`보다 열 배쯤 빠르다
pub fn listed(dir: &Path, s: &Status) -> Res<Paths> {
    let known = tracked(dir)?;
    let gone: HashSet<&str> = s.gone.iter().map(String::as_str).collect();
    let new = s.files.iter().filter(|c| c.kind != Kind::Deleted).map(|c| c.path.as_str());
    Ok(sorted(zero(&known).filter(|p| !gone.contains(p)).chain(new).collect()))
}

fn sorted(mut list: Vec<&str>) -> Paths {
    list.sort_by(|a, b| order(a, b));
    list.dedup();
    list.into_iter().collect()
}

/// 읽을 수 있는 모든 파일. `rev`가 없으면 워크트리의 지금 파일이고, 새 파일은 넣고 지운 파일은 뺀다.
pub fn files(dir: &Path, rev: Option<&str>) -> Res<Paths> {
    let out = match rev {
        Some(r) => run(dir, &["ls-tree", "-r", "-z", "--name-only", "--full-tree", r])?,
        None => run(dir, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?,
    };
    let gone = if rev.is_none() { text(run(dir, &["ls-files", "-z", "--deleted"])?) } else { String::new() };
    let gone: HashSet<&str> = zero(&gone).collect();
    let out = text(out);
    Ok(sorted(zero(&out).filter(|p| !p.ends_with('/') && !gone.contains(p)).collect()))
}

/// 커밋에 있는 모든 파일의 경로와 내용의 해시
pub fn tree(dir: &Path, rev: &str) -> Res<Vec<(String, String)>> {
    let out = text(run(dir, &["ls-tree", "-r", "-z", "--full-tree", rev])?);
    // 모드 blob 해시\t경로. 서브모듈은 blob이 아니라 commit이다
    let file = |e: &str| {
        let (head, path) = e.split_once('\t')?;
        Some((path.to_string(), head.split_once(" blob ")?.1.to_string()))
    };
    let mut list: Vec<_> = zero(&out).filter_map(file).collect();
    list.sort_by(|a, b| order(&a.0, &b.0));
    Ok(list)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RefKind {
    Local,
    Remote,
    Tag,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    pub kind: RefKind,
    pub name: String,
    pub hash: String,
    pub time: i64,
    /// 기준 브랜치보다 앞서고 뒤처진 커밋 수
    pub ahead: Option<(u32, u32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stash {
    pub name: String,
    pub hash: String,
    pub base: String,
    pub time: i64,
    pub subject: String,
    pub files: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Submodule {
    pub path: String,
    pub hash: String,
    /// 파일을 받아 와 읽을 수 있는지
    pub ready: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refs {
    pub refs: Vec<Ref>,
    pub stash: Vec<Stash>,
    pub subs: Vec<Submodule>,
}

impl Refs {
    pub fn of(&self, k: RefKind) -> impl Iterator<Item = &Ref> {
        self.refs.iter().filter(move |r| r.kind == k)
    }

    /// 전체 diff의 기준으로 늘 보여 주는 이름. 앞에 있는 것이 처음 기준이다.
    pub fn bases(&self) -> Vec<String> {
        let has = |n: &str| self.refs.iter().any(|r| r.kind != RefKind::Tag && branch_name(r) == n);
        ["staging", "main", "master"].into_iter().filter(|n| has(n)).map(Into::into).collect()
    }

    /// 이름이 같은 로컬과 원격 브랜치를 하나로 합친 목록. 최근에 커밋한 것이 앞에 온다
    pub fn branches(&self) -> Vec<Branch> {
        let mut out: Vec<Branch> = vec![];
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for r in self.refs.iter().filter(|r| r.kind != RefKind::Tag) {
            let name = branch_name(r);
            let i = *seen.entry(name).or_insert_with(|| {
                out.push(Branch { name: name.into(), places: vec![], time: 0 });
                out.len() - 1
            });
            match r.kind {
                RefKind::Remote => out[i].places.push(r.name.split_once('/').map_or(&*r.name, |x| x.0).into()),
                _ => out[i].places.insert(0, "로컬".into()),
            }
            out[i].time = out[i].time.max(r.time);
        }
        out.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// 이름이 같은 로컬과 원격 브랜치의 커밋들
    pub fn tips(&self, name: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .refs
            .iter()
            .filter(|r| r.kind != RefKind::Tag && branch_name(r) == name)
            .map(|r| r.hash.clone())
            .collect();
        v.dedup();
        v
    }
}

/// 이름이 같은 로컬과 원격 브랜치
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub name: String,
    /// `로컬`이나 origin 같은 원격의 이름
    pub places: Vec<String>,
    /// 마지막 커밋의 시각
    pub time: i64,
}

/// origin/main이면 main
pub fn branch_name(r: &Ref) -> &str {
    match r.kind {
        RefKind::Remote => r.name.split_once('/').map_or(&r.name, |x| x.1),
        _ => &r.name,
    }
}

pub fn refs(dir: &Path) -> Res<Refs> {
    const F: &str = "--format=%(refname)%1f%(objectname)%1f%(*objectname)%1f%(creatordate:unix)%1f%(symref)%00";
    let out = text(run(dir, &["for-each-ref", F, "refs/heads", "refs/remotes", "refs/tags"])?);
    let mut r = Refs { refs: parse_refs(&out), ..Default::default() };
    let st = text(run(dir, &["stash", "list", "-z", "--format=%gd%x1f%H%x1f%P%x1f%ct%x1f%gs"]).unwrap_or_default());
    for e in zero(&st) {
        let f: Vec<&str> = e.splitn(5, '\x1f').collect();
        let [name, hash, ps, time, subject] = f[..] else { continue };
        r.stash.push(Stash {
            name: name.into(),
            hash: hash.into(),
            base: ps.split(' ').next().unwrap_or("").into(),
            time: time.parse().unwrap_or(0),
            subject: subject.into(),
            files: stash_diff(dir, hash).map_or(0, |l| l.len()),
        });
    }
    let ix = text(run(dir, &["ls-files", "-z", "--stage"]).unwrap_or_default());
    for e in zero(&ix).filter(|e| e.starts_with("160000 ")) {
        if let Some((m, path)) = e.split_once('\t') {
            let ready = dir.join(path).join(".git").exists();
            r.subs.push(Submodule { path: path.into(), hash: m.split(' ').nth(1).unwrap_or("").into(), ready });
        }
    }
    Ok(r)
}

pub fn parse_refs(s: &str) -> Vec<Ref> {
    let mut out = vec![];
    for e in s.split('\0').map(|e| e.trim_start_matches(['\n', '\r'])) {
        let f: Vec<&str> = e.splitn(5, '\x1f').collect();
        let [name, hash, peeled, time, sym] = f[..] else { continue };
        // origin/HEAD는 다른 브랜치를 가리키기만 한다
        if !sym.is_empty() {
            continue;
        }
        let (kind, name) = if let Some(n) = name.strip_prefix("refs/heads/") {
            (RefKind::Local, n)
        } else if let Some(n) = name.strip_prefix("refs/remotes/") {
            (RefKind::Remote, n)
        } else {
            (RefKind::Tag, name.strip_prefix("refs/tags/").unwrap_or(name))
        };
        out.push(Ref {
            kind,
            name: name.into(),
            hash: if peeled.is_empty() { hash } else { peeled }.into(),
            time: time.parse().unwrap_or(0),
            ahead: None,
        });
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.time));
    out
}

/// 기준보다 앞서고 뒤처진 커밋 수
pub fn ahead(dir: &Path, base: &[String], hash: &str) -> Option<(u32, u32)> {
    let b = base.first()?;
    // 로컬과 원격 중 이 브랜치에 가까운 쪽을 기준으로 삼는다
    base.iter()
        .map(|b| line(dir, &["rev-list", "--left-right", "--count", &format!("{b}...{hash}"), "--"]).ok())
        .chain((b == hash).then_some(None))
        .flatten()
        .filter_map(|l| {
            let (x, y) = l.split_once('\t')?;
            Some((y.parse().ok()?, x.parse().ok()?))
        })
        .min_by_key(|(a, b): &(u32, u32)| a + b)
}

/// 여러 브랜치의 앞서고 뒤처진 커밋 수를 한 번에 센다
pub fn ahead_all(dir: &Path, base: &[String], hashes: &[String]) -> HashMap<String, (u32, u32)> {
    let mut out: HashMap<String, (u32, u32)> = HashMap::new();
    let mut put = |h: &str, v: (u32, u32)| {
        let o = out.entry(h.into()).or_insert(v);
        if v.0 + v.1 < o.0 + o.1 {
            *o = v;
        }
    };
    for b in base {
        let f = format!("--format=%(objectname) %(ahead-behind:{b})");
        // 2.41보다 오래된 git은 하나씩 센다
        let Ok(l) = line(dir, &["for-each-ref", &f, "refs/heads", "refs/remotes"]) else {
            return hashes.iter().filter_map(|h| Some((h.clone(), ahead(dir, base, h)?))).collect();
        };
        for l in l.lines() {
            let mut f = l.split(' ');
            if let (Some(h), Some(Ok(a)), Some(Ok(d))) = (f.next(), f.next().map(str::parse), f.next().map(str::parse))
            {
                put(h, (a, d));
            }
        }
    }
    out
}

/// 기준 브랜치에서 갈라진 커밋
pub fn merge_base(dir: &Path, base: &[String], head: &str) -> Option<String> {
    let mut args = vec!["merge-base", head];
    args.extend(base.iter().map(String::as_str));
    line(dir, &args).ok().filter(|s| !s.is_empty()).map(|s| s.lines().next().unwrap_or("").to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub parents: Vec<String>,
    pub time: i64,
    pub subject: String,
    /// 바뀐 파일 수. 병합 커밋은 세지 않는다
    pub files: Option<usize>,
}

/// 기준 브랜치 이후의 커밋
pub fn commits(dir: &Path, base: &[String], head: &str) -> Res<Vec<Commit>> {
    let mut args = vec![
        "log",
        "-z",
        "--raw",
        "--no-abbrev",
        "-M",
        "--no-color",
        "--format=%x1e%H%x1f%P%x1f%ct%x1f%s",
        head,
        "--not",
    ];
    args.extend(base.iter().map(String::as_str));
    args.push("--");
    Ok(parse_log(&text(run(dir, &args)?)))
}

fn parse_log(s: &str) -> Vec<Commit> {
    let mut out = vec![];
    for e in s.split('\x1e').skip(1) {
        let mut it = e.split('\0');
        let Some(mut c) = it.next().and_then(parse_commit) else { continue };
        let mut n = 0;
        while let Some(x) = it.next() {
            if let Some(r) = x.trim_start_matches('\n').strip_prefix(':') {
                n += 1;
                it.next();
                if r.rsplit(' ').next().is_some_and(|s| s.starts_with(['R', 'C'])) {
                    it.next();
                }
            }
        }
        c.files = (c.parents.len() < 2).then_some(n);
        out.push(c);
    }
    out
}

fn parse_commit(s: &str) -> Option<Commit> {
    let f: Vec<&str> = s.splitn(4, '\x1f').collect();
    let [h, p, t, sub] = f[..] else { return None };
    Some(Commit {
        hash: h.into(),
        parents: p.split(' ').filter(|x| !x.is_empty()).map(Into::into).collect(),
        time: t.parse().unwrap_or(0),
        subject: sub.trim_end().into(),
        files: None,
    })
}

/// 커밋 그래프에 필요한 커밋들. 찾는 커밋이 모두 나오고 몇 개 더 읽으면 멈춘다.
pub fn history(dir: &Path, heads: &[String]) -> Res<Vec<Commit>> {
    use std::io::{BufRead, BufReader, Write};
    let mut want: HashSet<&str> = heads.iter().map(String::as_str).filter(|h| !h.is_empty()).collect();
    if want.is_empty() {
        return Ok(vec![]);
    }
    let mut c = command(dir);
    c.args([
        "log",
        "-z",
        "--topo-order",
        "--no-color",
        "--ignore-missing",
        "--format=%H%x1f%P%x1f%ct%x1f%s",
        "--stdin",
    ]);
    let mut p =
        c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| failed(dir, &e))?;
    let (mut i, o) = p.stdin.take().zip(p.stdout.take()).ok_or("git과 연결하지 못했습니다")?;
    // git이 먼저 끝났으면 아래에서 빈 답을 받는다
    let _ = i.write_all(want.iter().fold(String::new(), |s, h| s + h + "\n").as_bytes());
    drop(i);
    let mut out = vec![];
    let mut more = 6;
    for e in BufReader::new(o).split(0).map_while(Result::ok) {
        let Some(c) = parse_commit(&text(e)) else { continue };
        want.remove(c.hash.as_str());
        out.push(c);
        if want.is_empty() {
            more -= 1;
            if more == 0 {
                break;
            }
        }
    }
    let _ = p.kill();
    let _ = p.wait();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_tells_apart_added_modified_deleted_and_renamed() {
        let h = "a".repeat(40);
        let z = "0".repeat(40);
        let s = [
            format!("1 .M N... 100644 100644 100644 {h} {h} src/a b.py"),
            format!("1 A. N... 000000 100644 100644 {z} {h} new.py"),
            format!("1 .D N... 100644 100644 000000 {h} {h} gone.py"),
            format!("2 R. N... 100644 100644 100644 {h} {h} R090 to.py"),
            "from.py".into(),
            format!("1 D. N... 100644 000000 000000 {h} {z} back.py"),
            "? back.py".into(),
            "? nested/repo/".into(),
            "? 새 파일.py".into(),
            format!("1 AD N... 000000 100644 000000 {z} {h} never.py"),
        ]
        .join("\0");
        let got: Vec<_> = parse_status(&s).0.into_iter().map(|c| (c.path, c.kind, c.old)).collect();
        assert_eq!(
            got,
            [
                ("src/a b.py".into(), Kind::Modified, None),
                ("new.py".into(), Kind::Added, None),
                ("gone.py".into(), Kind::Deleted, None),
                ("to.py".into(), Kind::Renamed, Some("from.py".into())),
                ("back.py".into(), Kind::Modified, None),
                ("새 파일.py".into(), Kind::Added, None),
            ]
        );
    }

    #[test]
    fn diff_reads_names_and_line_counts() {
        let (h, z) = ("b".repeat(40), "0".repeat(40));
        let s = format!(
            ":100644 100644 {h} {z} M\0a.py\0:100644 100644 {h} {h} R080\0old.py\0new.py\0:000000 100644 {z} {h} A\0x.bin\0\
             3\t1\ta.py\0002\t0\t\0old.py\0new.py\0-\t-\tx.bin\0"
        );
        let (l, _) = parse_diff(&s);
        assert_eq!(
            l.iter().map(|c| (c.path.as_str(), c.lines)).collect::<Vec<_>>(),
            [("a.py", Some((3, 1))), ("new.py", Some((2, 0))), ("x.bin", None)]
        );
        assert_eq!(l[1].old.as_deref(), Some("old.py"));
        assert_eq!(l[0].b, Side::Disk { time: 0, len: 0 });
    }

    #[test]
    fn long_agent_names_are_shortened_and_same_names_get_their_parent() {
        let s = ["/r/app", "/r/w/agent-a388bb8d780b9f809", "/r/x/app", "/r/y/next", "/r/z/next"]
            .map(|p| format!("worktree {p}\nHEAD 1234\ndetached\n"))
            .join("\n");
        let mut l = parse_worktrees(&s);
        short_names(&mut l);
        assert_eq!(
            l.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(),
            ["app", "agent-a388bb8d", "x/app", "y/next", "z/next"]
        );
        assert!(l[0].main && !l[1].main);
    }

    #[test]
    fn paths_come_out_as_they_went_in() {
        let all = ["src/한글.py", "a", "src/b.py"];
        let p: Paths = all.into_iter().collect();
        assert_eq!(p.iter().collect::<Vec<_>>(), all);
        assert_eq!((p.len(), p.is_empty(), Paths::default().is_empty()), (3, false, true));
    }

    #[test]
    fn folders_come_before_files() {
        let mut v = ["b.py", "a/z.py", "a/b/c.py", "a.py", "a/a.py"];
        v.sort_by(|a, b| order(a, b));
        assert_eq!(v, ["a/b/c.py", "a/a.py", "a/z.py", "a.py", "b.py"]);
    }

    /// 이름을 하나씩 나눠 견준 순서와 같다
    #[test]
    fn the_quick_order_is_the_plain_order() {
        fn slow(a: &str, b: &str) -> std::cmp::Ordering {
            let (mut x, mut y) = (a.split('/').peekable(), b.split('/').peekable());
            loop {
                let (Some(u), Some(v)) = (x.next(), y.next()) else { return a.cmp(b) };
                let o = x.peek().is_none().cmp(&y.peek().is_none()).then(u.cmp(v));
                if o.is_ne() {
                    return o;
                }
            }
        }
        let names = ["a", "b", "a.b", "a-b", "a0", "가", "각", "ab"];
        let mut all: Vec<String> = names.map(String::from).into();
        for _ in 0..2 {
            let deeper: Vec<String> = all.iter().flat_map(|d| names.map(|n| format!("{d}/{n}"))).collect();
            all.extend(deeper);
        }
        all.truncate(700);
        for a in &all {
            for b in &all {
                assert_eq!(order(a, b), slow(a, b), "{a} {b}");
            }
        }
    }

    #[test]
    fn status_reads_conflicts_and_renamed_then_deleted_files() {
        let (h, z) = ("a".repeat(40), "0".repeat(40));
        let s = [
            format!("u UU N... 100644 100644 100644 100644 {h} {h} {h} both.py"),
            format!("u DU N... 100644 000000 100644 100644 {h} {z} {h} theirs.py"),
            format!("2 RD N... 100644 100644 000000 {h} {h} R100 to.py"),
            "from.py".into(),
            format!("2 C. N... 100644 100644 100644 {h} {h} C100 copy.py"),
            "source.py".into(),
        ]
        .join("\0");
        let got: Vec<_> = parse_status(&s).0.into_iter().map(|c| (c.path, c.kind, c.old, c.a)).collect();
        let blob = Side::Blob(h);
        assert_eq!(
            got,
            [
                ("both.py".into(), Kind::Modified, None, blob.clone()),
                ("theirs.py".into(), Kind::Added, None, Side::None),
                ("from.py".into(), Kind::Deleted, None, blob),
                ("copy.py".into(), Kind::Added, None, Side::None),
            ]
        );
    }

    #[test]
    fn files_gone_since_the_status_are_dropped() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("here.py"), "a\n").unwrap();
        let (mut l, mut gone) = parse_status("? here.py\0? gone.py");
        on_disk(d.path(), &mut l, &mut gone);
        assert_eq!(gone, ["gone.py"]);
        assert_eq!(l.iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), ["here.py"]);
        assert!(matches!(l[0].b, Side::Disk { len: 2, .. }));
    }

    #[test]
    fn diff_reads_deletes_conflicts_and_cut_off_answers() {
        let (h, z) = ("b".repeat(40), "0".repeat(40));
        let s = format!(
            ":100644 000000 {h} {z} D\0gone.py\0:000000 000000 {z} {z} U\0both.py\0:100644 100644 {h} {z} M\0both.py\0:100644"
        );
        let l = parse_diff(&s).0;
        assert_eq!(
            l.iter().map(|c| (c.path.as_str(), c.kind)).collect::<Vec<_>>(),
            [("gone.py", Kind::Deleted), ("both.py", Kind::Modified)]
        );
    }

    #[test]
    fn reasons_are_told_when_git_cannot_run() {
        let e = std::io::Error::from(std::io::ErrorKind::NotFound);
        let d = tempfile::tempdir().unwrap();
        assert!(failed(d.path(), &e).starts_with("git을 실행하지 못했습니다"));
        assert_eq!(run(Path::new("/no/such"), &["status"]).unwrap_err(), "/no/such 폴더가 없습니다");
        assert!(run(d.path(), &["no-such-command"]).unwrap_err().contains("no-such-command"));
        assert_eq!(open(Path::new("/no/such")).unwrap_err(), "/no/such 폴더가 없습니다");
        assert!(open(d.path()).unwrap_err().ends_with("git 저장소가 아닙니다"));
        assert_eq!(history(d.path(), &[]), Ok(vec![]));
    }

    #[test]
    fn windows_paths_lose_their_prefix() {
        for (p, want) in [(r"\\?\C:\work", r"C:\work"), (r"\\?\UNC\server\x", r"\\?\UNC\server\x"), ("/work", "/work")]
        {
            assert_eq!(short(p.into()), PathBuf::from(want));
        }
    }

    #[test]
    fn lines_before_the_first_worktree_are_ignored() {
        assert_eq!(parse_worktrees("HEAD 12\nworktree /r\nbare\n"), parse_worktrees("worktree /r\nbare\n"));
    }

    fn repo(args: &[&[&str]]) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for a in args {
            let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
            all.extend(*a);
            run(d.path(), &all).unwrap();
        }
        d
    }

    /// 2.41보다 오래된 git에서 쓰는 방법도 같은 값을 센다
    #[test]
    fn both_ways_of_counting_distance_agree() {
        // 같은 초에 만든 커밋도 해시가 다르도록 제목을 다르게 한다
        let c = |m| ["commit", "-q", "--allow-empty", "-m", m];
        let d = repo(&[
            &["init", "-qb", "main"],
            &c("1"),
            &["branch", "old"],
            &c("2"),
            &c("3"),
            &["switch", "-qc", "side", "old"],
            &c("4"),
        ]);
        let at = |n: &str| line(d.path(), &["rev-parse", n]).unwrap();
        let (main, old, side) = (at("main"), at("old"), at("side"));
        let hashes = [main.clone(), old.clone(), side.clone()];
        for base in [vec![main.clone()], vec![main.clone(), old.clone()]] {
            let all = ahead_all(d.path(), &base, &hashes);
            for h in &hashes {
                assert_eq!(all.get(h).copied(), ahead(d.path(), &base, h), "{h}");
            }
        }
        assert_eq!(ahead(d.path(), std::slice::from_ref(&main), &side), Some((1, 2)));
        assert_eq!(ahead(d.path(), &[main, old], &side), Some((1, 0)));
        assert_eq!(ahead(d.path(), &[], &side), None);
        assert!(ahead_all(d.path(), &["bad".into()], &[side]).is_empty());
    }

    #[test]
    fn the_first_commit_of_a_sha256_repo_is_compared_with_nothing() {
        let d = repo(&[&["init", "-qb", "main", "--object-format=sha256"]]);
        std::fs::write(d.path().join("a.py"), "a\n").unwrap();
        assert_eq!(empty_tree(d.path()), line(d.path(), &["hash-object", "-t", "tree", "--stdin"]).unwrap());
        run(d.path(), &["add", "a.py"]).unwrap();
        run(d.path(), &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "c"]).unwrap();
        let l = commit_diff(d.path(), &line(d.path(), &["rev-parse", "HEAD"]).unwrap()).unwrap();
        assert_eq!(
            l.iter().map(|c| (c.path.as_str(), c.kind, c.lines)).collect::<Vec<_>>(),
            [("a.py", Kind::Added, Some((1, 0)))]
        );
    }
}
