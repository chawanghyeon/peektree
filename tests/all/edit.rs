//! 지금 파일의 코드에 커서를 두고 고친다.

use crate::common::{NONE, Repo, Screen, commit, git, long, need_ty, write};
use crossterm::event::{Event, KeyCode, KeyModifiers};
use peektree::theme;
use peektree::watch::Dirty;

/// 파일 하나를 연 화면
fn opened(name: &str, src: &str) -> (Repo, Screen) {
    let r = Repo::new();
    write(&r.root, name, src);
    let mut s = Screen::open(&r.root);
    s.click("전체 파일");
    s.click(name);
    (r, s)
}

/// 글자의 바로 오른쪽 빈 곳
fn after(s: &Screen, t: &str) -> (u16, u16) {
    let (x, y) = s.at(t, false).unwrap_or_else(|| panic!("화면에 “{t}”가 없음\n{}", s.text()));
    (x + peektree::text::width(t) as u16, y)
}

#[test]
fn b25_a_click_puts_a_cursor_and_typing_changes_the_code() {
    let (r, mut s) = opened("crlf.py", "a = 1\r\nb = 2\r\n");
    assert_eq!(s.caret, None);
    let end = after(&s, "b = 2");
    s.left_click((end.0 + 20, end.1));
    assert_eq!(s.caret, Some(end), "줄 오른쪽 빈 곳을 누르면 줄 끝에 선다");
    s.typed("0");
    s.sees("b = 20");
    // 커서가 있는 동안 q는 글자다
    s.typed("q");
    s.sees("b = 20q");
    assert!(!s.app.quit);
    s.ui.event(&mut s.app, Event::Paste("붙임".into()));
    s.settle();
    s.sees("b = 20q붙임");
    assert_eq!(s.caret, Some((end.0 + 6, end.1)));
    s.key(KeyCode::Esc, NONE);
    assert_eq!(s.caret, None);
    // 저장하지 않았으므로 파일은 그대로다
    assert_eq!(std::fs::read(r.root.join("crlf.py")).unwrap(), b"a = 1\r\nb = 2\r\n");
    s.typed("q");
    assert!(s.app.quit);
}

/// 지금 고치는 글자
fn src(s: &Screen) -> &str {
    &s.app.view.as_ref().unwrap().editing().expect("커서가 없음").0.src
}

fn press(s: &mut Screen, keys: &[KeyCode]) {
    for k in keys {
        s.key(*k, NONE);
    }
}

#[test]
fn enter_and_erasing_join_and_split_lines_with_the_ending_of_the_file() {
    use KeyCode::{Backspace, Char, Delete, Down, End, Enter, Home, Left, Right, Up};
    for nl in ["\n", "\r\n"] {
        let (_r, mut s) = opened("a.py", &format!("ab{nl}cd{nl}"));
        let at = after(&s, "ab");
        s.left_click(at);
        press(&mut s, &[Enter, Char('x')]);
        assert_eq!(src(&s), format!("ab{nl}x{nl}cd{nl}"));
        assert_eq!(s.caret, Some((at.0 - 1, at.1 + 1)));
        press(&mut s, &[Backspace, Backspace]);
        assert_eq!(src(&s), format!("ab{nl}cd{nl}"));
        press(&mut s, &[Delete]);
        assert_eq!(src(&s), format!("abcd{nl}"));
        press(&mut s, &[Left, Delete, Home, Right, Backspace]);
        assert_eq!(src(&s), format!("bcd{nl}").replace("bc", "c"));
        // 마지막 줄바꿈 뒤에도 쓸 수 있고, 파일의 처음과 끝에서 더 지우지 않는다
        press(&mut s, &[Down, Char('z'), Delete]);
        assert_eq!(src(&s), format!("cd{nl}z"));
        press(&mut s, &[Up, Home, Backspace, Left, End, Right, End, Right]);
        assert_eq!(src(&s), format!("cd{nl}z"));
        press(&mut s, &[Char('!')]);
        assert_eq!(src(&s), format!("cd{nl}z!"));
    }
}

#[test]
fn everything_can_be_erased_and_written_again() {
    let (_r, mut s) = opened("a.py", "ab");
    s.left_click(after(&s, "ab"));
    press(&mut s, &[KeyCode::Backspace; 4]);
    assert_eq!(src(&s), "");
    let (x, y) = s.caret.unwrap();
    s.typed("c");
    assert_eq!((src(&s), s.caret), ("c", Some((x + 1, y))));
    press(&mut s, &[KeyCode::Enter]);
    assert_eq!((src(&s), s.caret), ("c\n", Some((x, y + 1))));
}

/// 붙여넣은 글은 줄바꿈을 파일에 맞추고, 화면을 망가뜨리는 제어 글자는 뺀다
#[test]
fn pasted_lines_take_the_ending_of_the_file() {
    let (_r, mut s) = opened("a.py", "ab\r\n");
    s.left_click(after(&s, "ab"));
    press(&mut s, &[KeyCode::Left]);
    // 들어간 글자가 없으면 고친 것이 아니다
    s.ui.event(&mut s.app, Event::Paste("\x1b".into()));
    assert!(!s.app.view.as_ref().unwrap().dirty());
    s.ui.event(&mut s.app, Event::Paste("1\r2\r\n3\n\t4\x1b[2J".into()));
    s.settle();
    assert_eq!(src(&s), "a1\r\n2\r\n3\r\n\t4[2Jb\r\n");
    s.sees("4[2Jb");
}

#[test]
fn a_cursor_stands_only_in_the_present_file() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 고침\n");
    git(&r.root, &["switch", "-qc", "old"]);
    commit(&r.root, "둘째");
    git(&r.root, &["switch", "-q", "main"]);
    write(&r.root, "README.md", "# 또 고침\n");
    let mut s = Screen::open(&r.root);
    let tried = |s: &mut Screen, t: &str| {
        let at = s.at(t, false).unwrap_or_else(|| panic!("“{t}”가 없음\n{}", s.text()));
        s.left_click(at);
        s.caret.is_some()
    };
    s.click("미커밋 1");
    s.click("README.md");
    assert!(!tried(&mut s, "또 고침") && !tried(&mut s, "# shop"));
    s.click("Git");
    s.click("  old");
    s.click("README.md");
    assert!(!tried(&mut s, "# 고침"));
    s.click("커밋 ");
    s.click("둘째");
    s.click("README.md");
    assert!(!tried(&mut s, "# 고침"));
}

#[test]
fn clicking_moves_the_cursor_and_the_edge_belongs_to_the_line() {
    let (_r, mut s) = opened("a.py", "가나 = 1\n\tb\n");
    let (x, y) = s.at("가나", false).unwrap();
    for (at, want) in [
        ((x, y), (x, y)),
        // 두 칸짜리 글자는 오른쪽 반을 눌러도 그 글자다
        ((x + 3, y), (x + 2, y)),
        // 줄 번호를 누르면 줄의 처음이다
        ((x - 3, y), (x, y)),
        ((x + 60, y + 1), (x + 5, y + 1)),
        ((x + 1, y + 1), (x, y + 1)),
        // 마지막 줄바꿈 뒤의 빈 줄
        ((x + 9, y + 2), (x, y + 2)),
    ] {
        s.left_click(at);
        assert_eq!(s.caret, Some(want), "{at:?}");
    }
    // 코드가 없는 아래쪽은 커서를 옮기지 않는다
    s.left_click((x, y + 9));
    assert_eq!(s.caret, Some((x, y + 2)));
}

/// 줄바꿈한 긴 줄에서는 화면에 보이는 줄을 따라 움직인다
#[test]
fn the_cursor_follows_wrapped_lines() {
    use KeyCode::{Down, End, Up};
    let (_r, mut s) = opened("a.txt", &format!("{}\nshort\n", "가나다라".repeat(40)));
    let (x, y) = s.at("가나다라", false).unwrap();
    s.left_click((x + 20, y));
    press(&mut s, &[Down]);
    assert_eq!(s.caret, Some((x + 20, y + 1)));
    press(&mut s, &[Down]);
    assert!(s.caret.unwrap().1 == y + 2);
    let short = s.at("short", false).unwrap().1;
    while s.caret.unwrap().1 < short {
        press(&mut s, &[Down]);
    }
    assert_eq!(s.caret, Some((x + 5, short)), "짧은 줄에서는 줄 끝에 선다");
    // 다시 올라가면 처음 칸을 찾는다
    for _ in 0..short - y {
        press(&mut s, &[Up]);
    }
    assert_eq!(s.caret, Some((x + 20, y)));
    // 조각의 오른쪽 끝을 눌러도 그 조각에 남는다
    s.left_click((159 - 1, y));
    assert_eq!(s.caret.unwrap().1, y);
    press(&mut s, &[End]);
    assert_eq!(s.caret.unwrap().1, short - 1);
    press(&mut s, &[Up, Up, Up, Up, Up, Up]);
    assert_eq!(s.caret, Some((x, y)), "더 올라갈 줄이 없으면 처음에 선다");
}

#[test]
fn typing_scrolls_to_the_cursor() {
    let (_r, mut s) = opened("a.py", &long(300));
    s.left_click(after(&s, "v3 = 3"));
    s.wheel(false, 40, true);
    assert_eq!(s.caret, None, "화면 밖의 커서는 보이지 않는다");
    s.typed("0");
    s.sees("v3 = 30");
    assert!(s.caret.is_some());
    press(&mut s, &[KeyCode::PageDown; 2]);
    let page = s.app.shape.height as usize - 2;
    assert_eq!(s.app.view.as_ref().unwrap().edit.unwrap().line, 2 + page * 2);
    assert!(s.caret.is_some());
    press(&mut s, &[KeyCode::PageUp; 9]);
    assert_eq!((s.first(), s.caret.unwrap().1), (1, 3));
    press(&mut s, &[KeyCode::PageDown; 20]);
    assert!(s.caret.is_some());
    s.sees("v300 = 300");
}

/// 고치는 동안에도 찾기, 넘기기, 뒤로 가기는 된다. 나머지 단축키는 다른 일을 하지 않는다
#[test]
fn shortcuts_while_editing() {
    let (_r, mut s) = opened("a.py", &long(200));
    s.click("README.md");
    s.click("a.py");
    s.left_click(after(&s, "v2 = 2"));
    let edited = |s: &Screen| s.app.view.as_ref().unwrap().edit;
    let before = (s.text(), edited(&s));
    for (k, m) in [
        (KeyCode::Tab, NONE),
        (KeyCode::BackTab, NONE),
        (KeyCode::F(5), NONE),
        (KeyCode::Backspace, KeyModifiers::ALT),
        (KeyCode::Delete, KeyModifiers::CONTROL),
        (KeyCode::Enter, KeyModifiers::ALT),
        (KeyCode::Char('x'), KeyModifiers::CONTROL),
        (KeyCode::Char('x'), KeyModifiers::SUPER),
        (KeyCode::Left, KeyModifiers::CONTROL),
    ] {
        s.key(k, m);
        assert_eq!((s.text(), edited(&s)), before, "{k:?} {m:?}");
    }
    s.key(KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert!(s.first() > 10);
    s.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
    s.typed("READ");
    let find = s.caret;
    assert!(find.is_some_and(|c| c.1 < 10), "찾는 동안에는 찾기 창에 커서가 있다");
    s.key(KeyCode::Esc, NONE);
    assert!(edited(&s).is_some());
    s.key(KeyCode::Left, KeyModifiers::ALT);
    s.sees("# shop");
    assert_eq!(s.caret, None);
}

/// 커서가 보이면 화면은 그대로 있고, 벗어나면 한 줄씩만 따라간다
#[test]
fn the_page_moves_only_when_the_cursor_leaves_it() {
    let (_r, mut s) = opened("a.py", &long(300));
    s.wheel(false, 30, true);
    let top = s.first();
    let last = 3 + s.app.shape.height - 1;
    for y in [3, 15, last] {
        s.left_click((150, y));
        s.typed("0");
        assert_eq!((s.first(), s.caret.unwrap().1), (top, y));
    }
    press(&mut s, &[KeyCode::Down]);
    assert_eq!((s.first(), s.caret.unwrap().1), (top + 1, last));
    s.left_click((150, 3));
    press(&mut s, &[KeyCode::Up]);
    assert_eq!((s.first(), s.caret.unwrap().1), (top, 3));
}

/// 코드를 누르면 키보드로 고르던 목록의 줄은 풀린다
#[test]
fn a_cursor_takes_the_keyboard_from_the_list() {
    let (_r, mut s) = opened("a.py", "x = 1\n");
    s.click("README.md");
    s.key(KeyCode::Up, NONE);
    s.key(KeyCode::Up, NONE);
    assert!(s.app.cursor.is_some());
    s.left_click(after(&s, "# shop"));
    assert_eq!(s.app.cursor, None);
    let picked: Vec<_> = s.lines().into_iter().filter(|l| l.starts_with('❯')).collect();
    assert!(picked.len() == 1 && picked[0].contains("README.md"), "{}", s.text());
    s.sees("고치는 중");
}

#[test]
fn color_follows_what_is_typed() {
    let (_r, mut s) = opened("a.py", "x = 1\ny = 2\n");
    let plain = s.color("x = 1", false).0;
    s.left_click(s.at("x = 1", false).unwrap());
    // 색을 입히는 동안 더 쳐도 마지막 글자까지 맞는 색이 된다
    for c in ['#', ' '] {
        s.ui.event(&mut s.app, Event::Key(KeyCode::Char(c).into()));
    }
    assert_eq!(s.app.pending, 1, "색은 한 번에 하나씩만 입힌다");
    s.settle();
    assert_eq!(s.color("x = 1", false).0, theme::tok(peektree::text::Tok::Comment).fg.unwrap());
    press(&mut s, &[KeyCode::Backspace; 2]);
    assert_eq!(s.color("x = 1", false).0, plain);
}

/// 고치지 않았으면 에이전트가 고친 내용이 들어오고 커서는 같은 코드를 따라간다.
/// 고쳤으면 내 글자가 남는다
#[test]
fn an_agent_writing_the_same_file() {
    let (r, mut s) = opened("a.py", "one = 1\ntwo = 2\n");
    let again = |s: &mut Screen| {
        s.app.dirty(Dirty::Tree(r.root.clone()));
        s.settle();
    };
    s.left_click(after(&s, "two"));
    write(&r.root, "a.py", "zero = 0\none = 1\ntwo = 2\n");
    again(&mut s);
    s.sees("zero = 0");
    assert_eq!(s.caret, Some(after(&s, "two")));
    s.typed("!");
    write(&r.root, "a.py", "gone\n");
    again(&mut s);
    s.sees("two! = 2");
    s.misses("gone");
    s.key(KeyCode::Esc, NONE);
    s.sees("gone");
    s.misses("two!");
    // 파일이 줄거나 지워져도 커서가 없는 줄에 남지 않는다
    s.left_click(after(&s, "gone"));
    write(&r.root, "a.py", "가\n");
    again(&mut s);
    assert_eq!(s.app.view.as_ref().unwrap().edit.map(|e| e.at), Some(3));
    std::fs::remove_file(r.root.join("a.py")).unwrap();
    again(&mut s);
    assert_eq!(s.caret, None);
    s.typed("x");
    s.sees("파일이 지워졌습니다.");
}

/// 읽던 줄 표시는 고치면 없어진다. 줄 번호가 더 맞지 않기 때문이다
#[test]
fn the_marked_line_goes_away_when_edited() {
    need_ty();
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.click("전체 파일");
    s.click("▸ src");
    s.click("▸ app");
    s.click("main.py");
    s.jump("named(a)");
    s.sees("1번 줄");
    s.left_click(s.at("return x", false).unwrap());
    s.sees("1번 줄");
    s.typed("a");
    s.misses("1번 줄");
}

/// 아무렇게나 눌러도 내용과 커서가 단순한 계산과 같다
#[test]
fn random_editing_matches_a_simple_model() {
    let mut seed: u32 = std::env::var("PEEK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(3);
    let mut dice = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) as usize % n
    };
    for nl in ["\n", "\r\n"] {
        let start = format!("def f(a):{nl}\treturn '가나' # {}{nl}{nl}x = 1", "긴 말 ".repeat(40));
        let (r, mut s) = opened("a.py", &start);
        s.buf.resize(ratatui::layout::Rect::new(0, 0, 120, 12));
        s.settle();
        s.left_click(s.at("def", false).unwrap());
        let (mut want, mut at) = (start, 0);
        for n in 0..400 {
            // 줄바꿈 글자 둘은 한 글자로 센다
            let left = |t: &str, at: usize| match () {
                _ if t[..at].ends_with("\r\n") => 2,
                _ => t[..at].chars().next_back().map_or(0, char::len_utf8),
            };
            let right = |t: &str, at: usize| match () {
                _ if t[at..].starts_with("\r\n") => 2,
                _ => t[at..].chars().next().map_or(0, char::len_utf8),
            };
            match dice(12) {
                0..=2 => {
                    let c = ['a', '한', ' ', '"', '#', '(', '😀'][dice(7)];
                    press(&mut s, &[KeyCode::Char(c)]);
                    want.insert(at, c);
                    at += c.len_utf8();
                }
                3 => {
                    press(&mut s, &[KeyCode::Enter]);
                    want.insert_str(at, nl);
                    at += nl.len();
                }
                4 => {
                    s.ui.event(&mut s.app, Event::Paste("p\rq".into()));
                    s.settle();
                    want.insert_str(at, &format!("p{nl}q"));
                    at += 2 + nl.len();
                }
                5 | 6 => {
                    press(&mut s, &[KeyCode::Backspace]);
                    let n = left(&want, at);
                    want.replace_range(at - n..at, "");
                    at -= n;
                }
                7 => {
                    press(&mut s, &[KeyCode::Delete]);
                    let n = right(&want, at);
                    want.replace_range(at..at + n, "");
                }
                8 => {
                    press(&mut s, &[KeyCode::Left]);
                    at -= left(&want, at);
                }
                9 => {
                    press(&mut s, &[KeyCode::Right]);
                    at += right(&want, at);
                }
                // 화면의 줄을 따라가는 이동은 자리만 받아 온다
                k => {
                    match k {
                        10 => press(&mut s, &[[KeyCode::Up, KeyCode::Down][dice(2)]]),
                        _ => s.left_click((60 + dice(50) as u16, 3 + dice(8) as u16)),
                    }
                    let (t, e, _) = s.app.view.as_ref().unwrap().editing().unwrap();
                    at = t.start(e.line) + e.at;
                }
            }
            let (t, e, _) = s.app.view.as_ref().unwrap().editing().unwrap();
            assert_eq!((t.src.as_str(), t.start(e.line) + e.at), (want.as_str(), at), "{n}번째");
            assert!(s.caret.is_some(), "{n}번째에 커서가 보이지 않음\n{}", s.text());
        }
        // 고친 화면은 그 내용의 파일을 새로 연 화면과 색까지 같다
        let paint = |s: &Screen| {
            let x = s.buf.area.width - s.app.shape.width;
            let rows = 3..s.buf.area.height - 1;
            rows.flat_map(|y| (x..s.buf.area.width - 1).map(move |x| (x, y)))
                .map(|p| s.buf[p].clone())
                .collect::<Vec<_>>()
        };
        press(&mut s, &[KeyCode::PageUp; 30]);
        let edited = paint(&s);
        write(&r.root, "a.py", &want);
        press(&mut s, &[KeyCode::Esc]);
        s.left_click(s.at(" 1 ", false).unwrap());
        assert_eq!(src(&s), want);
        assert!(paint(&s) == edited, "{}", s.text());
    }
}
