//! 진짜 터미널처럼 만든 창에서 프로그램을 켜고 끈다.

use crate::common::{Repo, Screen, git, write};
use portable_pty::{Child, CommandBuilder, ExitStatus, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// 색과 커서를 옮기는 명령과 빈칸을 뺀 글자. 한글은 글자마다 커서를 옮기며 나오고,
/// 그대로인 칸은 다시 나오지 않아 빈칸이 빠지기도 한다
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut c = s.chars();
    while let Some(x) = c.next() {
        if x == '\u{1b}' {
            // ESC [ 숫자들 글자
            if c.next() == Some('[') {
                c.find(|x| ('@'..='~').contains(x));
            }
        } else if x != ' ' {
            out.push(x);
        }
    }
    out
}

struct Term {
    child: Box<dyn Child + Send + Sync>,
    /// 버리면 창이 닫힌다
    _master: Box<dyn MasterPty + Send>,
    to: Box<dyn Write + Send>,
    from: Receiver<Vec<u8>>,
    /// 지금까지 나온 글자
    out: String,
    /// 키보드 확장을 아는 터미널인지
    keys: bool,
    /// 할 수 있는 일을 묻는 말의 답
    kinds: &'static str,
}

impl Term {
    fn open(at: &Path) -> Self {
        let mut c = CommandBuilder::new(env!("CARGO_BIN_EXE_peektree"));
        c.arg(at);
        Self::start(c)
    }

    fn start(mut c: CommandBuilder) -> Self {
        let size = PtySize { rows: 40, cols: 160, pixel_width: 0, pixel_height: 0 };
        let pty = native_pty_system().openpty(size).unwrap();
        c.env("TERM", "xterm-256color");
        let child = pty.slave.spawn_command(c).unwrap();
        drop(pty.slave);
        let (mut from, to) = (pty.master.try_clone_reader().unwrap(), pty.master.take_writer().unwrap());
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let mut b = [0; 1 << 16];
            while let Ok(n @ 1..) = from.read(&mut b) {
                if tx.send(b[..n].to_vec()).is_err() {
                    return;
                }
            }
        });
        Self { child, _master: pty.master, to, from: rx, out: String::new(), keys: true, kinds: "\x1b[?62c" }
    }

    fn send(&mut self, s: &str) {
        self.to.write_all(s.as_bytes()).unwrap();
    }

    /// 글자를 치고 모두 나올 때까지 기다린다. 글자마다 따로 그려지면 사이에 다른 줄이 나온다
    #[track_caller]
    fn typed(&mut self, s: &str) {
        let start = self.out.len();
        self.send(s);
        for c in s.chars() {
            self.wait_from(start, c.encode_utf8(&mut [0; 4]));
        }
    }

    /// 글자가 새로 나올 때까지 기다린다. 물음에는 터미널처럼 답한다
    #[track_caller]
    fn wait(&mut self, t: &str) {
        self.wait_from(self.out.len(), t);
    }

    /// `start`번째 글자 뒤에 나올 때까지 기다린다
    #[track_caller]
    fn wait_from(&mut self, start: usize, t: &str) {
        self.until(t, |out| out[start..].contains(t) || plain(&out[start..]).contains(&t.replace(' ', "")));
    }

    /// 커서가 보이거나 숨을 때까지 기다린다. Windows는 켜질 때 스스로 한 번 보여 주므로 마지막 것을 본다
    #[track_caller]
    fn caret(&mut self, shown: bool) {
        self.until("커서", |out| (out.rfind("\x1b[?25h") > out.rfind("\x1b[?25l")) == shown);
    }

    #[track_caller]
    fn until(&mut self, what: &str, ok: impl Fn(&str) -> bool) {
        let end = Instant::now() + Duration::from_secs(40);
        while !ok(&self.out) {
            assert!(Instant::now() < end, "40초 안에 “{what}”가 나오지 않음\n{:?}", self.out);
            let Ok(b) = self.from.recv_timeout(Duration::from_millis(100)) else { continue };
            let s = String::from_utf8_lossy(&b).into_owned();
            // 커서 자리, 키보드 확장, 터미널의 종류
            for (ask, answer) in [("\x1b[6n", "\x1b[1;1R"), ("\x1b[?u", "\x1b[?0u"), ("\x1b[c", self.kinds)] {
                if s.contains(ask) && (self.keys || ask != "\x1b[?u") {
                    self.send(answer);
                }
            }
            self.out += &s;
        }
    }

    fn end(&mut self) -> ExitStatus {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            match self.child.try_wait().unwrap() {
                Some(s) => return s,
                None if Instant::now() > end => panic!("끝나지 않음"),
                None => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }
}

#[test]
fn a_click_works_and_quitting_gives_the_terminal_back() {
    let r = Repo::new();
    let mut t = Term::open(&r.root);
    // 키보드 확장을 모르는 터미널에서는 켜지 않는다
    t.keys = false;
    t.wait("Git");
    assert!(!t.out.contains("\x1b[>1u"), "{:?}", t.out);
    // “파일” 메뉴를 누르고 뗀다
    t.send("\x1b[<0;3;2M\x1b[<0;3;2m");
    t.wait("README.md");
    t.send("q");
    t.wait("\x1b[?1049l");
    assert!(t.out.contains("\x1b[?1049h"), "다른 화면에서 열지 않음\n{:?}", t.out);
    assert!(t.end().success());
}

/// sixel을 그린다고 답한 터미널에는 그림을 보낸다
#[cfg(unix)]
#[test]
fn pictures_go_to_a_terminal_that_can_draw_them() {
    let r = Repo::new();
    for (kinds, drawn) in [("\x1b[6;30;12t\x1b[?62;4;22c", true), ("\x1b[?62;22c", false)] {
        let mut t = Term::open(&r.root);
        t.kinds = kinds;
        t.wait("워크트리");
        // 그림 메뉴는 하나가 두 줄이다
        t.send(if drawn { "\x1b[<0;3;3M\x1b[<0;3;3m" } else { "\x1b[<0;3;2M\x1b[<0;3;2m" });
        t.wait("README.md");
        // 두 칸의 크기에 맞춘다
        assert_eq!(t.out.contains("\x1bP0;1q\"1;1;24;30"), drawn, "{:?}", t.out);
        assert_eq!(t.out.contains('📝'), !drawn, "{:?}", t.out);
        t.send("q");
        t.wait("\x1b[?1049l");
        assert!(t.end().success());
    }
}

/// 줄 번호를 끌면 운영체제의 프로그램이나 터미널에 위치를 넘긴다.
/// 진짜 클립보드를 건드리지 않게 이름이 같은 프로그램을 앞에 둔다
#[cfg(unix)]
#[test]
fn a_dragged_place_leaves_the_program() {
    use base64::Engine;
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new();
    write(&r.root, "안내.md", "하나\n둘\n셋\n");
    let d = tempfile::tempdir().unwrap();
    for name in ["pbcopy", "powershell.exe"] {
        write(
            d.path(),
            name,
            "#!/bin/sh\necho \"$*\" > \"$0.args\"\ncat > \"$0.txt\"\necho 화면에 나오면 안 되는 말\n",
        );
        std::fs::set_permissions(d.path().join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut c = CommandBuilder::new(env!("CARGO_BIN_EXE_peektree"));
    c.arg(&r.root);
    c.env("PATH", format!("{}:{}", d.path().display(), std::env::var("PATH").unwrap()));
    let mut t = Term::start(c);
    t.wait("Git");
    t.send("\x1b[<0;3;2M\x1b[<0;3;2m");
    t.wait("안내.md");
    t.send("\x1b[<0;12;6M\x1b[<0;12;6m");
    t.wait("하나");
    t.send("\x1b[<0;47;2M\x1b[<32;47;3M\x1b[<0;47;4m");
    t.wait("안내.md:1-3 복사했습니다");
    let sent = base64::engine::general_purpose::STANDARD.encode("안내.md:1-3");
    let took = |name: &str| std::fs::read(d.path().join(name)).ok();
    if cfg!(target_os = "macos") {
        assert_eq!(took("pbcopy.txt").unwrap(), "안내.md:1-3".as_bytes());
    } else if let Some(b) = took("powershell.exe.args") {
        assert!(String::from_utf8(b).unwrap().contains(&sent));
    } else {
        assert!(t.out.contains(&format!("\x1b]52;c;{sent}\x07")), "{:?}", t.out);
    }
    assert!(!plain(&t.out).contains("안되는말"), "{:?}", t.out);
    t.send("q");
    t.wait("\x1b[?1049l");
    assert!(t.end().success());
}

/// 코드를 누르고 치면 커서가 보이고 글자가 들어간다. 그동안 q로 끝나지 않는다
#[test]
fn typing_goes_into_the_code() {
    let r = Repo::new();
    let mut t = Term::open(&r.root);
    t.wait("Git");
    t.send("\x1b[<0;3;2M\x1b[<0;3;2m");
    t.wait("README.md");
    t.send("\x1b[<0;12;5M\x1b[<0;12;5m");
    t.wait("# shop");
    t.caret(false);
    t.send("\x1b[<0;150;2M\x1b[<0;150;2m");
    t.wait("고치는 중");
    t.caret(true);
    t.typed("q한");
    // Windows의 터미널은 붙여넣은 글을 키로 친 것처럼 보낸다
    t.send(if cfg!(windows) { "붙\r임" } else { "\x1b[200~붙\r임\x1b[201~" });
    t.wait("임");
    // 저장한 뒤에 더 친 글자는 버릴 수 있다
    t.send("\x13");
    t.wait("저장했습니다");
    let saved = std::fs::read_to_string(r.root.join("README.md")).unwrap();
    assert_eq!(saved, "# shopq한붙\n임\n");
    t.typed("버림");
    t.send("\x03");
    t.wait("저장하지 않은 수정이 있습니다");
    t.send("\x1b");
    t.wait("Esc를 한 번 더");
    t.send("\x1b");
    t.wait("q 끝내기");
    t.caret(false);
    assert_eq!(std::fs::read_to_string(r.root.join("README.md")).unwrap(), saved);
    t.send("q");
    t.wait("\x1b[?1049l");
    assert!(t.end().success());
}

#[test]
fn edits_and_messages_are_drawn_without_a_key() {
    let r = Repo::new();
    git(&r.root, &["branch", "old"]);
    let (x, y) = Screen::open(&r.root).at("  old  ", true).unwrap();
    let mut t = Term::open(&r.root);
    t.wait("Git");
    // 찾는 동안에는 커서가 보인다
    t.send("\x10");
    t.wait("찾을 파일 이름을 치세요.");
    t.wait_from(0, "\x1b[?25h");
    assert!(cfg!(windows) || t.out.contains("\x1b[>1u"), "키보드 확장을 켜지 않음\n{:?}", t.out);
    t.send("\x1b");
    // 바로 이어 보내면 Esc 두 번으로 읽힌다
    t.caret(false);
    t.send("\x1b[<0;3;2M\x1b[<0;3;2m");
    t.wait("README.md");
    write(&r.root, "born.py", "a = 1\n");
    t.wait("born.py");
    // 보던 브랜치가 지워졌다는 알림이 떴다가 저절로 사라져 원래 줄이 다시 나온다
    t.send("1");
    t.wait("old");
    t.send(&format!("\x1b[<0;{0};{1}M\x1b[<0;{0};{1}m", x + 4, y + 1));
    t.wait("README.md");
    git(&r.root, &["branch", "-D", "old"]);
    t.wait("보고 있던 브랜치가 지워졌습니다");
    let seen = Instant::now();
    t.wait("클릭 정의와 사용하는 곳");
    assert!(seen.elapsed() < Duration::from_secs(10), "늦게 사라짐: {:?}", seen.elapsed());
    t.send("q");
    t.wait("\x1b[?1049l");
    assert!(t.end().success());
}

/// 창을 닫으면 프로그램도 끝난다. 닫힘 신호를 무시하게 켰으면(nohup) 다음에 그릴 때,
/// 길어도 20초 뒤에 끝난다
#[cfg(unix)]
#[test]
fn closing_the_window_ends_the_program() {
    for ignore in [false, true] {
        let r = Repo::new();
        let mut c = CommandBuilder::new("sh");
        let trap = if ignore { "trap '' HUP; " } else { "" };
        c.args(["-c", &format!("{trap}exec \"$0\" \"$1\""), env!("CARGO_BIN_EXE_peektree")]);
        c.arg(&r.root);
        let mut t = Term::start(c);
        t.wait("Git");
        let Term { mut child, _master: master, mut to, from, .. } = t;
        // 읽던 쪽이 글자를 하나 더 받고 끝나야 창이 완전히 닫힌다
        drop(from);
        to.write_all(b"\t").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        drop((to, master));
        let end = Instant::now() + Duration::from_secs(if ignore { 30 } else { 10 });
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > end {
                child.kill().unwrap();
                panic!("창을 닫아도 끝나지 않음. 신호 무시: {ignore}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn a_folder_that_is_not_a_repo_says_so() {
    let d = tempfile::tempdir().unwrap();
    let mut t = Term::open(d.path());
    t.wait("git 저장소가 아닙니다");
    assert!(!t.end().success());
    assert!(!t.out.contains("\x1b[?1049h"), "화면을 바꾸기 전에 알린다");
}

#[test]
fn options_answer_without_a_terminal() {
    let run = |a: &[&str]| Command::new(env!("CARGO_BIN_EXE_peektree")).args(a).output().unwrap();
    let text =
        |o: &Output| (o.status.success(), String::from_utf8_lossy(&[&*o.stdout, &*o.stderr].concat()).into_owned());
    for a in ["-h", "--help"] {
        let (ok, s) = text(&run(&[a]));
        assert!(ok && s.contains("쓰는 법: peektree [폴더]"), "{s}");
    }
    for a in ["-V", "--version"] {
        assert_eq!(text(&run(&[a])), (true, format!("peektree {}\n", env!("CARGO_PKG_VERSION"))));
    }
    let (ok, s) = text(&run(&["--nope"]));
    assert!(!ok && s.contains("모르는 옵션입니다: --nope") && s.contains("쓰는 법"), "{s}");
    assert_eq!(text(&run(&["."])), (false, "peektree는 터미널에서 실행해야 합니다\n".into()));
}
