//! 지금 파일의 코드에 커서를 두고 고친다.

use crate::common::{NONE, Repo, Screen, commit, git, long, need_ty, write};
use crossterm::event::{Event, KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use peektree::theme;
use peektree::watch::Dirty;

/// 파일 하나를 연 화면
fn opened(name: &str, src: &str) -> (Repo, Screen) {
    let r = Repo::new();
    write(&r.root, name, src);
    let mut s = Screen::open(&r.root);
    s.menu("파일");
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
    press(&mut s, &[KeyCode::Esc; 2]);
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
    s.click("  old");
    s.click("README.md");
    assert!(!tried(&mut s, "# 고침"));
    s.menu("커밋");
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
        // 줄 번호와 코드 사이를 누르면 줄의 처음이다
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

/// 이어지는 조각은 들여써 놓이고, 커서와 누르는 자리도 그 글자를 따라간다
#[test]
fn the_cursor_stands_on_indented_pieces() {
    use KeyCode::{Down, End, Up};
    let line = format!("    call({}last)", "argument, ".repeat(16));
    let (_r, mut s) = opened("a.py", &format!("{line}\nx = 1\n"));
    let (x, y) = s.at("call(", false).unwrap();
    let last = s.at("last)", false).unwrap();
    assert_eq!(last.1, y + 1, "{}", s.text());
    let row = &s.lines()[y as usize + 1];
    assert!(row.contains("argument, last)") && !row.contains("│"), "{row}");
    let first = s.code()[y as usize + 1].find("argument").unwrap() as u16 + (160 - s.app.shape.width - 1);
    assert_eq!(first, x + 2, "들여쓴 줄보다 두 칸 안쪽");
    s.left_click(last);
    assert_eq!(s.caret, Some(last));
    s.typed("z");
    s.sees("zlast)");
    press(&mut s, &[End]);
    assert_eq!(s.caret, Some((last.0 + 6, last.1)));
    press(&mut s, &[Up, Down]);
    assert_eq!(s.caret, Some((last.0 + 6, last.1)), "올라갔다 내려오면 제자리다");
    // 들여쓴 빈자리를 누르면 그 조각의 첫 글자에 선다
    s.left_click((x - 2, last.1));
    assert_eq!(s.caret, Some((first, last.1)));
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
    assert_eq!((s.first(), s.caret.unwrap().1), (1, 1));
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
        (KeyCode::BackTab, NONE),
        (KeyCode::F(5), NONE),
        (KeyCode::Backspace, KeyModifiers::ALT),
        (KeyCode::Delete, KeyModifiers::CONTROL),
        (KeyCode::Enter, KeyModifiers::ALT),
        (KeyCode::Char('x'), KeyModifiers::CONTROL),
        (KeyCode::Char('x'), KeyModifiers::SUPER),
        // 고친 글자가 없으면 저장할 것도 없다
        (KeyCode::Char('s'), KeyModifiers::CONTROL),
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
    let last = s.app.shape.height;
    for y in [1, 15, last] {
        s.left_click((150, y));
        s.typed("0");
        assert_eq!((s.first(), s.caret.unwrap().1), (top, y));
    }
    press(&mut s, &[KeyCode::Down]);
    assert_eq!((s.first(), s.caret.unwrap().1), (top + 1, last));
    s.left_click((150, 1));
    press(&mut s, &[KeyCode::Up]);
    assert_eq!((s.first(), s.caret.unwrap().1), (top, 1));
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
    let picked: Vec<_> = s.lines().into_iter().filter(|l| l.contains('❯')).collect();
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
    press(&mut s, &[KeyCode::Esc; 2]);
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
    s.menu("파일");
    s.click("▸ 📁 src/app");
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
            // 저장할 때마다 파일이 계산과 똑같다
            if dice(20) == 0 {
                save(&mut s);
                assert!(!s.app.view.as_ref().unwrap().dirty());
                assert_eq!(read(&r, "a.py"), want, "{n}번째 저장");
            }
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

const CTRL: KeyModifiers = KeyModifiers::CONTROL;
const UNSAVED: &str = "저장하지 않은 수정이 있습니다. Ctrl+S 저장, Esc 두 번 버리기";
const CLASH: &str = "그사이 파일이 바뀌어 저장하지 않았습니다. 한 번 더 누르면 덮어씁니다";

fn save(s: &mut Screen) {
    s.key(KeyCode::Char('s'), CTRL);
}

#[track_caller]
fn read(r: &Repo, p: &str) -> String {
    std::fs::read_to_string(r.root.join(p)).unwrap()
}

fn again(r: &Repo, s: &mut Screen) {
    s.app.dirty(Dirty::Tree(r.root.clone()));
    s.settle();
}

#[test]
fn b26_ctrl_s_saves() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("README.md");
    assert_eq!(s.count("미커밋"), Some(0), "{}", s.text());
    s.left_click(after(&s, "# shop"));
    s.misses("저장 안 함");
    s.typed("0");
    s.sees("README.md  저장 안 함");
    assert_eq!(read(&r, "README.md"), "# shop\n");
    let at = s.caret;
    save(&mut s);
    assert_eq!(read(&r, "README.md"), "# shop0\n");
    s.misses("저장 안 함");
    s.sees("저장했습니다");
    assert_eq!(s.count("미커밋"), Some(1), "{}", s.text());
    assert_eq!(s.caret, at, "저장한 뒤 이어서 칠 수 있다");
    s.typed("1");
    save(&mut s);
    assert_eq!(read(&r, "README.md"), "# shop01\n");
    // 도로 지워 저장한 내용과 같아지면 저장할 것이 없다
    s.typed("2");
    s.sees("저장 안 함");
    press(&mut s, &[KeyCode::Backspace]);
    s.misses("저장 안 함");
    // 한글을 치는 상태에서도 듣는다
    s.typed("3");
    s.key(KeyCode::Char('ㄴ'), CTRL);
    assert_eq!(read(&r, "README.md"), "# shop013\n");
    press(&mut s, &[KeyCode::Esc]);
    assert_eq!(s.caret, None);
    s.sees("# shop013");
    // 고치고 있지 않으면 아무 일도 없다
    save(&mut s);
    s.misses("저장했습니다");
}

#[test]
fn b27_only_the_typed_letters_change_on_disk() {
    let r = Repo::new();
    git(&r.root, &["config", "core.autocrlf", "false"]);
    let old = "\u{feff}a = 1\r\nb = 2\r\nc = 3\nd = 4";
    write(&r.root, "crlf.py", old);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(r.root.join("crlf.py"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::hard_link(r.root.join("crlf.py"), r.root.join("twin.py")).unwrap();
    }
    commit(&r.root, "Windows 줄 끝");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("crlf.py");
    s.left_click(after(&s, "b = 2"));
    s.typed("0");
    save(&mut s);
    let one = old.replace("b = 2", "b = 20");
    assert_eq!(read(&r, "crlf.py"), one);
    assert!(git(&r.root, &["diff", "--stat", "--", "crlf.py"]).contains("1 insertion(+), 1 deletion(-)"));
    // 한 번 저장한 뒤에도 BOM을 지킨다
    s.typed("0");
    save(&mut s);
    assert_eq!(read(&r, "crlf.py"), old.replace("b = 2", "b = 200"));
    press(&mut s, &[KeyCode::Backspace]);
    s.sees("저장 안 함");
    save(&mut s);
    assert_eq!(read(&r, "crlf.py"), one);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let m = std::fs::metadata(r.root.join("crlf.py")).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o755);
        assert_eq!(read(&r, "twin.py"), one, "같은 파일에 쓴다");
    }
}

/// 떠나는 길마다 막히고, 고친 글자와 자리는 그대로다
#[test]
fn b28_unsaved_letters_are_not_lost_by_leaving() {
    need_ty();
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "a.py", "def f():\n    return 1\n\nx = f()\ny = f()\n");
    commit(&r.root, "작업");
    write(&r.root, "b.py", "b = 1\n");
    r.tree("aa");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("README.md");
    s.click("a.py");
    s.left_click(after(&s, "x = f()"));
    s.typed("0");
    type Way = (&'static str, fn(&mut Screen));
    let ways: [Way; 12] = [
        ("오른쪽 클릭", |s| {
            s.mouse(MouseEventKind::Down(MouseButton::Right), (150, 20), NONE);
            s.settle();
        }),
        ("다른 파일", |s| s.click("b.py")),
        ("뒤로", |s| s.click_right("뒤로")),
        ("Alt+←", |s| s.key(KeyCode::Left, KeyModifiers::ALT)),
        ("정의", |s| s.jump("f()0")),
        ("사용하는 곳", |s| {
            s.jump("f():");
            assert!(s.app.uses.is_some(), "{}", s.text());
            s.key(KeyCode::Enter, NONE);
        }),
        ("찾기", |s| {
            s.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
            s.typed("b.py");
            s.key(KeyCode::Enter, NONE);
        }),
        ("끝내기", |s| s.key(KeyCode::Char('c'), KeyModifiers::CONTROL)),
        ("다른 워크트리", |s| {
            s.menu("Git");
            s.click("aa");
        }),
        ("브랜치", |s| {
            s.menu("Git");
            s.click("  main");
        }),
        ("커밋 그래프", |s| {
            s.menu("Git");
            s.click("커밋 그래프");
        }),
        ("커밋", |s| {
            s.menu_of("커밋", 1);
            s.click("작업");
            s.click("a.py");
        }),
    ];
    let tab = s.app.tab;
    for (what, go) in ways {
        go(&mut s);
        assert!(s.text().contains(UNSAVED), "{what}\n{}", s.text());
        assert!(src(&s).contains("x = f()0\n"), "{what}");
        assert!(!s.app.quit && s.caret.is_some() && s.app.find.is_none() && s.app.uses.is_none(), "{what}");
        // 다른 키를 누르면 알림이 사라진다
        s.key(KeyCode::F(1), NONE);
        s.misses(UNSAVED);
        if s.app.tab != tab {
            s.menu("파일");
        }
    }
    // Esc 한 번은 묻기만 하고, 다른 것을 하면 처음부터 다시 센다
    for f in [
        (|s| s.key(KeyCode::Left, NONE)) as fn(&mut Screen),
        |s| s.left_click(after(s, "x = f()0")),
        |s| {
            s.ui.event(&mut s.app, Event::Paste(String::new()));
            s.settle();
        },
    ] {
        press(&mut s, &[KeyCode::Esc]);
        s.sees("Esc를 한 번 더 누르면 저장하지 않은 글자를 버립니다");
        assert!(s.caret.is_some());
        f(&mut s);
    }
    press(&mut s, &[KeyCode::Esc]);
    s.sees("x = f()0");
    press(&mut s, &[KeyCode::Esc]);
    assert_eq!(s.caret, None);
    s.misses("f()0");
    s.misses("저장 안 함");
    s.click("b.py");
    s.sees("b = 1");
    s.typed("q");
    assert!(s.app.quit);
}

/// 저장한 뒤에는 어디로든 갈 수 있다
#[test]
fn saved_letters_do_not_hold() {
    let (r, mut s) = opened("a.py", "x = 1\n");
    s.left_click(after(&s, "x = 1"));
    s.typed("0");
    save(&mut s);
    s.click("README.md");
    s.sees("# shop");
    s.click_right("뒤로");
    s.sees("x = 10");
    s.key(KeyCode::Char('c'), CTRL);
    assert!(s.app.quit);
    assert_eq!(read(&r, "a.py"), "x = 10\n");
}

#[test]
fn b29_a_file_changed_meanwhile_is_not_overwritten() {
    let (r, mut s) = opened("a.py", "x = 1\ny = 2\n");
    s.left_click(after(&s, "x = 1"));
    s.typed("0");
    // 화면이 알아채기 전에 바뀌었어도, 크기가 같아도 안다
    write(&r.root, "a.py", "x = 1\ny = 3\n");
    save(&mut s);
    s.sees(CLASH);
    s.sees("x = 10");
    s.sees("저장 안 함");
    assert_eq!(read(&r, "a.py"), "x = 1\ny = 3\n");
    // 그 뒤에 또 바뀌었거나 글자를 더 고쳤으면 다시 묻는다
    write(&r.root, "a.py", "x = 1\ny = 4\n");
    save(&mut s);
    s.sees(CLASH);
    s.typed("0");
    save(&mut s);
    s.sees(CLASH);
    assert_eq!(read(&r, "a.py"), "x = 1\ny = 4\n");
    save(&mut s);
    s.sees("저장했습니다");
    assert_eq!(read(&r, "a.py"), "x = 100\ny = 2\n");
    // 에이전트가 똑같이 고쳤으면 물을 것이 없다
    s.typed("!");
    write(&r.root, "a.py", "x = 100!\ny = 2\n");
    save(&mut s);
    s.sees("저장했습니다");
    // 지워졌으면 한 번 묻고 다시 만든다
    s.typed("?");
    std::fs::remove_file(r.root.join("a.py")).unwrap();
    save(&mut s);
    s.sees("그사이 파일이 지워져 저장하지 않았습니다. 한 번 더 누르면 다시 만듭니다");
    assert!(!r.root.join("a.py").exists());
    save(&mut s);
    assert_eq!(read(&r, "a.py"), "x = 100!?\ny = 2\n");
}

/// 쓰지 못하면 이유를 알리고 글자는 남긴다
#[test]
fn a_failed_save_keeps_the_letters() {
    let r = Repo::new();
    write(&r.root, "d/a.py", "x = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("▸ 📁 d ");
    s.click("a.py");
    s.left_click(after(&s, "x = 1"));
    s.typed("0");
    let kept = |s: &Screen, why: &str| {
        s.sees(why);
        s.sees("저장 안 함");
        assert_eq!(src(s), "x = 10\n");
    };
    let p = r.root.join("d/a.py");
    let lock = |on: bool| {
        let mut m = std::fs::metadata(&p).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        m.set_readonly(on);
        std::fs::set_permissions(&p, m).unwrap();
    };
    lock(true);
    save(&mut s);
    kept(&s, "저장하지 못했습니다. 파일을 쓸 권한이 없습니다");
    assert_eq!(read(&r, "d/a.py"), "x = 1\n");
    lock(false);
    std::fs::remove_dir_all(r.root.join("d")).unwrap();
    save(&mut s);
    kept(&s, "그사이 파일이 지워져");
    save(&mut s);
    kept(&s, "저장하지 못했습니다. 폴더가 지워졌습니다");
    // 그 자리에 폴더가 생겼다
    std::fs::create_dir_all(&p).unwrap();
    save(&mut s);
    kept(&s, "저장하지 못했습니다. 폴더입니다.");
    #[cfg(unix)]
    {
        std::fs::remove_dir(&p).unwrap();
        std::os::unix::fs::symlink(r.root.join("README.md"), &p).unwrap();
        save(&mut s);
        kept(&s, "그사이 다른 파일을 가리키는 링크로 바뀌어 저장하지 못했습니다");
        assert_eq!(read(&r, "README.md"), "# shop\n");
    }
}

#[test]
fn b30_the_present_side_of_a_diff_opens_the_whole_file() {
    let r = Repo::new();
    write(&r.root, "a.py", &long(200));
    git(&r.root, &["switch", "-qc", "work"]);
    commit(&r.root, "긴 파일");
    write(&r.root, "a.py", &long(200).replace("v50 = 50\n", "v50 = 5\n").replace("v70 = 70\n", ""));
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("a.py");
    let before = s.text();
    // 왼쪽의 이전 코드는 그대로인 줄도 고칠 수 없다
    let mid = 160 - s.app.shape.width - 1 + s.app.shape.half();
    for t in ["v50 = 50", "v49 = 49", "v70 = 70"] {
        let at = s.at(t, false).unwrap();
        assert!(at.0 < mid);
        s.left_click(at);
        assert_eq!((s.text(), s.caret), (before.clone(), None), "{t}");
    }
    let old = s.at("v50 = 5", false).unwrap();
    s.left_click((mid + 8 + 7, old.1));
    // 누른 줄이 같은 높이에 있다
    let new = after(&s, "v50 = 5");
    assert_eq!((s.caret, new.1), (Some(new), old.1));
    s.misses("바뀌지 않은");
    s.sees("v60 = 60");
    assert!(s.lines().iter().any(|l| l.contains('❯') && l.contains("a.py")), "{}", s.text());
    s.typed("5");
    save(&mut s);
    assert_eq!(read(&r, "a.py").lines().nth(49), Some("v50 = 55"));
    s.click_right("뒤로");
    s.sees("바뀌지 않은");
    s.sees("v50 = 55");
    assert_eq!(s.caret, None);
    // 전체 diff에서도 같다
    s.menu("diff");
    s.click("a.py");
    let at = s.at("v2 = 2", false).unwrap();
    s.left_click(at);
    s.sees("고치는 중");
    assert_eq!(s.caret.map(|c| c.1), Some(1 + 1), "첫 줄 위로는 더 내려가지 않는다");
    assert!(s.lines().iter().any(|l| l.contains('❯') && l.contains("a.py")), "{}", s.text());
    // 전체 diff의 목록이 옆에 있어도 저장하지 않은 글자는 지킨다
    s.key(KeyCode::End, NONE);
    s.typed("2");
    for t in ["a.py", "main"] {
        s.click(t);
        s.sees(UNSAVED);
        assert!(src(&s).contains("v2 = 22\n"));
    }
    save(&mut s);
    s.click_right("뒤로");
    s.sees("a.py  추가 +199");
    s.sees("v2 = 22");
}

/// diff를 읽은 뒤에 바뀐 파일은 지금 내용으로 열린다
#[test]
fn a_diff_opens_the_file_as_it_is_now() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 지금\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("README.md");
    write(&r.root, "README.md", "머리\n# 지금\n끝\n");
    s.left_click(after(&s, "# 지금"));
    s.sees("끝");
    assert_eq!(s.caret, Some(after(&s, "# 지금")));
}

/// 좁은 화면에서는 이전과 지금 코드가 위아래로 있다
#[test]
fn a_narrow_diff_opens_from_any_present_line() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 지금\n");
    let mut s = Screen::open(&r.root);
    s.buf.resize(ratatui::layout::Rect::new(0, 0, 100, 20));
    s.settle();
    s.menu("미커밋");
    s.click("README.md");
    s.left_click(s.at("# shop", false).unwrap());
    assert_eq!(s.caret, None);
    let at = after(&s, "# 지금");
    s.left_click((at.0 + 5, at.1));
    s.typed("!");
    assert_eq!(src(&s), "# 지금!\n");
}

/// 고치면 원래 내용을 잃는 파일과, 지금 파일이 아닌 코드는 고칠 수 없다
#[test]
fn b31_some_files_cannot_be_edited() {
    let r = Repo::new();
    std::fs::write(r.root.join("bad.txt"), b"ab\xff\xfecd\n").unwrap();
    write(&r.root, "empty.txt", "");
    #[cfg(unix)]
    std::os::unix::fs::symlink("README.md", r.root.join("link.md")).unwrap();
    let names = [
        ("bad.txt", "ab", "UTF-8이 아닌 글자가 있어 고칠 수 없습니다"),
        #[cfg(unix)]
        ("link.md", "README.md", "다른 파일을 가리키는 링크라서 고칠 수 없습니다"),
    ];
    let mut s = Screen::open(&r.root);
    for tab in ["파일", "미커밋"] {
        s.menu(tab);
        for (name, t, why) in names {
            s.click(name);
            let y = s.code().iter().skip(1).position(|l| l.contains(t)).unwrap() + 1;
            s.left_click((158, y as u16));
            s.sees(why);
            assert!(!s.app.editing());
            s.typed("x");
        }
    }
    #[cfg(unix)]
    assert_eq!(std::fs::read_link(r.root.join("link.md")).unwrap().to_str(), Some("README.md"));
    assert_eq!(std::fs::read(r.root.join("bad.txt")).unwrap(), b"ab\xff\xfecd\n");
    s.menu("파일");
    s.click("empty.txt");
    s.left_click(s.at("빈 파일입니다.", false).unwrap());
    assert!(!s.app.editing());
}

#[test]
fn past_code_cannot_be_edited() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 넣어 둠\n");
    git(&r.root, &["stash", "push", "-q", "-m", "나중에"]);
    let mut s = Screen::open(&r.root);
    s.click("▸ stash");
    s.click("나중에");
    s.click("README.md");
    let at = s.at("# 넣어 둠", false).unwrap();
    let before = s.text();
    s.left_click(at);
    assert_eq!((s.text(), s.app.editing()), (before, false));
    // 지금 폴더에서 보는 지난 커밋과 저장소 밖의 파일도 그렇다
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "a.py", "import os\nx = os.getcwd()\n");
    commit(&r.root, "작업");
    let mut s = Screen::open(&r.root);
    s.menu_of("커밋", 1);
    s.click("작업");
    s.click("a.py");
    let before = s.text();
    s.left_click(s.at("getcwd", false).unwrap());
    assert_eq!((s.text(), s.app.editing()), (before, false));
    need_ty();
    s.menu("파일");
    s.click("a.py");
    s.jump("getcwd");
    s.sees("표준 라이브러리");
    let before = s.text();
    s.left_click(s.at("def getcwd", false).unwrap());
    assert_eq!((s.text(), s.app.editing()), (before, false));
}

/// 서브모듈의 파일도 고치고 저장한다
#[test]
fn a_submodule_file_can_be_saved() {
    let (r, sub) = (Repo::new(), Repo::new());
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    commit(&r.root, "서브모듈");
    let mut s = Screen::open(&r.root);
    s.click("▸ 서브모듈");
    s.click("libs/kit");
    s.click("README.md");
    assert_eq!(s.count("미커밋"), Some(0), "{}", s.text());
    s.left_click(after(&s, "# shop"));
    s.typed("0");
    save(&mut s);
    assert_eq!(read(&r, "libs/kit/README.md"), "# shop0\n");
    assert_eq!(s.count("미커밋"), Some(1), "{}", s.text());
    assert!(s.app.editing());
}

/// 고치던 파일이 고칠 수 없는 파일로 바뀌면 커서가 없어진다
#[test]
fn a_file_that_stops_being_text_drops_the_cursor() {
    let (r, mut s) = opened("a.txt", "ab\n");
    s.left_click(after(&s, "ab"));
    std::fs::write(r.root.join("a.txt"), b"ab\xff\n").unwrap();
    again(&r, &mut s);
    assert!(!s.app.editing());
    s.typed("x");
    s.left_click(after(&s, "ab"));
    s.sees("UTF-8이 아닌 글자가 있어");
}

/// 다 지우고 저장한 파일은 이어서 쓸 수 있고, 그만두면 빈 파일이다
#[test]
fn an_emptied_file_can_be_saved() {
    let (r, mut s) = opened("a.txt", "ab");
    s.left_click(after(&s, "ab"));
    press(&mut s, &[KeyCode::Backspace; 2]);
    save(&mut s);
    assert_eq!(read(&r, "a.txt"), "");
    s.typed("c");
    save(&mut s);
    assert_eq!(read(&r, "a.txt"), "c");
    press(&mut s, &[KeyCode::Backspace]);
    save(&mut s);
    press(&mut s, &[KeyCode::Esc]);
    s.sees("빈 파일입니다.");
}

/// 밖에서 고치면 왼쪽 줄이 잠깐 밝아지고, 내가 저장한 것에는 밝아지지 않는다
#[test]
fn only_outside_edits_light_up_the_row() {
    let (r, mut s) = opened("a.py", "x = 1\n");
    write(&r.root, "b.py", "b = 1\n");
    again(&r, &mut s);
    assert!(s.app.fresh.contains_key(&r.root));
    s.app.fresh.clear();
    s.left_click(after(&s, "x = 1"));
    for n in 0..3 {
        s.typed("0");
        save(&mut s);
        again(&r, &mut s);
        s.sees("저장했습니다");
        assert!(s.app.fresh.is_empty(), "{n}");
    }
    write(&r.root, "b.py", "b = 1000\n");
    again(&r, &mut s);
    assert!(s.app.fresh.contains_key(&r.root));
    // 저장했다는 답을 밖에서 고친 일이 덮지 않는다
    s.sees("저장했습니다");
    s.app.fresh.clear();
    // 같은 파일이라도 밖에서 고치면 밝아진다
    s.key(KeyCode::F(1), NONE);
    write(&r.root, "a.py", "x = 1000000\n");
    again(&r, &mut s);
    assert!(s.app.fresh.contains_key(&r.root));
    s.sees("x = 1000000");
}

/// 커밋된 내용으로 되돌려 저장하면 변경 목록에서 빠진다
#[test]
fn saving_the_committed_text_removes_the_change() {
    let r = Repo::new();
    write(&r.root, "README.md", "# shop!\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("README.md");
    let at = s.at("# shop!", false).unwrap();
    s.left_click((158, at.1));
    press(&mut s, &[KeyCode::Backspace]);
    save(&mut s);
    assert_eq!(s.count("미커밋"), Some(0), "{}", s.text());
    s.sees("저장했습니다");
    s.click_right("뒤로");
    s.sees("이 파일에는 이제 커밋하지 않은 변경이 없습니다.");
}

/// 탭으로 들여쓴 파일에는 탭을, 나머지에는 빈칸 넷을 넣는다. 줄을 나눌 때는 들여쓰지 않는다
#[test]
fn tab_indents() {
    for (old, new) in [
        ("a\n    b\n", "a\n    b    \nc\n"),
        ("a\n\tb\n", "a\n\tb\t\nc\n"),
        ("\ta\nb\n", "\ta\nb\t\nc\n"),
        ("a\r\n\tb\r\n", "a\r\n\tb\t\r\nc\r\n"),
    ] {
        let (_r, mut s) = opened("a.txt", old);
        s.left_click(after(&s, "b"));
        press(&mut s, &[KeyCode::Tab, KeyCode::Enter, KeyCode::Char('c')]);
        assert_eq!(src(&s), new);
    }
}

/// 아무 데나 누르고 쳐도 저장하지 않은 글자는 Esc 두 번으로만 없어지고, 저장하지 않은 파일은 그대로다
#[test]
fn random_use_never_loses_letters() {
    let mut seed: u32 = std::env::var("PEEK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(5);
    let mut dice = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) as usize % n
    };
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "a.py", &long(60));
    commit(&r.root, "작업");
    write(&r.root, "a.py", &long(60).replace("v9 = 9\n", "v9 = 0\nnew = 1\n"));
    write(&r.root, "b.txt", &long(9));
    r.tree("aa");
    let mut s = Screen::open(&r.root);
    let (mut held, mut saves) = (0, 0);
    for n in 0..500 {
        let now = |s: &Screen| {
            let v = s.app.view.as_ref()?;
            let (t, e, _) = v.editing()?;
            Some((v.id, s.app.cur.dir.join(&v.page.as_ref().unwrap().path), t.src.clone(), e.dirty))
        };
        let before = now(&s);
        let disk = before.as_ref().map(|b| std::fs::read_to_string(&b.1).unwrap());
        let (mut esc, mut typed, mut saved) = (false, false, false);
        match dice(14) {
            0..=3 => {
                let at = (dice(54) as u16, dice(12) as u16);
                s.left_click(at);
            }
            4..=6 => {
                let at = (55 + dice(100) as u16, 1 + dice(30) as u16);
                s.left_click(at);
            }
            7 | 8 => {
                typed = s.app.find.is_none();
                s.typed(["x", "1", " ", "한"][dice(4)]);
            }
            9 => {
                esc = true;
                s.key(KeyCode::Esc, NONE);
            }
            10 => {
                saved = true;
                save(&mut s);
            }
            11 => {
                let k = [KeyCode::Enter, KeyCode::Tab, KeyCode::Backspace, KeyCode::Delete][dice(4)];
                typed = s.app.find.is_none();
                s.key(k, NONE);
            }
            12 => {
                let (c, m) = [('p', CTRL), ('d', CTRL), ('u', CTRL), ('b', KeyModifiers::ALT)][dice(4)];
                s.key(KeyCode::Char(c), m);
            }
            _ => s.wheel(false, 3, dice(2) == 0),
        }
        let Some((id, path, src, true)) = before else { continue };
        if saved {
            saves += 1;
            assert_eq!(std::fs::read_to_string(&path).unwrap(), src, "{n}");
            continue;
        }
        assert_eq!(std::fs::read_to_string(&path).ok(), disk, "{n}: 저장하지 않았는데 파일이 바뀜");
        let after = now(&s);
        if esc && after.is_none() {
            continue;
        }
        let after = after.unwrap_or_else(|| panic!("{n}: 고치던 코드가 없어짐\n{}", s.text()));
        assert_eq!(after.0, id, "{n}");
        assert!(typed || after.2 == src, "{n}");
        held += usize::from(s.text().contains(UNSAVED));
    }
    assert!(held > 0 && saves > 0, "막힌 적 {held}번, 저장 {saves}번");
}

/// diff에서 열어 고친 파일도 BOM을 지키고, 파일의 끝을 누르면 끝이 화면 아래에 맞는다
#[test]
fn a_file_opened_from_a_diff_keeps_its_mark() {
    let r = Repo::new();
    let old = format!("\u{feff}{}", long(200));
    write(&r.root, "a.py", &old);
    commit(&r.root, "BOM");
    write(&r.root, "a.py", &old.replace("v200 = 200", "v200 = 2"));
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("a.py");
    s.left_click((158, s.at("v200 = 2", false).unwrap().1));
    assert_eq!(s.caret.unwrap().1, 1 + s.app.shape.height - 2, "마지막 줄바꿈 뒤의 빈 줄이 맨 아래다");
    s.typed("0");
    save(&mut s);
    s.sees("저장했습니다");
    assert_eq!(read(&r, "a.py"), old.replace("v200 = 200", "v200 = 20"));
}
