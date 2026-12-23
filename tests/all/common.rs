//! 임시 저장소를 만들고, 실제 화면을 글자로 그려 눌러 보는 시험 도구

#![allow(dead_code)]

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use peektree::app::{App, Msg};
use peektree::ui::Ui;
use peektree::watch::How;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

pub const NONE: KeyModifiers = KeyModifiers::NONE;

pub struct Repo {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new(peektree::git::program())
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "protocol.file.allow=always",
            "-c",
            "commit.gpgsign=false",
            // 커밋한 뒤 git이 뒤에서 따로 정리하면, 복사하는 동안 파일이 생겼다 없어진다
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

pub fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

pub fn commit(dir: &Path, m: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-qm", m, "--allow-empty"]);
}

/// 시험마다 쓰는 저장소. 한 번만 만들고 복사해 git을 덜 부른다
static SHOP: LazyLock<Repo> = LazyLock::new(|| {
    let r = Repo::empty();
    git(&r.root, &["init", "-qb", "main", "--template="]);
    write(&r.root, ".gitignore", "wt/\n.venv/\n");
    write(&r.root, "src/app/util.py", "def named(x):\n    return x\n\n\nLIMIT = 3\n");
    write(&r.root, "src/app/main.py", "from app.util import named\n\n\ndef go(a):\n    return named(a)\n");
    write(&r.root, "docs/a.md", "# 안내\n");
    write(&r.root, "README.md", "# shop\n");
    commit(&r.root, "처음");
    r
});

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

impl Repo {
    fn empty() -> Self {
        let d = tempfile::tempdir().unwrap();
        let root = peektree::git::canon(d.path()).join("shop");
        std::fs::create_dir_all(&root).unwrap();
        Self { _dir: d, root }
    }

    pub fn new() -> Self {
        let r = Self::empty();
        copy(&SHOP.root, &r.root);
        r
    }

    /// 새 워크트리
    pub fn tree(&self, name: &str) -> PathBuf {
        let p = self.root.join("wt").join(name);
        git(&self.root, &["worktree", "add", "-q", "--detach", p.to_str().unwrap()]);
        p
    }
}

pub struct Screen {
    pub app: App,
    pub ui: Ui,
    pub rx: Receiver<Msg>,
    /// 클립보드에 넣은 것. 시험은 진짜 클립보드를 건드리지 않는다
    pub copied: Arc<Mutex<Vec<String>>>,
    pub buf: Buffer,
    /// 터미널 커서가 놓이는 칸
    pub caret: Option<(u16, u16)>,
}

/// 칸에 보이는 글자. sixel 그림은 빈칸으로 본다
fn shown(c: &str) -> &str {
    if c.starts_with('\u{1b}') { "  " } else { c }
}

impl Screen {
    pub fn open(at: &Path) -> Self {
        Self::sized(at, 160, 40, false)
    }

    pub fn sized(at: &Path, w: u16, h: u16, watch: bool) -> Self {
        let mut s = Self::raw(at, w, h, watch.then_some(peektree::watch::how));
        s.settle();
        s
    }

    /// 아직 아무것도 읽지 않은 화면
    pub fn raw(at: &Path, w: u16, h: u16, how: Option<fn(&Path) -> How>) -> Self {
        let (tx, rx) = channel();
        let mut app = App::open(at, tx, how).unwrap();
        let copied = Arc::<Mutex<Vec<String>>>::default();
        let to = copied.clone();
        app.copy = Arc::new(move |t| {
            to.lock().unwrap().push(t.into());
            Ok(None)
        });
        Self { app, ui: Ui::default(), rx, copied, buf: Buffer::empty(Rect::new(0, 0, w, h)), caret: None }
    }

    pub fn draw(&mut self) {
        self.buf.reset();
        self.caret = self.ui.draw(&mut self.app, &mut self.buf);
    }

    pub fn settle(&mut self) {
        self.draw();
        self.app.settle(&self.rx);
        self.draw();
        self.app.settle(&self.rx);
        self.app.hover = None;
        self.app.tick();
        self.draw();
    }

    pub fn lines(&self) -> Vec<String> {
        let a = self.buf.area;
        (0..a.height)
            .map(|y| {
                let mut s = String::new();
                let mut skip = 0;
                for x in 0..a.width {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    let c = shown(self.buf[(x, y)].symbol());
                    skip = peektree::text::width(c).saturating_sub(1);
                    s += c;
                }
                s.trim_end().to_string()
            })
            .collect()
    }

    /// 오른쪽 코드 칸의 글자
    pub fn code(&self) -> Vec<String> {
        let a = self.buf.area;
        let x = a.width - self.app.shape.width - 1;
        (0..a.height - 1).map(|y| (x..a.width).map(|x| self.buf[(x, y)].symbol()).collect::<String>()).collect()
    }

    /// 왼쪽 목록의 줄들. 메뉴와 맨 위의 이름은 뺀다
    pub fn list(&self) -> Vec<String> {
        let end = self.buf.area.width - self.app.shape.width - 1;
        (1..self.buf.area.height - 1).map(|y| self.cut(self.ui.bar..end, y)).collect()
    }

    /// 목록 맨 위의 이름. 지금 보고 있는 워크트리나 브랜치다
    pub fn head(&self) -> String {
        let end = self.buf.area.width - self.app.shape.width - 1;
        self.cut(self.ui.bar..end, 0).trim_end_matches('⌕').trim().into()
    }

    /// Git 목록의 묶음 이름 오른쪽 끝에 놓인 개수
    pub fn size(&self, name: &str) -> Option<usize> {
        let of = |l: &String| l.trim_start_matches([' ', '❯', '▸', '▾']).strip_prefix(name)?.trim().parse().ok();
        self.list().iter().find_map(of)
    }

    /// 한 줄의 어느 칸부터 어느 칸까지의 글자
    fn cut(&self, x: std::ops::Range<u16>, y: u16) -> String {
        let mut end = x.start;
        let mut s = String::new();
        for x in x {
            if x >= end {
                let c = shown(self.buf[(x, y)].symbol());
                end = x + peektree::text::width(c).max(1) as u16;
                s += c;
            }
        }
        s.trim_end().into()
    }

    /// 왼쪽 끝의 메뉴가 놓인 줄
    fn menu_at(&self, name: &str) -> Option<u16> {
        (0..self.buf.area.height - 1).find(|y| self.cut(1..self.ui.bar, *y) == name)
    }

    /// 메뉴 이름 아래의 개수
    pub fn count(&self, name: &str) -> Option<usize> {
        self.cut(1..self.ui.bar, self.menu_at(name)? + 1).replace(',', "").parse().ok()
    }

    #[track_caller]
    pub fn menu(&mut self, name: &str) {
        let y = self.menu_at(name).unwrap_or_else(|| panic!("메뉴에 “{name}”가 없음\n{}", self.text()));
        self.left_click((1, y));
    }

    /// 개수를 확인하고 메뉴를 누른다
    #[track_caller]
    pub fn menu_of(&mut self, name: &str, n: usize) {
        assert_eq!(self.count(name), Some(n), "{name}\n{}", self.text());
        self.menu(name);
    }

    pub fn text(&self) -> String {
        self.lines().join("\n")
    }

    /// 글자가 있는 칸. 왼쪽 목록은 `left`, 코드는 `right`
    pub fn at(&self, t: &str, left: bool) -> Option<(u16, u16)> {
        let split = self.app.shape.width + 1;
        let split = self.buf.area.width - split;
        // 목록에서는 맨 위의 이름보다 목록의 줄이 먼저다
        let first = u16::from(left);
        for y in (first..self.buf.area.height).chain(0..first) {
            let range = if left { 0..split } else { split..self.buf.area.width };
            let mut cols = vec![];
            let mut s = String::new();
            let mut skip = 0;
            for x in range {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let c = shown(self.buf[(x, y)].symbol());
                skip = peektree::text::width(c).saturating_sub(1);
                for _ in 0..c.len() {
                    cols.push(x);
                }
                s += c;
            }
            if let Some(i) = s.find(t) {
                return Some((cols[i], y));
            }
        }
        None
    }

    pub fn mouse(&mut self, kind: MouseEventKind, at: (u16, u16), m: KeyModifiers) {
        let e = MouseEvent { kind, column: at.0, row: at.1, modifiers: m };
        self.ui.event(&mut self.app, Event::Mouse(e));
    }

    #[track_caller]
    fn press(&mut self, t: &str, left: bool, m: KeyModifiers) {
        let at = self.at(t, left).unwrap_or_else(|| panic!("화면에 “{t}”가 없음\n{}", self.text()));
        self.mouse(MouseEventKind::Down(MouseButton::Left), at, m);
        self.settle();
    }

    /// 왼쪽 목록에서 누른다
    #[track_caller]
    pub fn click(&mut self, t: &str) {
        self.press(t, true, KeyModifiers::NONE);
    }

    #[track_caller]
    pub fn click_right(&mut self, t: &str) {
        self.press(t, false, KeyModifiers::NONE);
    }

    /// 코드의 이름을 Cmd나 Ctrl을 누른 채 누른다
    #[track_caller]
    pub fn jump(&mut self, t: &str) {
        self.press(t, false, KeyModifiers::CONTROL);
    }

    pub fn wheel(&mut self, left: bool, n: usize, down: bool) {
        let at = (if left { 5 } else { self.buf.area.width - 10 }, 10);
        for _ in 0..n {
            self.mouse(
                if down { MouseEventKind::ScrollDown } else { MouseEventKind::ScrollUp },
                at,
                KeyModifiers::NONE,
            );
        }
        self.settle();
    }

    pub fn key(&mut self, c: KeyCode, m: KeyModifiers) {
        self.ui.event(&mut self.app, Event::Key(KeyEvent::new(c, m)));
        self.settle();
    }

    pub fn typed(&mut self, s: &str) {
        for c in s.chars() {
            self.key(KeyCode::Char(c), KeyModifiers::NONE);
        }
    }

    /// 화면 어디에 있든 글자가 놓인 칸
    #[track_caller]
    pub fn spot(&self, t: &str) -> (u16, u16) {
        let l = self.lines();
        let y = l.iter().position(|l| l.contains(t)).unwrap_or_else(|| panic!("화면에 “{t}”가 없음\n{}", self.text()));
        (peektree::text::width(&l[y][..l[y].find(t).unwrap()]) as u16, y as u16)
    }

    pub fn left_click(&mut self, at: (u16, u16)) {
        self.mouse(MouseEventKind::Down(MouseButton::Left), at, KeyModifiers::NONE);
        self.settle();
    }

    /// 코드 칸 맨 위에 보이는 줄의 번호
    #[track_caller]
    pub fn first(&self) -> usize {
        let c = self.code();
        c[1].split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or_else(|| panic!("{}", self.text()))
    }

    /// 방향키로 고른 줄
    #[track_caller]
    pub fn picked(&self) -> String {
        let top = self.app.tops.get(&self.app.tab).copied().unwrap_or(0);
        let l = self.list()[self.app.cursor.expect("고른 줄이 없음") - top].clone();
        assert!(l.starts_with('❯'), "{l}\n{}", self.text());
        l
    }

    #[track_caller]
    pub fn sees(&self, t: &str) {
        assert!(self.text().contains(t), "화면에 “{t}”가 없음\n{}", self.text());
    }

    #[track_caller]
    pub fn misses(&self, t: &str) {
        assert!(!self.text().contains(t), "화면에 “{t}”가 있음\n{}", self.text());
    }

    /// 글자가 놓인 자리의 글자색과 바탕색
    #[track_caller]
    pub fn color(&self, t: &str, left: bool) -> (Color, Color) {
        let at = self.at(t, left).unwrap_or_else(|| panic!("화면에 “{t}”가 없음\n{}", self.text()));
        let c = &self.buf[at];
        (c.fg, c.bg)
    }

    /// 눈으로 볼 수 있게 화면을 HTML로 남긴다
    pub fn html(&self) -> String {
        let hex = |c: Color, d: &str| match c {
            Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
            _ => d.into(),
        };
        let a = self.buf.area;
        let mut o = String::from(
            "<meta charset=utf-8><body style='margin:0;background:#000'><pre style=\"margin:0;font:14px/20px D2Coding,Menlo,monospace\">",
        );
        for y in 0..a.height {
            let mut skip = 0;
            for x in 0..a.width {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let c = &self.buf[(x, y)];
                let w = peektree::text::width(c.symbol()).max(1);
                skip = w - 1;
                let s = c.symbol().replace('&', "&amp;").replace('<', "&lt;");
                let bold = if c.modifier.contains(ratatui::style::Modifier::BOLD) { "font-weight:700;" } else { "" };
                let line = if c.modifier.contains(ratatui::style::Modifier::UNDERLINED) {
                    "text-decoration:underline;"
                } else {
                    ""
                };
                o += &format!(
                    "<span style='display:inline-block;width:{w}ch;overflow:hidden;vertical-align:top;height:20px;{bold}{line}color:{};background:{}'>{s}</span>",
                    hex(c.fg, "#ccc"),
                    hex(c.bg, "#1e1e1e")
                );
            }
            o.push('\n');
        }
        o + "</pre>"
    }
}

#[track_caller]
pub fn row(s: &Screen, t: &str) -> String {
    s.lines().into_iter().find(|l| l.contains(t)).unwrap_or_else(|| panic!("“{t}” 줄이 없음\n{}", s.text()))
}

#[track_caller]
pub fn index(s: &Screen, t: &str) -> usize {
    s.lines().iter().position(|l| l.contains(t)).unwrap_or_else(|| panic!("“{t}” 줄이 없음\n{}", s.text()))
}

#[track_caller]
pub fn need_ty() {
    let ty = peektree::lsp::find_ty(Path::new("/x"), Path::new("/x"));
    assert!(ty.is_some(), "이 시험에는 ty가 필요합니다: uv tool install ty");
}

#[track_caller]
pub fn long(n: usize) -> String {
    (1..=n).map(|i| format!("v{i} = {i}\n")).collect()
}

/// 화면이 바뀔 때까지 기다린다
#[track_caller]
pub fn until(s: &mut Screen, what: &str, ok: impl Fn(&Screen) -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        s.settle();
        if ok(s) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("10초 안에 바뀌지 않음: {what}\n{}", s.text());
}
