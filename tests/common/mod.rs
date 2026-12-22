//! 임시 저장소를 만들고, 실제 화면을 글자로 그려 눌러 보는 시험 도구

#![allow(dead_code)]

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use peektree::app::{App, Msg};
use peektree::ui::Ui;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};

pub struct Repo {
    _dir: tempfile::TempDir,
    pub root: PathBuf,
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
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

impl Repo {
    pub fn new() -> Self {
        let d = tempfile::tempdir().unwrap();
        let root = peektree::git::canon(d.path()).join("shop");
        std::fs::create_dir_all(&root).unwrap();
        git(&root, &["init", "-qb", "main"]);
        write(&root, ".gitignore", "wt/\n.venv/\n");
        write(&root, "src/app/util.py", "def named(x):\n    return x\n\n\nLIMIT = 3\n");
        write(&root, "src/app/main.py", "from app.util import named\n\n\ndef go(a):\n    return named(a)\n");
        write(&root, "docs/a.md", "# 안내\n");
        write(&root, "README.md", "# shop\n");
        commit(&root, "처음");
        Self { _dir: d, root }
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
    pub buf: Buffer,
}

impl Screen {
    pub fn open(at: &Path) -> Self {
        Self::sized(at, 160, 40, false)
    }

    pub fn sized(at: &Path, w: u16, h: u16, watch: bool) -> Self {
        let (tx, rx) = channel();
        let app = App::open(at, tx, watch).unwrap();
        let mut s = Self { app, ui: Ui::default(), rx, buf: Buffer::empty(Rect::new(0, 0, w, h)) };
        s.settle();
        s
    }

    pub fn draw(&mut self) {
        self.buf.reset();
        self.ui.draw(&mut self.app, &mut self.buf);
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
                    let c = self.buf[(x, y)].symbol();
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

    pub fn text(&self) -> String {
        self.lines().join("\n")
    }

    /// 글자가 있는 칸. 왼쪽 목록은 `left`, 코드는 `right`
    pub fn at(&self, t: &str, left: bool) -> Option<(u16, u16)> {
        let split = self.app.shape.width + 1;
        let split = self.buf.area.width - split;
        for y in 0..self.buf.area.height {
            let range = if left { 0..split } else { split..self.buf.area.width };
            let mut cols = vec![];
            let mut s = String::new();
            let mut skip = 0;
            for x in range {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let c = self.buf[(x, y)].symbol();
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

    fn mouse(&mut self, kind: MouseEventKind, at: (u16, u16), m: KeyModifiers) {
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
