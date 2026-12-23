//! 트리의 폴더와 파일 앞에 놓이는 그림과, 그림을 못 그리는 터미널의 이모지

use crate::common::{Repo, Screen, git, row, write};
use crossterm::event::{KeyCode, KeyModifiers, MouseEventKind};
use peektree::app::Tab;
use peektree::picture::Pictures;
use peektree::theme;
use peektree::watch::Dirty;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

/// 그림을 못 그리면 폴더와 파일 앞에 종류에 맞는 이모지를 놓는다
#[test]
fn without_pictures_emoji_tell_the_kinds_apart() {
    let r = Repo::new();
    for f in ["Makefile", "main.rs", "architecture.md", "strange.zzz"] {
        write(&r.root, f, "x\n");
    }
    let mut s = Screen::open(&r.root);
    for t in ["파일", "▸ 📁 src/app"] {
        s.click(t);
    }
    for (name, want) in [
        ("docs", " ▸ 📁 docs"),
        ("src/app", " ▾ 📂 src/app"),
        ("main.py", " │  🐍 main.py"),
        (".gitignore", "   🔧 .gitignore"),
        ("Makefile", "   🔧 Makefile"),
        ("README.md", "   📝 README.md"),
        ("architecture.md", "   📝 architecture.md"),
        ("main.rs", "   🦀 main.rs"),
        ("strange.zzz", "   📄 strange.zzz"),
    ] {
        assert!(row(&s, name).contains(want), "{name}\n{}", s.text());
    }
    s.misses("■");
    let docs = &s.buf[s.at("docs", true).unwrap()];
    assert_eq!((docs.fg, docs.modifier), (theme::INK, Modifier::empty()));
    // 고친 파일을 보여 주는 메뉴도 같다
    for menu in ["diff", "미커밋"] {
        s.menu(menu);
        s.sees("🦀 main.rs");
    }
}

const SIXEL: &[u8] = b"\x1b[6;20;10t\x1b[?62;4c";

/// 그림을 그릴 수 있는 터미널에서 연 화면
fn drawn(at: &std::path::Path, said: &[u8]) -> Screen {
    let mut s = Screen::raw(at, 160, 40, None);
    s.ui.pictures = Pictures::new(said, None);
    s.settle();
    s.key(KeyCode::Char('2'), KeyModifiers::NONE);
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
    s.key(KeyCode::Char('5'), KeyModifiers::NONE);
    let sent = sent(&old, &s.buf);
    assert!(sent.contains(&(x, y)) && sent.contains(&(x + 1, y)), "{sent:?}");
    assert!(!(5..160).any(|x| (0..40).any(|y| s.buf[(x, y)].symbol().contains("\x1bP"))));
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
    s.key(KeyCode::Char('1'), KeyModifiers::NONE);
    s.key(KeyCode::Char('2'), KeyModifiers::NONE);
    assert_eq!(s.ui.pictures.as_mut().unwrap().take(), "");
}

/// Git 목록의 묶음은 옅은 띠와 그림으로 나뉘고, 브랜치와 워크트리는 그 그림 바로 아래에 선다
#[test]
fn the_git_list_has_bands_and_pictures() {
    let r = Repo::new();
    git(&r.root, &["branch", "work"]);
    r.tree("aa");
    let mut s = drawn(&r.root, SIXEL);
    s.key(KeyCode::Char('1'), KeyModifiers::NONE);
    let left = |s: &Screen, n: &str| s.at(n, true).unwrap_or_else(|| panic!("{n}이 없음\n{}", s.text()));
    let is = |s: &Screen, n: &str| s.buf[picture(s, n)].symbol().to_string();
    for n in ["브랜치", "원격", "커밋 그래프", "워크트리"] {
        let (x, y) = left(&s, n);
        assert!(is(&s, n).contains("\x1bP"), "{n}\n{}", s.text());
        assert_eq!(s.buf[(x, y)].bg, theme::BAND, "{n}");
    }
    for (n, over) in [("work", "브랜치"), ("main", "브랜치"), ("aa", "워크트리")] {
        assert!(is(&s, n).contains("\x1bP"), "{n}");
        assert_eq!(left(&s, n).0, left(&s, over).0, "{n}");
        assert_eq!(s.buf[left(&s, n)].bg, theme::SIDE, "{n}");
    }
    // 메인 폴더에 꺼낸 브랜치만 그림의 색이 다르다
    assert_ne!(is(&s, "main"), is(&s, "work"));
    s.misses("●");
    assert_eq!(s.size("브랜치"), Some(2));
}

/// 그림을 그리는 터미널의 메뉴는 네 칸에 두 줄짜리 그림 다섯 개다. 이름은 마우스를 올리면 나온다
#[test]
fn the_menu_is_made_of_pictures() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    let mut s = drawn(&r.root, SIXEL);
    assert_eq!(s.app.shape.width, 160 - 5 - 36 - 1);
    let is = |s: &Screen, y: u16| s.buf[(1, y)].symbol().to_string();
    for y in 0..10 {
        assert!(is(&s, y).contains("\x1bP0;1q\"1;1;40;20"), "{y}번째 줄");
    }
    assert!(!is(&s, 10).contains("\x1bP"));
    for t in ["Git", "diff", "커밋"] {
        s.misses(t);
    }
    // 커밋하지 않은 변경이 생기면 점이 찍힌다. 개수는 없다
    let plain = is(&s, 7);
    write(&r.root, "new.py", "a = 1\n");
    s.app.dirty(Dirty::Tree(r.root.clone()));
    s.settle();
    assert_ne!(is(&s, 7), plain);
    // 마우스를 올리면 이름이 옆에 나오고, 치우면 사라진다
    let dark = is(&s, 7);
    s.mouse(MouseEventKind::Moved, (2, 7), KeyModifiers::NONE);
    s.settle();
    s.sees(" 미커밋");
    assert_ne!(is(&s, 7), dark);
    s.mouse(MouseEventKind::Moved, (100, 20), KeyModifiers::NONE);
    s.settle();
    s.misses("미커밋");
    // 둘째 줄을 눌러도 메뉴가 바뀌고, 다시 누르면 목록이 접힌다
    s.left_click((3, 7));
    assert_eq!(s.app.tab, Tab::Changes);
    s.left_click((3, 6));
    assert_eq!(s.app.shape.width, 160 - 5 - 1);
}

/// 그림 다섯 개가 들어가지 않는 낮은 창에서는 글자 메뉴를 쓴다
#[test]
fn a_low_window_keeps_the_menu_in_letters() {
    let r = Repo::new();
    let mut s = drawn(&r.root, SIXEL);
    s.buf.resize(Rect::new(0, 0, 160, 10));
    s.settle();
    for t in ["Git", "파일", "diff", "미커밋", "커밋"] {
        s.sees(t);
    }
    s.buf.resize(Rect::new(0, 0, 160, 11));
    s.settle();
    s.misses("미커밋");
}
