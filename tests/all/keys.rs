//! 키보드와 마우스로 할 수 있는 일을 하나씩 해 본다.

use crate::common::{NONE, Repo, Screen, commit, git, index, long, need_ty, write};
use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use peektree::app::{Tab, UseRow, Uses};
use peektree::lsp::Place;
use peektree::theme;
use peektree::ui::Ui;
use ratatui::layout::Rect;
use ratatui::style::Color;

const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const ALT: KeyModifiers = KeyModifiers::ALT;
const LEFT: MouseEventKind = MouseEventKind::Down(MouseButton::Left);

/// 200줄짜리 파일을 연 화면
fn reading() -> (Repo, Screen) {
    let r = Repo::new();
    write(&r.root, "long.py", &long(200));
    commit(&r.root, "긴 파일");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("long.py");
    (r, s)
}

fn resize(s: &mut Screen, w: u16, h: u16) {
    s.buf.resize(Rect::new(0, 0, w, h));
    s.settle();
}

#[test]
fn keys_move_the_code() {
    let (_r, mut s) = reading();
    // 코드 칸은 38줄이고, 한 번에 두 줄을 겹쳐 36줄씩 넘긴다
    for (key, m, want) in [
        ('j', NONE, 2),
        ('ㅓ', NONE, 3),
        ('k', NONE, 2),
        ('ㅏ', NONE, 1),
        (' ', NONE, 37),
        ('d', CTRL, 55),
        ('ㅇ', CTRL, 73),
        ('u', CTRL, 55),
        ('ㅕ', CTRL, 37),
    ] {
        s.key(KeyCode::Char(key), m);
        assert_eq!(s.first(), want, "{key}");
    }
    for (key, want) in [(KeyCode::PageUp, 1), (KeyCode::PageDown, 37), (KeyCode::End, 163), (KeyCode::Home, 1)] {
        s.key(key, NONE);
        assert_eq!(s.first(), want, "{key:?}");
    }
    // 쓰지 않는 키는 아무 일도 하지 않는다
    let seen = s.text();
    for (key, m) in [(KeyCode::Char('x'), NONE), (KeyCode::Char('j'), CTRL), (KeyCode::F(5), NONE)] {
        s.key(key, m);
        assert_eq!(s.text(), seen, "{key:?}");
    }
    assert!(!s.app.quit);
    s.key(KeyCode::Char('ㅂ'), NONE);
    assert!(s.app.quit);
}

#[test]
fn ctrl_c_quits_even_while_finding() {
    let (_r, mut s) = reading();
    s.key(KeyCode::Char('p'), CTRL);
    s.key(KeyCode::Char('q'), NONE);
    assert!(!s.app.quit, "찾는 글자로 들어간다");
    s.key(KeyCode::Char('c'), CTRL);
    assert!(s.app.quit);
}

#[test]
fn tab_goes_around_the_menus() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 고침\n");
    git(&r.root, &["stash", "push", "-qm", "잠깐"]);
    let mut s = Screen::open(&r.root);
    for want in [Tab::Files, Tab::All, Tab::Changes, Tab::Commits, Tab::Git] {
        s.key(KeyCode::Tab, NONE);
        assert_eq!(s.app.tab, want);
    }
    s.key(KeyCode::BackTab, NONE);
    assert_eq!(s.app.tab, Tab::Commits);
    s.key(KeyCode::Char('1'), NONE);
    s.click("▸ stash");
    s.click("잠깐");
    // stash에는 메뉴가 둘뿐이다
    assert_eq!(s.app.tab, Tab::Changes);
    s.key(KeyCode::Char('5'), NONE);
    assert_eq!(s.app.tab, Tab::Changes);
    s.key(KeyCode::Tab, NONE);
    assert_eq!(s.app.tab, Tab::Git);
}

#[test]
fn arrows_choose_fold_and_open() {
    let r = Repo::new();
    r.tree("aa");
    let mut s = Screen::open(&r.root);
    // 보고 있는 줄에서 시작한다
    s.key(KeyCode::Down, NONE);
    assert!(s.picked().contains("aa"));
    s.key(KeyCode::Down, NONE);
    assert!(s.picked().contains("aa"), "끝에서는 멈춘다");
    // 워크트리는 접을 것이 없다
    s.key(KeyCode::Left, NONE);
    s.sees("  aa");
    s.key(KeyCode::Up, NONE);
    s.key(KeyCode::Up, NONE);
    assert!(s.picked().contains("▾ 워크트리"));
    s.key(KeyCode::Right, NONE);
    assert!(s.picked().contains("▾ 워크트리"), "이미 펼쳐져 있다");
    s.key(KeyCode::Left, NONE);
    assert!(s.picked().contains("▸ 워크트리"));
    s.misses("  aa");
    s.key(KeyCode::Enter, NONE);
    s.sees("  aa");
    s.key(KeyCode::Esc, NONE);
    assert_eq!(s.app.cursor, None);
    let seen = s.text();
    s.key(KeyCode::Enter, NONE);
    s.key(KeyCode::Right, NONE);
    assert_eq!(s.text(), seen, "고른 줄이 없으면 아무 일도 하지 않는다");
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Enter, NONE);
    assert_eq!(s.head(), "aa", "{}", s.text());
    assert_eq!(s.app.tab, Tab::Files);
}

#[test]
fn arrows_fold_folders_and_commits() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "src/one.py", "a = 1\n");
    commit(&r.root, "첫 작업");
    write(&r.root, "src/two.py", "b = 2\n");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    // 고른 것도 보는 것도 없으면 위에서부터, 거꾸로는 아래에서부터
    s.key(KeyCode::Up, NONE);
    assert!(s.picked().contains("README.md"));
    s.key(KeyCode::Esc, NONE);
    s.key(KeyCode::Down, NONE);
    assert!(s.picked().contains("▸ 📁 docs"));
    s.key(KeyCode::Right, NONE);
    s.sees("▾ 📂 docs");
    s.sees("a.md");
    s.key(KeyCode::Left, NONE);
    s.misses("a.md");
    s.menu_of("미커밋", 1);
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Left, NONE);
    s.sees("▸ 📁 src");
    s.misses("two.py");
    s.key(KeyCode::Right, NONE);
    s.sees("two.py");
    // 커밋은 두 줄이지만 한 번에 고르고, 첫 줄에 선다
    s.key(KeyCode::Char('5'), NONE);
    s.key(KeyCode::Up, NONE);
    assert!(s.picked().contains("첫 작업"), "{}", s.text());
    s.key(KeyCode::Right, NONE);
    s.sees("one.py");
    s.key(KeyCode::Left, NONE);
    s.misses("one.py");
    // 눌러서도 펼치고 접는다
    s.click("첫 작업");
    s.sees("one.py");
    s.click("첫 작업");
    s.misses("one.py");
}

#[test]
fn the_chosen_line_stays_on_screen() {
    let r = Repo::new();
    for i in 0..60 {
        write(&r.root, &format!("f{i:02}.py"), "x = 1\n");
    }
    let mut s = Screen::sized(&r.root, 160, 20, false);
    s.menu("diff");
    // 기준과 합계 줄이 위에 고정되어 있다
    for i in 0..60 {
        s.key(KeyCode::Down, NONE);
        assert!(s.picked().contains(&format!("f{i:02}.py")), "{}", s.picked());
    }
    for i in (0..59).rev() {
        s.key(KeyCode::Up, NONE);
        assert!(s.picked().contains(&format!("f{i:02}.py")), "{}", s.picked());
        s.sees("60개 파일 +60");
    }
}

#[test]
fn finding_by_keyboard() {
    let r = Repo::new();
    for i in 0..60 {
        write(&r.root, &format!("many/f{i:02}.py"), "x = 1\n");
    }
    commit(&r.root, "많은 파일");
    let mut s = Screen::open(&r.root);
    s.key(KeyCode::Char('p'), CTRL);
    s.sees("찾을 파일 이름을 치세요.");
    // 폴더 이름으로도 찾는다
    s.typed("MANY");
    s.sees("65개 중 60개");
    let pick = |s: &Screen| s.lines().into_iter().find(|l| l.contains("│❯")).unwrap_or_default();
    assert!(pick(&s).contains("f00.py"));
    s.key(KeyCode::PageDown, NONE);
    assert!(pick(&s).contains("f18.py"), "{}", pick(&s));
    s.key(KeyCode::Up, NONE);
    assert!(pick(&s).contains("f17.py"));
    s.key(KeyCode::PageUp, NONE);
    assert!(pick(&s).contains("f00.py"));
    s.wheel(false, 2, true);
    s.misses("f05.py");
    s.sees("f06.py");
    // 쓰지 않는 키
    let seen = s.text();
    s.key(KeyCode::Char('x'), CTRL);
    s.key(KeyCode::F(5), NONE);
    assert_eq!(s.text(), seen);
    s.key(KeyCode::Char('u'), CTRL);
    s.sees("찾을 파일 이름을 치세요.");
    s.key(KeyCode::Char('ㅔ'), CTRL);
    s.misses("찾을 파일 이름을 치세요.");
    s.click("⌕");
    s.sees("찾을 파일 이름을 치세요.");
    s.key(KeyCode::Esc, NONE);
    s.misses("찾을 파일 이름을 치세요.");
}

#[test]
fn finding_by_mouse_and_paste() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    // 찾는 중이 아니면 붙여 넣은 글자는 버린다
    let seen = s.text();
    assert!(s.ui.event(&mut s.app, Event::Paste("q".into())));
    s.settle();
    assert_eq!((s.text(), s.app.quit), (seen, false));
    s.key(KeyCode::Char('p'), CTRL);
    s.ui.event(&mut s.app, Event::Paste("util\n".into()));
    s.settle();
    s.sees("5개 중 1개");
    // 창 안의 빈 곳은 그대로, 창 밖은 닫는다
    s.left_click(s.spot("5개 중 1개"));
    s.sees("5개 중 1개");
    s.left_click((0, 39));
    s.misses("5개 중 1개");
    s.key(KeyCode::Char('p'), CTRL);
    s.typed("util");
    s.left_click(s.spot("util.py"));
    s.sees("LIMIT = 3");
    // 긴 이름은 끝이 보인다
    s.key(KeyCode::Char('p'), CTRL);
    s.typed(&format!("{}끝", "가".repeat(80)));
    s.sees("가끝");
    let l = &s.lines()[s.spot("가끝").1 as usize];
    assert!(peektree::text::width(l) <= 160 && l.matches('가').count() < 50, "{l}");
}

#[test]
fn other_events_do_not_redraw() {
    let (_r, mut s) = reading();
    let mut send = |e| s.ui.event(&mut s.app, e);
    assert!(send(Event::Resize(1, 1)));
    assert!(!send(Event::FocusGained));
    let e = |column, modifiers| {
        Event::Mouse(crossterm::event::MouseEvent { kind: MouseEventKind::Moved, column, row: 9, modifiers })
    };
    assert!(send(e(90, NONE)));
    assert!(!send(e(90, NONE)), "마우스가 그대로다");
    assert!(send(e(90, CTRL)), "밑줄이 생긴다");
}

#[test]
fn the_bar_scrolls_the_code() {
    let (_r, mut s) = reading();
    // 오른쪽 끝 막대. 코드 칸은 둘째 줄부터 38줄이다
    s.left_click((159, 21));
    assert_eq!(s.first(), 87);
    let drag = MouseEventKind::Drag(MouseButton::Left);
    s.mouse(drag, (100, 38), NONE);
    s.settle();
    assert_eq!(s.first(), 163);
    s.mouse(drag, (100, 0), NONE);
    s.settle();
    assert_eq!(s.first(), 1);
    s.mouse(MouseEventKind::Up(MouseButton::Left), (100, 0), NONE);
    s.mouse(drag, (100, 30), NONE);
    s.settle();
    assert_eq!(s.first(), 1, "뗀 뒤에는 움직이지 않는다");
}

#[test]
fn a_click_on_nothing_changes_nothing() {
    let (_r, mut s) = reading();
    let seen = s.text();
    let blank = (150, 10);
    // 코드 줄의 오른쪽을 그냥 누르면 커서가 서므로, 코드가 아닌 곳을 누른다
    s.left_click((150, 0));
    s.mouse(LEFT, blank, CTRL);
    s.settle();
    s.mouse(LEFT, (60, 0), CTRL);
    s.settle();
    assert_eq!(s.text(), seen);
}

/// 맨 아래에는 지금 화면에서 듣는 키만 나온다
#[test]
fn the_bottom_line_tells_only_the_keys_that_work_here() {
    let r = Repo::new();
    write(&r.root, "a.py", &long(100));
    write(&r.root, "b.txt", "b\n");
    commit(&r.root, "지난 일");
    write(&r.root, "a.py", &format!("{}end = 1\n", long(100)));
    let mut s = Screen::open(&r.root);
    let foot = |s: &Screen| s.lines().last().unwrap().trim().to_string();
    let find = "ctrl+p 파일 · ctrl+f 찾기";
    let list = "tab 메뉴 · ↑↓ 고르기";
    assert_eq!(foot(&s), format!("{find} · {list} · q 끝내기"));
    // Python이 아니고 한 화면에 다 보이는 파일
    s.menu("파일");
    s.click("b.txt");
    assert_eq!(foot(&s), format!("{find} · {list} · backspace 뒤로 · q 끝내기"));
    s.click("a.py");
    let name = "ctrl+클릭 정의";
    assert_eq!(foot(&s), format!("{name} · {find} · {list} · space 내리기 · backspace 뒤로 · q 끝내기"));
    // 접은 목록에서는 고를 것이 없다
    s.menu("파일");
    assert_eq!(foot(&s), format!("{name} · {find} · tab 메뉴 · space 내리기 · backspace 뒤로 · q 끝내기"));
    s.menu("미커밋");
    s.click("a.py");
    assert_eq!(foot(&s), format!("{name} · {find} · n 다음 변경 · {list} · backspace 뒤로 · q 끝내기"));
    // 좁으면 덜 중요한 키부터 통째로 빠지고, 글자 가운데서 잘리지 않는다
    for (w, want) in [
        (110, format!("{name} · {find} · n 다음 변경 · tab 메뉴 · ↑↓ 고르기 · q 끝내기")),
        (80, format!("{name} · {find} · n 다음 변경 · q 끝내기")),
        (40, "ctrl+클릭 정의 · q 끝내기".into()),
    ] {
        s.buf.resize(ratatui::layout::Rect::new(0, 0, w, 40));
        s.settle();
        assert_eq!(foot(&s), want, "{w}");
    }
    s.buf.resize(ratatui::layout::Rect::new(0, 0, 160, 40));
    s.settle();
    // 지난 커밋에서는 정의로 가지 않는다
    s.menu("Git");
    s.click("커밋 그래프");
    s.click_right("지난 일");
    s.click("a.py");
    assert!(foot(&s).starts_with(find), "{}", s.text());
    // 떠 있는 창에서는 창의 키만 듣는다
    s.key(KeyCode::Char('p'), CTRL);
    assert_eq!(foot(&s), "↑↓ enter 고르기 · esc 닫기");
}

/// 지금 메뉴를 다시 고르면 목록이 접혀 코드가 넓어지고, 어느 메뉴든 고르면 펼쳐진다
#[test]
fn the_current_menu_again_folds_the_list() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "README.md", "# 고침\n");
    write(&r.root, "a.py", "a = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("▸ 📁 docs");
    s.click("a.py");
    let (seen, w) = (s.text(), s.app.shape.width);
    s.menu("파일");
    assert_eq!(s.app.shape.width, 160 - 7 - 1);
    s.misses("▾ 📂 docs");
    s.misses("⌕");
    s.sees("a = 1");
    assert_eq!(s.count("미커밋"), Some(2));
    // 보이지 않는 목록에서는 고르지 않는다
    let shut = s.text();
    for k in [KeyCode::Down, KeyCode::Up, KeyCode::Left, KeyCode::Right, KeyCode::Enter] {
        s.key(k, NONE);
        assert_eq!(s.text(), shut, "{k:?}");
    }
    s.menu("파일");
    assert_eq!(s.text(), seen);
    // 숫자 키도 같다
    s.key(KeyCode::Char('2'), NONE);
    assert_eq!(s.text(), shut);
    // 접힌 채 다른 메뉴를 고르면 그 메뉴의 목록이 펼쳐진다
    s.menu("미커밋");
    assert_eq!(s.app.shape.width, w);
    assert_eq!(s.app.tab, Tab::Changes);
}

/// 휠 클릭과 오른쪽 클릭은 어디서든 하나 뒤로 간다. 떠 있는 창이 있으면 창만 닫는다
#[test]
fn a_wheel_or_right_click_goes_back() {
    for button in [MouseButton::Middle, MouseButton::Right] {
        goes_back(button);
    }
}

fn goes_back(button: MouseButton) {
    let (_r, mut s) = reading();
    s.click("README.md");
    let back = |s: &mut Screen, at| {
        s.mouse(MouseEventKind::Down(button), at, NONE);
        s.settle();
    };
    s.key(KeyCode::Char('p'), CTRL);
    s.sees("찾을 파일 이름을 치세요.");
    back(&mut s, (60, 10));
    s.misses("찾을 파일 이름을 치세요.");
    s.sees("# shop");
    // 목록 위에서 눌러도 그 줄을 고르지 않는다
    let at = s.at(".gitignore", true).unwrap();
    back(&mut s, at);
    s.sees("v1 = 1");
    back(&mut s, (150, 10));
    assert!(!s.app.can_back());
    let seen = s.text();
    back(&mut s, (150, 10));
    assert_eq!(s.text(), seen);
}

#[test]
fn a_wide_window_gives_the_room_to_the_code() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    for w in [140, 235, 400] {
        resize(&mut s, w, 40);
        assert_eq!(s.app.shape.width, w - 43 - 1);
    }
}

#[test]
fn narrow_windows_keep_working() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "src/app/deep/folder/name/x.py", "x = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("x.py");
    s.sees("src › app › deep › folder › name › x.py");
    resize(&mut s, 100, 20);
    assert_eq!(s.app.shape.width, 100 - 43 - 1);
    // 좁으면 폴더부터 줄이고 이름은 남긴다
    s.sees("x.py  추가 +1");
    s.misses("name › x.py");
    // 더 좁으면 반씩 나눈다
    resize(&mut s, 60, 20);
    assert_eq!(s.app.shape.width, 60 - 30 - 1);
    assert_eq!(s.count("미커밋"), Some(1));
    s.menu("파일");
    assert_eq!(s.app.tab, Tab::Files);
    resize(&mut s, 30, 7);
    assert_eq!(s.lines()[0], "창을 더 크게 해 주세요");
    s.left_click((3, 0));
    resize(&mut s, 160, 40);
    assert_eq!(s.app.tab, Tab::Files);
    s.sees("x = 1");
}

#[test]
fn plain_consoles_get_only_256_colors() {
    let (_r, mut s) = reading();
    s.ui = Ui::new(true, None);
    s.app.stale = true;
    s.settle();
    s.sees("v1 = 1");
    for c in &s.buf.content {
        assert!(matches!(c.fg, Color::Indexed(16..)) && matches!(c.bg, Color::Indexed(16..)), "{c:?}");
    }
}

#[test]
fn the_command_key_is_asked_from_the_system() {
    let (_r, mut s) = reading();
    s.sees("ctrl+클릭 정의");
    s.ui = Ui::new(false, Some(|| true));
    s.app.stale = true;
    s.settle();
    s.sees("cmd+클릭 정의");
    let at = s.at("v3", false).unwrap();
    s.mouse(MouseEventKind::Moved, at, NONE);
    s.draw();
    assert_eq!(s.buf[at].fg, theme::LINK);
}

/// 사용하는 곳이 30곳인 창
fn uses() -> (Repo, Screen) {
    need_ty();
    let r = Repo::new();
    write(&r.root, "pyproject.toml", "[project]\nname = \"app\"\nversion = \"0\"\nrequires-python = \">=3.11\"\n");
    write(&r.root, "src/app/__init__.py", "");
    write(&r.root, "src/app/main.py", "");
    for i in 0..10 {
        let wide = format!("print(\"{}\", named(3))", "긴 글 ".repeat(40));
        write(&r.root, &format!("src/app/u{i}.py"), &format!("from app.util import named\nnamed(2)\n{wide}\n"));
    }
    commit(&r.root, "쓰는 곳");
    let mut s = Screen::open(&r.root);
    for t in ["파일", "▸ 📁 src/app", "util.py"] {
        s.click(t);
    }
    s.jump("named(x)");
    s.sees("named 사용 30곳, 파일 10개");
    (r, s)
}

#[test]
fn uses_by_keyboard() {
    let (_r, mut s) = uses();
    let pick = |s: &Screen| {
        let u = s.app.uses.as_ref().unwrap();
        let UseRow::Line { place, .. } = &u.rows[u.pick] else { panic!("파일 이름을 골랐음") };
        // 고른 줄은 늘 화면에 있다
        assert!(s.lines().iter().any(|l| l.contains("│❯")), "{}", s.text());
        (place.path.file_stem().unwrap().to_string_lossy().into_owned(), place.line + 1)
    };
    assert_eq!(pick(&s), ("u0".into(), 1));
    // 파일 이름은 건너뛴다
    for want in [("u0", 2), ("u0", 3), ("u1", 1)] {
        s.key(KeyCode::Down, NONE);
        assert_eq!(pick(&s), (want.0.into(), want.1));
    }
    s.key(KeyCode::PageDown, NONE);
    assert_eq!(pick(&s), ("u4".into(), 2));
    for _ in 0..3 {
        s.key(KeyCode::PageDown, NONE);
    }
    assert_eq!(pick(&s), ("u9".into(), 3));
    s.key(KeyCode::Up, NONE);
    assert_eq!(pick(&s), ("u9".into(), 2));
    for _ in 0..4 {
        s.key(KeyCode::PageUp, NONE);
    }
    assert_eq!(pick(&s), ("u0".into(), 1));
    s.sees("u0.py src/app");
    let seen = s.text();
    s.key(KeyCode::Char('x'), NONE);
    assert_eq!(s.text(), seen);
    s.key(KeyCode::Left, ALT);
    s.misses("named 사용 30곳");
    s.sees("LIMIT = 3");
}

#[test]
fn uses_by_mouse() {
    let (_r, mut s) = uses();
    // 이름이 화면 밖에 있는 긴 줄은 앞을 자른다
    assert!(s.lines().iter().any(|l| l.contains('…') && l.contains("named(3)")), "{}", s.text());
    let far = |s: &Screen| s.app.uses.as_ref().unwrap().top;
    s.wheel(false, 3, true);
    assert_eq!(far(&s), 9);
    s.wheel(false, 1, false);
    assert_eq!(far(&s), 6);
    s.left_click(s.spot("named 사용 30곳"));
    s.sees("named 사용 30곳");
    s.left_click((0, 0));
    s.misses("named 사용 30곳");
    s.mouse(MouseEventKind::Down(MouseButton::Right), s.at("named(x)", false).unwrap(), CTRL);
    s.settle();
    s.sees("named 사용 30곳");
    s.left_click(s.spot("named(2)"));
    s.sees("u0.py  2번 줄");
}

/// 물은 뒤에 파일이 짧아지면 줄 번호만 보여 준다
#[test]
fn a_use_that_is_gone_shows_only_its_line() {
    let (r, mut s) = reading();
    let place = Place { path: r.root.join("long.py"), line: 6, col: 50, end: 55 };
    let rows = vec![UseRow::File("long.py".into(), 1), UseRow::Line { place, text: "v7".into() }];
    s.app.uses = Some(Uses { word: "gone".into(), rows, count: 1, files: 1, pick: 1, top: 0, at: (80, 10) });
    s.draw();
    let l = &s.lines()[index(&s, "gone 사용 1곳") + 3];
    assert!(l.contains("❯     7  "), "{l}");
    assert!(!l.contains("v7 "), "{l}");
}

#[test]
fn what_is_chosen_or_under_the_mouse_is_bright() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    commit(&r.root, "첫 작업");
    commit(&r.root, "둘째 작업");
    let mut s = Screen::open(&r.root);
    // 고른 메뉴만 밝다
    s.menu("파일");
    assert_eq!(s.color("파일", true), (theme::STRONG, theme::SIDE));
    assert_eq!(s.color("Git", true).0, theme::SOFT);
    // 키보드로 고른 줄
    s.key(KeyCode::Down, NONE);
    assert_eq!(s.color("▸ 📁 docs", true).1, theme::HOVER);
    assert_eq!(s.color("▸ 📁 src", true).1, theme::SIDE);
    // 커밋은 제목에 마우스가 있어도 아랫줄까지 함께 밝고, 다른 커밋은 그대로다
    s.key(KeyCode::Char('5'), NONE);
    let (x, y) = s.at("첫 작업", true).unwrap();
    for row in [y, y + 1] {
        s.mouse(MouseEventKind::Moved, (x, row), NONE);
        s.draw();
        let bg = |y: u16| s.buf[(x, y)].bg;
        assert_eq!([bg(y), bg(y + 1)], [theme::HOVER; 2]);
        assert_eq!(s.color("둘째 작업", true).1, theme::SIDE);
    }
    // 눌렀거나 굴렸으면 화면을 다시 그린다
    let wheel = crossterm::event::MouseEvent { kind: MouseEventKind::ScrollDown, column: x, row: y, modifiers: NONE };
    assert!(s.ui.event(&mut s.app, Event::Mouse(wheel)));
}
