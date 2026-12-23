//! `Ctrl+F`로 연 파일과 워크트리 전체에서 글자를 찾는다.

use crate::common::{NONE, Repo, Screen, commit, long, write};
use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use peektree::theme;
use peektree::watch::Dirty;

const CTRL: KeyModifiers = KeyModifiers::CONTROL;

fn ctrl_f(s: &mut Screen) {
    s.key(KeyCode::Char('f'), CTRL);
}

fn foot(s: &Screen) -> String {
    s.lines().pop().unwrap()
}

fn src(s: &Screen) -> String {
    s.app.view.as_ref().unwrap().doc().unwrap().b.src.clone()
}

/// 40줄마다 `LIMIT`이 있는 200줄짜리 파일을 연 화면
fn opened() -> (Repo, Screen) {
    let r = Repo::new();
    let text = (1..=200).map(|i| if i % 40 == 0 { format!("LIMIT_{i} = 1\n") } else { format!("v{i} = {i}\n") });
    write(&r.root, "a.py", &text.collect::<String>());
    commit(&r.root, "긴 파일");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("a.py");
    (r, s)
}

// 연 파일에서

#[test]
fn typing_goes_to_the_match_in_the_open_file() {
    let (_r, mut s) = opened();
    s.wheel(false, 10, true);
    assert_eq!(s.first(), 31);
    let seen = s.text();
    ctrl_f(&mut s);
    assert!(foot(&s).contains("⌕ 이 파일에서 찾을 글자"), "{}", s.text());
    assert_eq!(s.caret.map(|c| c.1), Some(39));
    // 이미 보이는 곳이면 화면을 옮기지 않는다
    s.typed("limit");
    assert_eq!(s.first(), 31);
    assert!(foot(&s).contains("⌕ limit") && foot(&s).contains("5곳 중 1번째"), "{}", s.text());
    assert!(s.lines()[0].contains("40번 줄"), "{}", s.text());
    let at = s.at("LIMIT_40", false).unwrap();
    assert_eq!(s.buf[at].bg, theme::MATCH);
    assert_eq!(s.buf[(at.0 + 5, at.1)].bg, theme::HIT_BG);
    // 다음, 이전. 끝에서는 처음으로 돌아간다
    for (k, line, n) in [
        (KeyCode::Enter, "LIMIT_80 ", 2),
        (KeyCode::Down, "LIMIT_120", 3),
        (KeyCode::Up, "LIMIT_80 ", 2),
        (KeyCode::Up, "LIMIT_40 ", 1),
        (KeyCode::Up, "LIMIT_200", 5),
        (KeyCode::Enter, "LIMIT_40 ", 1),
    ] {
        s.key(k, NONE);
        let at = s.at(line, false).unwrap_or_else(|| panic!("{line}\n{}", s.text()));
        assert_eq!(s.buf[at].bg, theme::MATCH, "{line}");
        assert!(foot(&s).contains(&format!("5곳 중 {n}번째")), "{}", foot(&s));
    }
    // 쓰지 않는 키
    let now = s.text();
    for (k, m) in [(KeyCode::Char('x'), CTRL), (KeyCode::Char('x'), KeyModifiers::ALT), (KeyCode::F(5), NONE)] {
        s.key(k, m);
        assert_eq!(s.text(), now);
    }
    // 맞는 곳이 없으면 찾기 시작한 자리로 돌아온다
    s.typed("zz");
    assert!(foot(&s).contains("맞는 곳이 없습니다"), "{}", s.text());
    assert_eq!(s.first(), 31);
    s.key(KeyCode::Enter, NONE);
    s.key(KeyCode::Char('ㅕ'), CTRL);
    s.key(KeyCode::Esc, NONE);
    assert_eq!(s.text(), seen);
    assert_eq!(s.caret, None);
}

/// 읽던 자리의 다음부터 찾고, 닫으면 간 자리에 남는다. 뒤로 가면 찾기 전 자리다
#[test]
fn closing_stays_and_back_returns_to_where_it_began() {
    let close: [fn(&mut Screen); 3] = [
        |s| s.key(KeyCode::Esc, NONE),
        |s| {
            s.mouse(MouseEventKind::Down(MouseButton::Right), (150, 10), NONE);
            s.settle();
        },
        // 다른 곳을 누르면 닫고 그곳을 누른 것이 된다
        |s| s.left_click((150, 0)),
    ];
    for close in close {
        let (_r, mut s) = opened();
        s.wheel(false, 30, true);
        let (seen, depth) = (s.text(), s.app.depth());
        s.key(KeyCode::Char('ㄹ'), CTRL);
        s.typed("LIMIT");
        s.sees("LIMIT_120");
        assert!(foot(&s).contains("5곳 중 3번째"), "{}", s.text());
        s.key(KeyCode::Enter, NONE);
        s.key(KeyCode::Enter, NONE);
        close(&mut s);
        assert!(!foot(&s).contains("LIMIT"));
        s.sees("LIMIT_200");
        assert_eq!(s.app.depth(), depth + 1);
        s.key(KeyCode::Backspace, NONE);
        assert_eq!(s.text(), seen);
    }
    // 화면이 움직이지 않았으면 돌아갈 자리도 남기지 않는다
    let (_r, mut s) = opened();
    let depth = s.app.depth();
    ctrl_f(&mut s);
    s.typed("v3");
    s.key(KeyCode::Esc, NONE);
    assert_eq!(s.app.depth(), depth);
    s.left_click(s.at("README.md", true).unwrap());
    s.sees("# shop");
}

#[test]
fn letters_match_as_they_are() {
    let r = Repo::new();
    write(&r.root, "a.txt", "a.b\naxb\n가나다 ÉCOLE İx\nab  AB\tab\naaaa\n");
    commit(&r.root, "글자");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("a.txt");
    ctrl_f(&mut s);
    for (q, want) in [
        ("a.b", "1곳 중 1번째"),
        ("나다", "1곳 중 1번째"),
        ("école", "1곳 중 1번째"),
        ("İX", "1곳 중 1번째"),
        ("b  a", "1곳 중 1번째"),
        ("AB", "3곳 중 1번째"),
        ("aa", "2곳 중 1번째"),
        (" ", "4곳 중 1번째"),
        ("[a", "맞는 곳이 없습니다"),
    ] {
        s.key(KeyCode::Char('u'), CTRL);
        s.typed(q);
        assert!(foot(&s).contains(want), "{q}\n{}", foot(&s));
    }
    // 붙여넣은 탭은 글자고 줄바꿈은 뺀다
    s.key(KeyCode::Char('u'), CTRL);
    s.ui.event(&mut s.app, Event::Paste("ab\tab\n".into()));
    s.settle();
    assert!(foot(&s).contains("1곳 중 1번째"), "{}", foot(&s));
    // 탭 하나를 지우면 다시 찾는다
    for _ in 0..3 {
        s.key(KeyCode::Backspace, NONE);
    }
    assert!(foot(&s).contains("3곳 중"), "{}", foot(&s));
}

/// 길게 줄바꿈된 줄의 뒤쪽에 있어도 화면에 나온다
#[test]
fn a_match_deep_in_a_long_line_is_shown() {
    let r = Repo::new();
    write(&r.root, "a.txt", &format!("{}needle\n{}", "가나 ".repeat(3000), long(50)));
    commit(&r.root, "긴 줄");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("a.txt");
    s.misses("needle");
    ctrl_f(&mut s);
    s.typed("needle");
    assert!(s.at("needle", false).is_some(), "{}", s.text());
}

/// diff에서는 바뀐 코드에서 찾고, 접힌 줄에 있으면 그곳만 펼친다
#[test]
fn folded_lines_of_a_diff_open_for_a_match() {
    for wide in [160, 110] {
        let r = Repo::new();
        write(&r.root, "a.py", &long(300));
        commit(&r.root, "긴 파일");
        write(&r.root, "a.py", &long(300).replace("v100 = 100\n", "new = 0\n").replace("v200 = 200\n", "new = 1\n"));
        let mut s = Screen::sized(&r.root, wide, 40, false);
        s.menu_of("미커밋", 1);
        s.click("a.py");
        let (seen, depth) = (s.text(), s.app.depth());
        s.misses("v50 = 50");
        for (q, shown, hidden) in [
            ("v50 =", "v50 = 50", "v150 = 150"),
            ("v150", "v150 = 150", "v50 = 50"),
            ("v290", "v290 = 290", "v150 = 150"),
            ("new = 1", "new = 1", "v290 = 290"),
        ] {
            ctrl_f(&mut s);
            s.typed(q);
            s.sees(shown);
            s.misses(hidden);
            assert_eq!(s.buf[s.at(q, false).unwrap()].bg, theme::MATCH);
            s.key(KeyCode::Esc, NONE);
            s.sees(shown);
            if q == "new = 1" {
                break;
            }
            // 펼친 자리에서 다른 파일에 다녀와도 그대로 펼쳐져 있다
            let now = s.text();
            s.menu("파일");
            s.click("README.md");
            s.key(KeyCode::Backspace, NONE);
            s.menu("미커밋");
            assert_eq!(s.text(), now);
            s.key(KeyCode::Backspace, NONE);
            assert_eq!((s.text(), s.app.depth()), (seen.clone(), depth));
        }
        // 지운 줄은 지금 파일에 없다
        ctrl_f(&mut s);
        s.typed("v100");
        assert!(foot(&s).contains("맞는 곳이 없습니다"), "{}", s.text());
    }
}

/// 찾는 동안 에이전트가 고쳐도 보던 곳에 있고, 개수는 새로 센다
#[test]
fn matches_follow_edits() {
    let r = Repo::new();
    write(&r.root, "a.py", &long(300));
    commit(&r.root, "긴 파일");
    write(&r.root, "a.py", &long(300).replace("v1 = 1\n", "v1 = 0\n"));
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("a.py");
    ctrl_f(&mut s);
    s.typed("v15");
    s.key(KeyCode::Enter, NONE);
    assert!(foot(&s).contains("11곳 중 2번째"), "{}", foot(&s));
    s.sees("v150 = 150");
    let again = |s: &mut Screen| {
        s.app.dirty(Dirty::Tree(r.root.clone()));
        s.settle();
    };
    write(&r.root, "a.py", &format!("v15 = 0\n{}", long(300)));
    again(&mut s);
    assert!(foot(&s).contains("12곳 중 3번째"), "{}", foot(&s));
    s.sees("v150 = 150");
    assert!(s.lines()[0].contains("151번 줄"), "{}", s.text());
    // 모두 없어졌다가 생겨도 찾는다
    write(&r.root, "a.py", "x = 1\n");
    again(&mut s);
    assert!(foot(&s).contains("맞는 곳이 없습니다"), "{}", foot(&s));
    std::fs::remove_file(r.root.join("a.py")).unwrap();
    again(&mut s);
    write(&r.root, "a.py", "v15 = 1\n");
    again(&mut s);
    assert!(foot(&s).contains("1곳 중 1번째"), "{}", s.text());
}

/// 고치는 중에는 저장하지 않은 글자에서도 찾고, 커서가 맞은 곳으로 간다
#[test]
fn finding_while_editing_moves_the_cursor() {
    let (_r, mut s) = opened();
    let start = s.at("v1 = 1", false).unwrap();
    s.left_click(start);
    s.typed("LIMIT ");
    ctrl_f(&mut s);
    s.typed("limit");
    // 커서 뒤에서부터 찾는다
    assert!(foot(&s).contains("6곳 중 2번째"), "{}", s.text());
    s.typed("x");
    s.key(KeyCode::Esc, NONE);
    assert_eq!(s.caret, Some((start.0 + 6, start.1)), "없으면 커서도 그대로다");
    ctrl_f(&mut s);
    s.typed("limit_80");
    s.key(KeyCode::Esc, NONE);
    s.typed("X");
    assert!(src(&s).contains("\nXLIMIT_80 = 1\n"), "{}", s.text());
    // 저장하지 않았으므로 뒤로 가는 것은 막힌다
    ctrl_f(&mut s);
    s.key(KeyCode::Char('c'), CTRL);
    s.sees("저장하지 않은 수정이 있습니다");
    assert!(!s.app.quit);
    s.key(KeyCode::Left, KeyModifiers::ALT);
    s.sees("저장하지 않은 수정이 있습니다");
    assert!(src(&s).contains("XLIMIT_80"));
}

/// 다 읽기 전에 쳐도 읽고 나서 찾는다
#[test]
fn finding_before_the_file_is_read() {
    let (_r, mut s) = opened();
    s.click("README.md");
    let at = s.at("a.py", true).unwrap();
    s.mouse(MouseEventKind::Down(MouseButton::Left), at, NONE);
    let key = |s: &mut Screen, c, m| {
        s.ui.event(&mut s.app, Event::Key(crossterm::event::KeyEvent::new(KeyCode::Char(c), m)));
    };
    key(&mut s, 'f', CTRL);
    for c in "_160".chars() {
        key(&mut s, c, NONE);
    }
    s.settle();
    s.sees("LIMIT_160");
    assert!(foot(&s).contains("1곳 중 1번째"), "{}", s.text());
}
