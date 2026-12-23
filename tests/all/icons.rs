//! 트리의 폴더와 파일 앞에 놓이는 그림과, 그림을 못 그리는 터미널의 색 네모

use crate::common::{Repo, Screen, row, write};
use crossterm::event::{KeyCode, KeyModifiers};
use peektree::picture::Pictures;
use peektree::theme;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

/// 그림을 못 그리면 파일 종류를 색 네모로, 폴더를 굵은 이름으로 알린다
#[test]
fn without_pictures_colors_tell_the_kinds_apart() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    for t in ["전체 파일", "▸ src", "▸ app"] {
        s.click(t);
    }
    assert!(row(&s, "README.md").contains("  ■ README.md"), "{}", s.text());
    assert!(row(&s, "main.py").contains("│ │ ■ main.py"), "{}", s.text());
    let (md, py) = (s.color("■ README.md", true).0, s.color("■ main.py", true).0);
    assert_eq!(md, Color::Rgb(0x42, 0xa5, 0xf5));
    assert_ne!(md, py);
    let docs = &s.buf[s.at("docs", true).unwrap()];
    assert_eq!((docs.fg, docs.modifier), (theme::STRONG, Modifier::BOLD));
    assert_eq!(s.color("main.py", true).0, theme::INK);
}

const SIXEL: &[u8] = b"\x1b[6;20;10t\x1b[?62;4c";

/// 그림을 그릴 수 있는 터미널에서 연 화면
fn drawn(at: &std::path::Path, said: &[u8]) -> Screen {
    let mut s = Screen::raw(at, 160, 40, None);
    s.ui.pictures = Pictures::new(said, None);
    s.settle();
    s.click("전체 파일");
    s
}

/// 글자 앞에 그림이 놓인 칸
fn picture(s: &Screen, name: &str) -> (u16, u16) {
    let (x, y) = s.at(name, true).unwrap_or_else(|| panic!("{name}이 없음"));
    (x - 3, y)
}

/// 다음 화면을 그릴 때 다시 보내는 칸
fn sent(old: &Buffer, new: &Buffer) -> Vec<(u16, u16)> {
    old.diff(new).iter().map(|c| (c.0, c.1)).collect()
}

#[test]
fn pictures_stand_before_the_names() {
    let r = Repo::new();
    let mut s = drawn(&r.root, SIXEL);
    let is = |s: &Screen, n: &str| s.buf[picture(s, n)].symbol().to_string();
    let shut = is(&s, "src");
    assert!(shut.contains("\x1bP0;1q\"1;1;20;20"), "{shut:?}");
    assert_ne!(shut, is(&s, "README.md"));
    // 화살표는 그대로 있다
    let (x, y) = picture(&s, "src");
    assert_eq!(s.buf[(x - 2, y)].symbol(), "▸");
    s.click("src");
    assert_ne!(shut, is(&s, "src"), "펼치면 열린 폴더가 된다");
    // 줄의 바탕색이 바뀌면 그림의 바탕도 바뀐다
    let plain = is(&s, "README.md");
    s.click("README.md");
    assert_ne!(plain, is(&s, "README.md"));
}

/// 그림이 있던 자리에 빈칸이 오면 두 칸을 모두 다시 보내 남은 그림을 지운다
#[test]
fn a_picture_that_leaves_is_wiped() {
    let r = Repo::new();
    let mut s = drawn(&r.root, SIXEL);
    let (x, y) = picture(&s, "README.md");
    let old = s.buf.clone();
    s.draw();
    assert_eq!(sent(&old, &s.buf), [], "그대로인 그림은 다시 보내지 않는다");
    s.click("Git");
    let sent = sent(&old, &s.buf);
    assert!(sent.contains(&(x, y)) && sent.contains(&(x + 1, y)), "{sent:?}");
    assert!(!s.buf.content.iter().any(|c| c.symbol().contains("\x1bP")));
}

/// 떠 있는 창이 그림을 반만 가려도 창 위로 비치지 않는다
#[test]
fn a_window_over_a_picture_hides_it() {
    let r = Repo::new();
    for n in 0..30 {
        write(&r.root, &format!("f{n:02}.py"), "a = 1\n");
    }
    let mut s = drawn(&r.root, SIXEL);
    let count = |s: &Screen| s.buf.content.iter().filter(|c| c.symbol().contains("\x1bP")).count();
    let before = count(&s);
    s.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
    let hidden = count(&s);
    s.key(KeyCode::Esc, KeyModifiers::NONE);
    assert_eq!(count(&s), before);
    assert!(hidden <= before);
    // 표시로 쓴 글자가 화면에 나가지 않는다
    assert!(!s.text().contains('\u{f0000}'));
}

/// kitty 방식은 그림을 한 번만 보내고 자리 글자를 놓는다
#[test]
fn kitty_pictures_are_sent_once() {
    let r = Repo::new();
    let mut s = drawn(&r.root, b"\x1b_Gi=1;OK\x1b\\\x1b[?62;22c");
    let (x, y) = picture(&s, "README.md");
    assert_eq!(s.buf[(x, y)].symbol(), "\u{10eeee}\u{305}\u{305}");
    assert_eq!(s.buf[(x + 1, y)].symbol(), "\u{10eeee}\u{305}\u{30d}");
    let id = s.buf[(x, y)].fg;
    assert_ne!(id, s.buf[picture(&s, "src")].fg);
    let out = s.ui.pictures.as_mut().unwrap().take();
    let Color::Rgb(r, g, b) = id else { panic!("{id:?}") };
    let id = u32::from_be_bytes([0, r, g, b]);
    assert_eq!(out.matches(&format!("a=T,U=1,q=2,i={id},")).count(), 1, "{out:?}");
    s.click("Git");
    s.click("전체 파일");
    assert_eq!(s.ui.pictures.as_mut().unwrap().take(), "");
}
