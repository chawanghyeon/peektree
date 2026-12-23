//! 파일 내용을 읽는다. 지난 내용은 `git cat-file` 하나를 켜 두고 받아 온다.

use crate::diff::Doc;
use crate::git::{self, Change, Paths, Res, Side};
use crate::syntax;
use crate::text::Text;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::{Arc, Mutex, PoisonError};

/// 이보다 큰 파일은 열지 않는다
const MAX: u64 = 32 << 20;
/// 파일 맨 앞에 붙는 BOM
pub const MARK: &str = "\u{feff}";

struct Cat {
    child: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
}

impl Drop for Cat {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Cat {
    fn start(dir: &Path) -> Option<Self> {
        let mut child = git::command(dir)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (to, from) = (child.stdin.take()?, BufReader::new(child.stdout.take()?));
        Some(Self { child, to, from })
    }

    /// 없는 내용이면 안쪽이 None이다
    fn get(&mut self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        writeln!(self.to, "{name}")?;
        self.to.flush()?;
        let mut head = String::new();
        if self.from.read_line(&mut head)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        let head = head.trim_end();
        if head.ends_with(" missing") || head.ends_with(" ambiguous") {
            return Ok(None);
        }
        let len = head.rsplit(' ').next().and_then(|n| n.parse().ok()).ok_or(std::io::ErrorKind::InvalidData)?;
        let mut b = vec![0; len];
        self.from.read_exact(&mut b)?;
        self.from.read_exact(&mut [0])?;
        Ok(Some(b))
    }
}

/// 글자를 찾을 파일들
pub enum Files {
    /// 폴더에 있는 지금 파일
    Now(Arc<Paths>),
    /// 이 커밋들에 있는 파일. 처음 것만 꼭 있어야 한다
    Then(Vec<String>),
}

/// 저장소 하나의 지난 내용
pub struct Store {
    dir: PathBuf,
    cat: Mutex<Option<Cat>>,
}

impl Store {
    pub fn new(dir: &Path) -> Arc<Self> {
        Arc::new(Self { dir: dir.into(), cat: Mutex::default() })
    }

    /// `name`은 내용의 해시나 `커밋:경로`
    pub fn get(&self, name: &str) -> Res<Vec<u8>> {
        if name.contains('\n') {
            return Err("이름에 줄바꿈이 있는 파일은 열지 못합니다".into());
        }
        let mut c = self.cat.lock().unwrap_or_else(PoisonError::into_inner);
        // git이 중간에 끝났을 수 있어 한 번은 새로 켠다
        for _ in 0..2 {
            if c.is_none() {
                *c = Cat::start(&self.dir);
            }
            match c.as_mut().map(|c| c.get(name)) {
                Some(Ok(b)) => return b.ok_or_else(|| "저장소에 이 내용이 없습니다".into()),
                _ => *c = None,
            }
        }
        Err("git에서 내용을 읽지 못했습니다".into())
    }

    fn side(&self, dir: &Path, path: &str, s: &Side) -> Res<Vec<u8>> {
        match s {
            Side::None => Ok(vec![]),
            Side::Blob(h) => self.get(h),
            Side::Disk { .. } => disk(&dir.join(path)),
            Side::Submodule(h) => Ok(format!("서브모듈 커밋 {h}\n").into_bytes()),
        }
    }

    /// 이전과 나란히 볼 코드. 보여 줄 것이 없으면 그 이유
    pub fn diff(&self, dir: &Path, c: &Change) -> Res<Doc> {
        let old = c.old.as_ref().unwrap_or(&c.path);
        let (a, b) = (self.side(dir, old, &c.a)?, self.side(dir, &c.path, &c.b)?);
        if git::binary(&a) || git::binary(&b) {
            return Err(format!(
                "글자 파일이 아니라서 내용을 보여 주지 않습니다. 크기 {} → {}",
                size(a.len()),
                size(b.len())
            ));
        }
        if a == b {
            return Err(if a.is_empty() {
                "빈 파일입니다.".into()
            } else if c.old.is_some() {
                "이름만 바뀌고 내용은 같습니다.".into()
            } else if matches!(c.b, Side::Submodule(_)) {
                "서브모듈 안에 커밋하지 않은 변경이 있습니다.".into()
            } else {
                "내용은 같고, 실행 권한이나 git에 올린 상태만 바뀌었습니다.".into()
            });
        }
        let (mark, lock) = match c.b {
            Side::Disk { .. } => present(&b, &dir.join(&c.path)),
            _ => (false, Some("지금 파일이 아니라서 고칠 수 없습니다")),
        };
        let d = Doc { mark, lock, ..Doc::diff(text(old, a), text(&c.path, b)) };
        if d.rows.is_empty() { Err("줄 끝의 줄바꿈 글자만 바뀌었습니다.".into()) } else { Ok(d) }
    }

    /// 파일들의 경로와, 지난 내용이면 그 해시
    pub fn list(dir: &Path, files: &Files) -> Res<Vec<(String, Option<String>)>> {
        let revs = match files {
            Files::Now(p) => return Ok(p.iter().map(|p| (p.into(), None)).collect()),
            Files::Then(r) => r,
        };
        let mut out = vec![];
        for (i, r) in revs.iter().enumerate() {
            let list = git::tree(dir, r).or_else(|e| if i == 0 { Err(e) } else { Ok(vec![]) })?;
            out.extend(list.into_iter().map(|(p, h)| (p, Some(h))));
        }
        Ok(out)
    }

    /// `list`가 답한 파일의 글자. 글자 파일이 아니거나 읽지 못하면 없다
    pub fn words(&self, dir: &Path, path: &str, hash: Option<&str>) -> Option<String> {
        let b = hash.map_or_else(|| disk(&dir.join(path)), |h| self.get(h)).ok()?;
        (!git::binary(&b)).then(|| decode(b))
    }

    /// 파일 전체
    pub fn file(&self, dir: &Path, path: &str, rev: Option<&str>) -> Res<Doc> {
        let Some(r) = rev else {
            let p = dir.join(path);
            let b = disk(&p)?;
            let (mark, lock) = present(&b, &p);
            return Ok(Doc { mark, lock, ..whole(path, b)? });
        };
        whole(path, self.get(&format!("{r}:{path}"))?)
    }
}

/// 저장소 밖의 파일
pub fn outside(path: &Path) -> Res<Doc> {
    whole(&path.to_string_lossy(), disk(path)?)
}

fn whole(path: &str, b: Vec<u8>) -> Res<Doc> {
    if git::binary(&b) {
        return Err(format!("글자 파일이 아니라서 내용을 보여 주지 않습니다. 크기 {}", size(b.len())));
    }
    if b.is_empty() {
        return Err("빈 파일입니다.".into());
    }
    Ok(Doc::file(text(path, b)))
}

/// 지금 파일에 BOM이 있는지와, 고치면 원래 내용을 잃는 파일이면 그 이유
fn present(b: &[u8], p: &Path) -> (bool, Option<&'static str>) {
    let lock = if link(p) {
        Some("다른 파일을 가리키는 링크라서 고칠 수 없습니다")
    } else if std::str::from_utf8(b).is_err() {
        Some("UTF-8이 아닌 글자가 있어 고칠 수 없습니다")
    } else {
        None
    };
    (b.starts_with(MARK.as_bytes()), lock)
}

fn link(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_symlink())
}

/// 저장하려다 본, 읽었을 때와 달라진 내용. 안쪽이 None이면 지워진 파일이다
pub type Seen = Option<Option<Vec<u8>>>;

/// 읽었던 내용이 `was`인 파일에 `new`를 쓴다. 그사이 바뀌었으면 한 번은 쓰지 않고 `seen`에 남긴다.
/// 같은 파일에 바로 써서 실행 권한과 하드 링크를 지킨다
pub fn save(p: &Path, was: &[u8], new: &[u8], seen: &mut Seen) -> Res<()> {
    if link(p) {
        return Err("그사이 다른 파일을 가리키는 링크로 바뀌어 저장하지 못했습니다".into());
    }
    let gone = p.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    let now = if gone { None } else { Some(disk(p).map_err(|e| format!("저장하지 못했습니다. {e}"))?) };
    if now.as_deref() == Some(new) {
        return Ok(());
    }
    if now.as_deref() != Some(was) && seen.as_ref() != Some(&now) {
        *seen = Some(now);
        return Err(if gone {
            "그사이 파일이 지워져 저장하지 않았습니다. 한 번 더 누르면 다시 만듭니다".into()
        } else {
            "그사이 파일이 바뀌어 저장하지 않았습니다. 한 번 더 누르면 덮어씁니다".into()
        });
    }
    std::fs::write(p, new).map_err(|e| unsaved(&e))
}

fn unsaved(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "저장하지 못했습니다. 폴더가 지워졌습니다".into(),
        std::io::ErrorKind::PermissionDenied => "저장하지 못했습니다. 파일을 쓸 권한이 없습니다".into(),
        _ => format!("저장하지 못했습니다: {e}"),
    }
}

fn failed(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "파일이 지워졌습니다.".to_string(),
        std::io::ErrorKind::PermissionDenied => "파일을 읽을 권한이 없습니다.".to_string(),
        _ => format!("파일을 읽지 못했습니다: {e}"),
    }
}

fn disk(p: &Path) -> Res<Vec<u8>> {
    let fail = |e| failed(&e);
    let m = p.symlink_metadata().map_err(fail)?;
    if m.is_symlink() {
        let to = std::fs::read_link(p).map_err(fail)?;
        return Ok(to.to_string_lossy().into_owned().into_bytes());
    }
    if m.is_dir() {
        return Err("폴더입니다.".into());
    }
    if m.len() > MAX {
        return Err(format!("너무 큰 파일입니다. 크기 {}", size(m.len() as usize)));
    }
    std::fs::read(p).map_err(fail)
}

/// 화면에 보이는 글자
fn decode(b: Vec<u8>) -> String {
    let s = String::from_utf8(b).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    // 파일 맨 앞의 BOM은 글자가 아니다
    match s.strip_prefix(MARK) {
        Some(r) => r.to_string(),
        None => s,
    }
}

fn text(path: &str, b: Vec<u8>) -> Arc<Text> {
    Arc::new(syntax::highlight(path, decode(b)))
}

pub fn size(n: usize) -> String {
    match n {
        0..1024 => format!("{n}바이트"),
        1024..1_048_576 => format!("{:.1}KB", n as f64 / 1024.0),
        _ => format!("{:.1}MB", n as f64 / 1_048_576.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(d: &Path, args: &[&str]) -> String {
        git::line(d, args).unwrap()
    }

    #[test]
    fn sizes_are_easy_to_read() {
        for (n, want) in [(10, "10바이트"), (1536, "1.5KB"), (3 << 20, "3.0MB")] {
            assert_eq!(size(n), want);
        }
    }

    #[test]
    fn past_contents_survive_a_git_that_stopped() {
        let d = tempfile::tempdir().unwrap();
        git(d.path(), &["init", "-q"]);
        std::fs::write(d.path().join("a.py"), "a = 1\n").unwrap();
        let h = git(d.path(), &["hash-object", "-w", "a.py"]);
        let s = Store::new(d.path());
        assert_eq!(s.get(&h), Ok(b"a = 1\n".to_vec()));
        assert_eq!(s.get(&"0".repeat(40)), Err("저장소에 이 내용이 없습니다".into()));
        // 켜 둔 git이 끝나도 새로 켜서 읽는다
        let stop = || {
            let mut c = s.cat.lock().unwrap();
            let c = &mut c.as_mut().unwrap().child;
            c.kill().unwrap();
            c.wait().unwrap();
        };
        stop();
        assert_eq!(s.get(&h), Ok(b"a = 1\n".to_vec()));
        assert!(s.get("a\nb").unwrap_err().contains("줄바꿈"));
        let gone = Store::new(Path::new("/no/such"));
        assert_eq!(gone.get(&h), Err("git에서 내용을 읽지 못했습니다".into()));
    }

    #[test]
    fn a_git_that_answers_nothing_is_an_error() {
        // 저장소가 아니면 git은 답 없이 끝난다
        let d = tempfile::tempdir().unwrap();
        assert_eq!(Store::new(d.path()).get("HEAD"), Err("git에서 내용을 읽지 못했습니다".into()));
    }

    #[test]
    fn files_on_disk_that_cannot_be_opened() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(disk(&d.path().join("gone")), Err("파일이 지워졌습니다.".into()));
        assert_eq!(disk(d.path()), Err("폴더입니다.".into()));
        let big = d.path().join("big");
        std::fs::File::create(&big).unwrap().set_len(MAX + 1).unwrap();
        assert_eq!(disk(&big), Err("너무 큰 파일입니다. 크기 32.0MB".into()));
        let e = |k| failed(&std::io::Error::from(k));
        assert_eq!(e(std::io::ErrorKind::PermissionDenied), "파일을 읽을 권한이 없습니다.");
        assert!(e(std::io::ErrorKind::TimedOut).starts_with("파일을 읽지 못했습니다: "));
        assert!(unsaved(&std::io::ErrorKind::StorageFull.into()).starts_with("저장하지 못했습니다: "));
    }

    #[test]
    fn a_mark_at_the_start_of_a_file_is_not_text() {
        assert_eq!(text("a.txt", "\u{feff}첫 줄\n".into()).line(0), "첫 줄");
        assert_eq!(text("a.txt", vec![b'a', 0xff]).line(0), "a\u{fffd}");
    }
}
