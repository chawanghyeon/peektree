//! `ty server`에 이름의 정의와 사용하는 곳을 묻는다.

use crate::git::Res;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// 큰 저장소를 처음 읽을 때도 답을 기다릴 시간
const WAIT: Duration = Duration::from_secs(30);

/// 코드의 한 자리. 줄은 0부터, 칸은 줄 안의 바이트 위치
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub end: u32,
}

type Waiting = Arc<Mutex<HashMap<i64, Sender<Value>>>>;

pub struct Lsp {
    pub root: PathBuf,
    child: Child,
    to: Arc<Mutex<ChildStdin>>,
    waiting: Waiting,
    next: i64,
    /// ty에 열어 둔 파일과 그때의 글자
    open: Option<(PathBuf, String)>,
    version: i32,
}

impl Drop for Lsp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Lsp {
    /// `python`은 외부 패키지를 찾을 가상환경이다
    pub fn start(ty: &Path, root: &Path, python: Option<&Path>) -> Res<Self> {
        let mut child = Command::new(ty)
            .arg("server")
            // 워크트리에서 켜면 Windows에서 그 폴더를 지울 수 없다. 읽을 폴더는 아래에서 알려 준다
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("ty를 실행하지 못했습니다: {e}"))?;
        let (i, o) = child.stdin.take().zip(child.stdout.take()).ok_or("ty와 연결하지 못했습니다")?;
        let mut conf = json!({ "diagnosticMode": "off" });
        if let Some(p) = python {
            conf["configuration"] = json!({ "environment": { "python": p } });
        }
        let (to, waiting) = (Arc::new(Mutex::new(i)), Waiting::default());
        std::thread::spawn({
            let (to, waiting, conf) = (to.clone(), waiting.clone(), conf.clone());
            move || {
                listen(BufReader::new(o), &to, &waiting, &conf);
                // ty가 끝났으므로 기다리는 쪽을 모두 깨운다
                lock(&waiting).clear();
            }
        });
        let mut s = Self { root: root.into(), child, to, waiting, next: 0, open: None, version: 0 };
        let root = uri(root);
        s.ask(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": root,
                "workspaceFolders": [{ "uri": root, "name": "worktree" }],
                "initializationOptions": conf,
                "capabilities": {
                    "general": { "positionEncodings": ["utf-8"] },
                    "workspace": { "configuration": true, "didChangeWatchedFiles": { "dynamicRegistration": true } },
                },
            }),
        )?;
        s.tell("initialized", json!({}))?;
        Ok(s)
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn tell(&self, method: &str, params: Value) -> Res<()> {
        write(&self.to, &json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    fn ask(&mut self, method: &str, params: Value) -> Res<Value> {
        self.next += 1;
        let (tx, rx): (_, Receiver<Value>) = channel();
        lock(&self.waiting).insert(self.next, tx);
        write(&self.to, &json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params }))?;
        let m = rx.recv_timeout(WAIT);
        lock(&self.waiting).remove(&self.next);
        result(m.map_err(|_| "ty가 답하지 않았습니다. 다시 눌러 주세요")?)
    }

    /// 화면에 보이는 글자를 ty도 보게 한다
    pub fn show(&mut self, path: &Path, src: &str) -> Res<()> {
        match &self.open {
            Some((p, s)) if p == path && s == src => return Ok(()),
            Some((p, _)) => {
                let u = uri(p);
                self.tell("textDocument/didClose", json!({ "textDocument": { "uri": u } }))?;
            }
            None => {}
        }
        self.version += 1;
        let doc = json!({ "uri": uri(path), "languageId": "python", "version": self.version, "text": src });
        self.tell("textDocument/didOpen", json!({ "textDocument": doc }))?;
        self.open = Some((path.into(), src.into()));
        Ok(())
    }

    /// 디스크에서 바뀐 파일을 알린다
    pub fn changed(&self, paths: &[PathBuf]) -> Res<()> {
        let list: Vec<Value> = paths
            .iter()
            .flat_map(|p| {
                // 새로 생겼는지 바뀌었는지 구분하지 않고 둘 다 알려 준다
                let kinds: &[u8] = if p.exists() { &[1, 2] } else { &[3] };
                kinds.iter().map(|k| json!({ "uri": uri(p), "type": k }))
            })
            .collect();
        self.tell("workspace/didChangeWatchedFiles", json!({ "changes": list }))
    }

    pub fn define(&mut self, path: &Path, line: u32, col: u32) -> Res<Vec<Place>> {
        let r = self.ask("textDocument/definition", at(path, line, col))?;
        Ok(places(&r))
    }

    /// 물은 자리를 뺀 사용하는 곳. 파일과 줄 순서
    pub fn uses(&mut self, path: &Path, line: u32, col: u32) -> Res<Vec<Place>> {
        let mut p = at(path, line, col);
        p["context"] = json!({ "includeDeclaration": true });
        let mut l = places(&self.ask("textDocument/references", p)?);
        l.sort();
        l.dedup();
        l.retain(|p| !(p.path == path && p.line == line && (p.col..=p.end).contains(&col)));
        Ok(l)
    }
}

fn result(mut m: Value) -> Res<Value> {
    match m["error"]["message"].as_str() {
        Some(e) => Err(format!("ty: {e}")),
        None => Ok(m["result"].take()),
    }
}

fn at(path: &Path, line: u32, col: u32) -> Value {
    json!({ "textDocument": { "uri": uri(path) }, "position": { "line": line, "character": col } })
}

fn places(v: &Value) -> Vec<Place> {
    let one = |v: &Value| {
        let (u, r) = match v["targetUri"].as_str() {
            Some(u) => (u, &v["targetSelectionRange"]),
            None => (v["uri"].as_str()?, &v["range"]),
        };
        let n = |v: &Value| v.as_u64().map(|n| n as u32);
        let (line, col) = (n(&r["start"]["line"])?, n(&r["start"]["character"])?);
        let end = if r["end"]["line"] == r["start"]["line"] { n(&r["end"]["character"])? } else { col };
        Some(Place { path: path(u)?, line, col, end })
    };
    match v {
        Value::Array(l) => l.iter().filter_map(one).collect(),
        v => one(v).into_iter().collect(),
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write(to: &Mutex<ChildStdin>, m: &Value) -> Res<()> {
    let b = m.to_string();
    let mut to = lock(to);
    write!(to, "Content-Length: {}\r\n\r\n{b}", b.len())
        .and_then(|()| to.flush())
        .map_err(|_| "ty가 멈췄습니다. 다시 눌러 주세요".into())
}

fn listen(mut from: impl BufRead, to: &Mutex<ChildStdin>, waiting: &Waiting, conf: &Value) {
    loop {
        let mut len = 0;
        loop {
            let mut l = String::new();
            if !from.read_line(&mut l).is_ok_and(|n| n > 0) {
                return;
            }
            let l = l.trim_end();
            if l.is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':')
                && k.eq_ignore_ascii_case("content-length")
            {
                len = v.trim().parse().unwrap_or(0);
            }
        }
        let mut b = vec![0; len];
        if from.read_exact(&mut b).is_err() {
            return;
        }
        let Ok(m) = serde_json::from_slice::<Value>(&b) else { continue };
        let id = m.get("id");
        if let Some(method) = m["method"].as_str() {
            let Some(id) = id else { continue };
            let r = if method == "workspace/configuration" {
                let n = m["params"]["items"].as_array().map_or(1, Vec::len);
                json!(vec![conf; n])
            } else {
                Value::Null
            };
            let _ = write(to, &json!({ "jsonrpc": "2.0", "id": id, "result": r }));
        } else if let Some(tx) = id.and_then(Value::as_i64).and_then(|i| lock(waiting).remove(&i)) {
            let _ = tx.send(m);
        }
    }
}

pub fn uri(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "/");
    let mut o = String::from(if s.starts_with('/') { "file://" } else { "file:///" });
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' | b':' => o.push(b as char),
            _ => o += &format!("%{b:02X}"),
        }
    }
    o
}

pub fn path(uri: &str) -> Option<PathBuf> {
    let s = uri.strip_prefix("file://")?.as_bytes();
    let mut o = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let hex = (s[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) {
            Some(b) => {
                o.push(b);
                i += 3;
            }
            None => {
                o.push(s[i]);
                i += 1;
            }
        }
    }
    let s = String::from_utf8(o).ok()?;
    // Windows의 file:///C:/x
    let drive = s.as_bytes().get(2) == Some(&b':');
    Some(PathBuf::from(if drive { s[1..].to_string() } else { s }))
}

/// 가상환경 안의 실행 파일
fn bin(venv: &Path, name: &str) -> PathBuf {
    if cfg!(windows) { venv.join("Scripts").join(format!("{name}.exe")) } else { venv.join("bin").join(name) }
}

/// 외부 패키지를 찾을 가상환경. 워크트리에 없으면 메인 폴더의 것을 쓴다.
pub fn python(root: &Path, main: &Path) -> Option<PathBuf> {
    [root, main].into_iter().map(|d| d.join(".venv")).find(|v| v.join("pyvenv.cfg").is_file())
}

/// ty를 찾는 순서: 워크트리와 메인 폴더의 가상환경, PATH, VS Code의 ty 확장
pub fn find_ty(root: &Path, main: &Path) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ty.exe" } else { "ty" };
    let venv = [root, main].map(|d| bin(&d.join(".venv"), "ty"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path: Vec<PathBuf> = std::env::split_paths(&path).map(|d| d.join(exe)).collect();
    let home = std::env::home_dir().unwrap_or_default();
    let tools = [home.join(".local/bin").join(exe)];
    let mut code: Vec<PathBuf> = [".vscode", ".vscode-server", ".cursor", ".cursor-server"]
        .iter()
        .filter_map(|d| std::fs::read_dir(home.join(d).join("extensions")).ok())
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("astral-sh.ty-"))
        .map(|e| e.path().join("bundled/libs/bin").join(exe))
        .collect();
    code.sort();
    venv.into_iter().chain(path).chain(tools).chain(code.into_iter().rev()).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_survive_the_trip_to_uri() {
        for p in ["/a b/한글#1.py", "/x/y%20.py"] {
            assert_eq!(path(&uri(Path::new(p))), Some(PathBuf::from(p)));
        }
        assert_eq!(uri(Path::new("C:\\a\\b.py")), "file:///C:/a/b.py");
        assert_eq!(path("file:///C%3A/a/b.py"), Some(PathBuf::from("C:/a/b.py")));
        assert_eq!(path("untitled:1"), None);
    }

    #[test]
    fn answers_and_errors_are_told_apart() {
        assert_eq!(result(json!({ "result": 3 })), Ok(json!(3)));
        assert_eq!(result(json!({ "error": { "message": "멈춤" } })), Err("ty: 멈춤".into()));
    }

    #[test]
    fn places_come_in_every_shape() {
        let r = |a, b, c| json!({ "start": { "line": a, "character": b }, "end": { "line": a, "character": c } });
        let want = Place { path: "/a.py".into(), line: 1, col: 2, end: 5 };
        assert_eq!(places(&json!({ "uri": "file:///a.py", "range": r(1, 2, 5) })), std::slice::from_ref(&want));
        let link =
            json!([{ "targetUri": "file:///a.py", "targetRange": r(0, 0, 9), "targetSelectionRange": r(1, 2, 5) }]);
        assert_eq!(places(&link), [want]);
        assert_eq!(places(&Value::Null), []);
    }

    #[test]
    fn a_program_that_is_not_ty_is_told() {
        let d = tempfile::tempdir().unwrap();
        let e = |ty: &str| Lsp::start(Path::new(ty), d.path(), None).err().unwrap();
        assert!(e("/no/such/ty").starts_with("ty를 실행하지 못했습니다"));
        // git에는 server라는 명령이 없어 바로 끝난다
        let e = e("git");
        assert!(e == "ty가 답하지 않았습니다. 다시 눌러 주세요" || e == "ty가 멈췄습니다. 다시 눌러 주세요", "{e}");
    }

    #[test]
    fn listening_ends_when_the_answer_is_cut_off() {
        let mut child =
            Command::new("git").arg("--version").stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let to = Mutex::new(child.stdin.take().unwrap());
        let waiting = Waiting::default();
        let (tx, rx) = channel();
        lock(&waiting).insert(1, tx);
        let m = r#"{"id":1,"result":7}"#;
        let s = format!(
            "Content-Length: 3\r\n\r\nabcContent-Length: {}\r\nX: y\r\n\r\n{m}Content-Length: 50\r\n\r\n{{",
            m.len()
        );
        listen(s.as_bytes(), &to, &waiting, &Value::Null);
        assert_eq!(rx.recv().unwrap()["result"], 7);
        child.wait().unwrap();
    }
}
