//! `Ctrl+F`로 연 파일과 워크트리 전체에서 글자를 찾는다.

use crate::common::{NONE, Repo, Screen, commit, git, long, write};
use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use peektree::app::{Tab, UseRow};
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

// 워크트리 전체에서

/// 찾기 창에서 고른 줄
fn pick(s: &Screen) -> String {
    s.lines().into_iter().find(|l| l.contains("│❯")).unwrap_or_default()
}

/// 창에 나온 파일 이름들
fn files(s: &Screen) -> Vec<String> {
    let l = &s.app.grep.as_ref().unwrap().list;
    let name = |r: &UseRow| if let UseRow::File(n, _) = r { Some(n.clone()) } else { None };
    l.rows.iter().filter_map(name).collect()
}

#[test]
fn a_second_ctrl_f_searches_the_whole_worktree() {
    let r = Repo::new();
    write(&r.root, "src/app/main.py", "from app.util import named\n\n\ndef go(a):\n    limit = LIMIT\n    return a\n");
    commit(&r.root, "쓰는 곳");
    // 새 파일은 넣고, 무시하는 파일, 지운 파일, 글자가 아닌 파일은 뺀다
    write(&r.root, "new.txt", "\n새 LIMIT\n");
    write(&r.root, ".gitignore", "wt/\n.venv/\nskip/\n");
    write(&r.root, "skip/no.py", "LIMIT\n");
    std::fs::write(r.root.join("bin.dat"), b"LIMIT\0").unwrap();
    std::fs::remove_file(r.root.join("docs/a.md")).unwrap();
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("▸ 📁 src/app");
    s.click("util.py");
    let (seen, depth) = (s.text(), s.app.depth());
    ctrl_f(&mut s);
    s.typed("LIMIT");
    ctrl_f(&mut s);
    s.sees("shop 전체에서 4곳, 파일 3개");
    assert_eq!(files(&s), ["src/app/main.py", "src/app/util.py", "new.txt"]);
    s.sees("main.py src/app");
    assert!(pick(&s).contains("5  limit = LIMIT"), "{}", pick(&s));
    assert_eq!(s.buf[s.spot("LIMIT = 3")].fg, theme::MATCH);
    // 한 번 더 눌러도 그대로다
    let now = s.text();
    ctrl_f(&mut s);
    assert_eq!(s.text(), now);
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Down, NONE);
    assert!(pick(&s).contains("LIMIT = 3"), "{}", pick(&s));
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Enter, NONE);
    s.misses("shop 전체에서");
    assert!(s.lines()[0].contains("new.txt") && s.lines()[0].contains("2번 줄"), "{}", s.text());
    assert!(s.list().iter().any(|l| l.starts_with('❯') && l.contains("new.txt")), "{}", s.text());
    s.key(KeyCode::Backspace, NONE);
    assert_eq!((s.text(), s.app.depth()), (seen, depth));
}

/// 연 파일에서 먼 곳까지 찾아갔다가 전체에서 골라도, 한 번 뒤로 가면 찾기 전에 읽던 자리다
#[test]
fn one_back_returns_to_the_place_before_the_search() {
    let (_r, mut s) = opened();
    s.wheel(false, 2, true);
    let (seen, depth) = (s.text(), s.app.depth());
    ctrl_f(&mut s);
    s.typed("limit");
    s.key(KeyCode::Up, NONE);
    s.sees("LIMIT_200");
    ctrl_f(&mut s);
    s.typed("_120");
    s.key(KeyCode::Enter, NONE);
    s.sees("LIMIT_120");
    s.key(KeyCode::Backspace, NONE);
    assert_eq!((s.text(), s.app.depth()), (seen.clone(), depth));
    // 고르지 않고 닫아도 그 자리다
    ctrl_f(&mut s);
    s.typed("limit_200");
    ctrl_f(&mut s);
    s.key(KeyCode::Esc, NONE);
    assert_eq!((s.text(), s.app.depth()), (seen, depth));
}

#[test]
fn without_an_open_file_it_searches_everything_at_once() {
    let r = Repo::new();
    write(&r.root, "deep/er/x.py", "a = 1\nLIMIT = 4\n");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    let seen = s.text();
    ctrl_f(&mut s);
    s.sees("찾을 글자를 치세요.");
    s.typed("limit");
    s.sees("shop 전체에서 2곳, 파일 2개");
    // 창 안의 빈 곳은 그대로, 창 밖은 닫는다
    s.left_click(s.spot("shop 전체에서"));
    s.sees("shop 전체에서");
    s.left_click((0, 39));
    assert_eq!(s.text(), seen);
    ctrl_f(&mut s);
    s.ui.event(&mut s.app, Event::Paste("limit = 4\n".into()));
    s.settle();
    s.left_click(s.spot("LIMIT = 4"));
    assert!(s.lines()[0].contains("x.py") && s.lines()[0].contains("2번 줄"), "{}", s.text());
    assert!(s.list().iter().any(|l| l.starts_with('❯') && l.contains("x.py")), "폴더를 펼친다\n{}", s.text());
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.text(), seen);
    ctrl_f(&mut s);
    s.typed("없는 글자");
    s.sees("그런 글자가 없습니다.");
    s.key(KeyCode::Enter, NONE);
    s.key(KeyCode::Char('u'), CTRL);
    s.sees("찾을 글자를 치세요.");
    s.key(KeyCode::F(5), NONE);
    s.mouse(MouseEventKind::Down(MouseButton::Right), (60, 10), NONE);
    s.settle();
    assert_eq!(s.text(), seen);
    // 내용이 없는 파일을 열었으면 그 안에서 찾을 것이 없다
    std::fs::write(r.root.join("b.bin"), [0, 1]).unwrap();
    s.app.dirty(Dirty::Tree(r.root.clone()));
    s.settle();
    s.click("b.bin");
    ctrl_f(&mut s);
    s.sees("찾을 글자를 치세요.");
    s.key(KeyCode::Esc, NONE);
    s.misses("찾을 글자를 치세요.");
}

#[test]
fn a_long_list_moves_like_the_others() {
    let r = Repo::new();
    for i in 0..30 {
        let far = "가 ".repeat(200);
        write(&r.root, &format!("many/f{i:02}.py"), &format!("needle\n{far}Needle {far}\n"));
    }
    let mut s = Screen::open(&r.root);
    ctrl_f(&mut s);
    s.typed("needle");
    s.sees("60곳, 파일 30개");
    let at = |s: &Screen| s.app.grep.as_ref().unwrap().list.pick;
    s.key(KeyCode::Down, NONE);
    assert!(pick(&s).contains("…") && pick(&s).contains("Needle"), "{}", pick(&s));
    for _ in 0..30 {
        s.key(KeyCode::PageDown, NONE);
        assert!(!pick(&s).is_empty(), "고른 줄은 늘 보인다\n{}", s.text());
    }
    assert_eq!(at(&s), 89);
    s.key(KeyCode::Up, NONE);
    assert_eq!(at(&s), 88);
    for _ in 0..30 {
        s.key(KeyCode::PageUp, NONE);
        assert!(!pick(&s).is_empty());
    }
    assert_eq!(at(&s), 1);
    s.sees("f00.py many");
    s.wheel(false, 2, true);
    s.misses("f00.py many");
    s.sees("f02.py many");
}

/// 브랜치, 커밋, stash를 보면 그 시점의 내용에서 찾고 그 시점의 파일을 연다
#[test]
fn the_past_is_searched_as_it_was() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "past.py", "one = 1\nOLD_NAME = 1\n");
    commit(&r.root, "옛 이름");
    git(&r.root, &["branch", "old"]);
    write(&r.root, "past.py", "NEW_NAME = 1\n");
    commit(&r.root, "새 이름");
    write(&r.root, "README.md", "# STASHED\n");
    write(&r.root, "born.py", "x = 1\nBORN = 1\n");
    git(&r.root, &["stash", "push", "-qu", "-m", "잠깐"]);
    let mut s = Screen::open(&r.root);
    let all = |s: &mut Screen, q: &str| {
        ctrl_f(s);
        if s.app.here.is_some() {
            ctrl_f(s);
        }
        s.key(KeyCode::Char('u'), CTRL);
        s.typed(q);
    };
    all(&mut s, "old_name");
    s.sees("그런 글자가 없습니다.");
    s.key(KeyCode::Esc, NONE);
    // 브랜치
    s.click("  old");
    all(&mut s, "old_name");
    s.sees("old 전체에서 1곳, 파일 1개");
    s.key(KeyCode::Enter, NONE);
    s.sees("OLD_NAME = 1");
    assert_eq!(s.head(), "old");
    // 워크트리의 커밋 메뉴에서 보는 지난 커밋
    s.menu("Git");
    s.click("  shop");
    s.menu("커밋");
    s.click("옛 이름");
    s.click("past.py");
    let seen = s.text();
    all(&mut s, "# shop");
    s.sees("커밋 ");
    s.sees("전체에서 1곳, 파일 1개");
    s.key(KeyCode::Char('u'), CTRL);
    s.typed("_name");
    assert_eq!(files(&s), ["past.py"]);
    assert!(pick(&s).contains("OLD_NAME"), "{}", s.text());
    s.key(KeyCode::Enter, NONE);
    assert!(s.lines()[0].contains("past.py  2번 줄  커밋 "), "{}", s.text());
    s.sees("one = 1");
    assert_eq!((s.head().as_str(), s.app.tab), ("shop", Tab::Commits));
    // 연 것도 지난 파일이라 이어서 찾으면 같은 커밋이고, 고칠 수 없다
    all(&mut s, "_name");
    assert!(pick(&s).contains("OLD_NAME"), "{}", s.text());
    s.key(KeyCode::Esc, NONE);
    s.click_right("OLD_NAME");
    assert_eq!(s.caret, None);
    s.jump("OLD_NAME");
    let now = s.text();
    s.key(KeyCode::Char('n'), NONE);
    assert_eq!(s.text(), now);
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.text(), seen);
    // 그래프에서 고른 커밋과 stash. stash의 새 파일도 찾는다
    s.menu("Git");
    s.click("커밋 그래프");
    s.click_right("옛 이름");
    all(&mut s, "old_name");
    s.sees("전체에서 1곳, 파일 1개");
    s.key(KeyCode::Enter, NONE);
    s.sees("OLD_NAME = 1");
    s.menu("Git");
    s.click("▸ stash");
    s.click("잠깐");
    let seen = s.text();
    for (q, name, line) in [("stashed", "README.md", "# STASHED"), ("born", "born.py", "BORN = 1")] {
        all(&mut s, q);
        assert_eq!(files(&s), [name]);
        s.key(KeyCode::Enter, NONE);
        assert!(s.lines()[0].contains(name), "{}", s.text());
        s.sees(line);
        s.key(KeyCode::Backspace, NONE);
        assert_eq!(s.text(), seen);
    }
}

/// 저장하지 않은 글자가 있으면 고른 곳으로 가지 않고 알린다
#[test]
fn unsaved_letters_hold_the_search() {
    let (_r, mut s) = opened();
    s.left_click(s.at("v1 = 1", false).unwrap());
    s.typed("shop");
    ctrl_f(&mut s);
    s.typed("# shop");
    ctrl_f(&mut s);
    s.sees("shop 전체에서 1곳");
    s.key(KeyCode::Enter, NONE);
    s.sees("저장하지 않은 수정이 있습니다. Ctrl+S 저장, Esc 두 번 버리기");
    assert!(s.app.grep.is_none() && src(&s).contains("shopv1 = 1"));
    assert!(s.caret.is_some());
}

/// 치는 대로 새로 찾고, 늦게 온 옛 답은 버린다. 답이 오기 전에는 고르지 않는다
#[test]
fn only_the_last_answer_counts() {
    let r = Repo::new();
    let mut s = Screen::raw(&r.root, 160, 40, None);
    let key = |s: &mut Screen, c, m| {
        s.ui.event(&mut s.app, Event::Key(crossterm::event::KeyEvent::new(c, m)));
        s.draw();
    };
    // 파일 목록을 읽기 전에도 칠 수 있다
    key(&mut s, KeyCode::Char('f'), CTRL);
    for c in "limit".chars() {
        key(&mut s, KeyCode::Char(c), NONE);
    }
    s.sees("shop 전체에서 찾는 중");
    s.settle();
    s.sees("shop 전체에서 1곳");
    for c in " = 3".chars() {
        key(&mut s, KeyCode::Char(c), NONE);
    }
    s.sees("shop 전체에서 찾는 중");
    key(&mut s, KeyCode::Enter, NONE);
    assert!(s.app.grep.is_some());
    s.settle();
    assert!(pick(&s).contains("LIMIT = 3"), "{}", s.text());
    // 찾는 중에 닫아도 된다
    key(&mut s, KeyCode::Backspace, NONE);
    key(&mut s, KeyCode::Esc, NONE);
    s.settle();
    s.misses("전체에서");
}

/// 딱 5,000곳이면 다 찾은 것이다
#[test]
fn five_thousand_is_not_too_many() {
    let r = Repo::new();
    for i in 0..3 {
        write(&r.root, &format!("f{i}.txt"), &"ab ".repeat([3000, 2000, 0][i]));
    }
    let mut s = Screen::open(&r.root);
    ctrl_f(&mut s);
    s.typed("ab ");
    s.sees("shop 전체에서 5,000곳, 파일 2개");
}

#[test]
fn too_many_matches_stop_early() {
    let r = Repo::new();
    for i in 0..3 {
        write(&r.root, &format!("f{i}.txt"), &"ab ".repeat(2000));
    }
    let mut s = Screen::open(&r.root);
    ctrl_f(&mut s);
    s.typed("ab ");
    s.sees("shop 전체에서 5,000곳 넘게 찾아 앞의 것만 보여 줍니다");
    assert_eq!(files(&s), ["f0.txt", "f1.txt", "f2.txt"]);
}

/// 읽지 못한 워크트리에서는 git이 말한 이유를 보여 준다
#[test]
fn a_vanished_folder_says_why() {
    let r = Repo::new();
    let a = r.tree("aa");
    let mut s = Screen::open(&r.root);
    std::fs::remove_dir_all(&a).unwrap();
    s.click("  aa");
    ctrl_f(&mut s);
    s.typed("x");
    s.sees("폴더가 없습니다");
    s.misses("그런 글자가 없습니다.");
    // 읽어 둔 커밋을 보다가 폴더가 사라져도 같다
    let b = r.tree("bb");
    write(&b, "one.py", "a = 1\n");
    commit(&b, "작업");
    let mut s = Screen::open(&b);
    s.menu("커밋");
    s.click("작업");
    s.click("one.py");
    std::fs::remove_dir_all(&b).unwrap();
    ctrl_f(&mut s);
    ctrl_f(&mut s);
    s.typed("a");
    s.sees("폴더가 없습니다");
}
