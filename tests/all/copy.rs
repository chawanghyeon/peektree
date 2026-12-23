//! 줄 번호를 누르거나 끌어 에이전트에게 줄 위치를 복사한다.

use crate::common::{Repo, Screen, commit, git, write};
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use peektree::theme;
use std::sync::Arc;

const NONE: KeyModifiers = KeyModifiers::NONE;
const LEFT: MouseButton = MouseButton::Left;

/// 이 줄 번호 칸
fn no(s: &Screen, code: &str) -> (u16, u16) {
    let (x, y) = s.at(code, false).unwrap_or_else(|| panic!("화면에 “{code}”가 없음\n{}", s.text()));
    (x - 4, y)
}

fn press(s: &mut Screen, at: (u16, u16)) {
    s.left_click(at);
}

fn drag(s: &mut Screen, at: (u16, u16)) {
    s.mouse(MouseEventKind::Drag(LEFT), at, NONE);
    s.settle();
}

fn release(s: &mut Screen, at: (u16, u16)) {
    s.mouse(MouseEventKind::Up(LEFT), at, NONE);
    s.settle();
}

/// 누르고, 지나가고, 뗀다
fn pull(s: &mut Screen, all: &[(u16, u16)]) {
    press(s, all[0]);
    for at in &all[1..] {
        drag(s, *at);
    }
    release(s, all[all.len() - 1]);
}

/// 지금까지 복사한 것
fn took(s: &Screen) -> Vec<String> {
    std::mem::take(&mut s.copied.lock().unwrap())
}

/// 폴더를 펼치고 파일을 연 화면
fn opened() -> (Repo, Screen) {
    let r = Repo::new();
    let lines: String = (1..=300).map(|n| format!("v{n} = {n}\n")).collect();
    write(&r.root, "src/app/main.py", &lines);
    commit(&r.root, "길게");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("src/app");
    s.click("main.py");
    (r, s)
}

#[test]
fn a_line_number_copies_its_place() {
    let (_r, mut s) = opened();
    let at = no(&s, "v4 = 4");
    press(&mut s, at);
    // 누른 번호를 밝히고, 떼야 복사한다
    assert_eq!(s.buf[at].bg, theme::ON);
    assert_eq!(took(&s), [""; 0]);
    release(&mut s, at);
    assert_eq!(took(&s), ["src/app/main.py:4"]);
    assert_eq!(s.lines().last().unwrap().trim(), "src/app/main.py:4 복사했습니다");
    assert_ne!(s.buf[at].bg, theme::ON);
    // 커서가 서거나 고치는 중이 되지 않는다
    assert_eq!(s.caret, None);
    // 번호가 짧아도 칸의 왼쪽 끝부터 누를 수 있다
    pull(&mut s, &[(at.0 - 3, at.1)]);
    assert_eq!(took(&s), ["src/app/main.py:4"]);
    // 번호와 코드 사이를 누르면 전처럼 커서가 선다
    pull(&mut s, &[(at.0 + 1, at.1)]);
    assert_eq!(took(&s), [""; 0]);
    assert!(s.caret.is_some());
    // 고치는 중에도 복사하고 커서는 그대로다
    let caret = s.caret;
    pull(&mut s, &[(at.0, at.1 + 2)]);
    assert_eq!((took(&s), s.caret), (vec!["src/app/main.py:6".to_string()], caret));
}

#[test]
fn dragging_copies_the_range() {
    let (_r, mut s) = opened();
    let (a, b) = (no(&s, "v4 = 4"), no(&s, "v9 = 9"));
    press(&mut s, a);
    // 옆으로 벗어나도 줄만 본다
    drag(&mut s, (a.0 + 30, a.1 + 2));
    let lit: Vec<bool> = (0..8).map(|i| s.buf[(a.0, a.1 - 1 + i)].bg == theme::ON).collect();
    assert_eq!(lit, [false, true, true, true, false, false, false, false]);
    drag(&mut s, b);
    release(&mut s, b);
    assert_eq!(took(&s), ["src/app/main.py:4-9"]);
    s.sees("src/app/main.py:4-9 복사했습니다");
    // 거꾸로 끌어도 작은 번호가 앞이다
    pull(&mut s, &[b, a]);
    // 갔다가 돌아오면 한 줄이다
    pull(&mut s, &[a, b, a]);
    assert_eq!(took(&s), ["src/app/main.py:4-9", "src/app/main.py:4"]);
    // 끌면서 굴리면 화면보다 길게 고른다
    press(&mut s, a);
    s.wheel(false, 10, true);
    let last = s.first() + 3;
    let end = no(&s, &format!("v{last} = "));
    release(&mut s, end);
    assert_eq!(took(&s), [format!("src/app/main.py:4-{last}")]);
}

/// 코드가 없는 아래쪽까지 끌면 마지막 줄, 위로 벗어나면 보이는 첫 줄이다
#[test]
fn dragging_out_of_the_code_stops_at_its_end() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("src/app");
    s.click("util.py");
    let at = no(&s, "return x");
    let at = (s.at("def named", false).unwrap().0 - 4, at.1);
    pull(&mut s, &[at, (at.0, 30)]);
    pull(&mut s, &[at, (at.0, 0)]);
    assert_eq!(took(&s), ["src/app/util.py:2-5", "src/app/util.py:1-2"]);
}

/// 줄바꿈한 긴 줄은 어느 조각에서 놓아도 그 줄이다
#[test]
fn wrapped_lines_have_one_number() {
    let r = Repo::new();
    write(&r.root, "a.txt", &format!("one\n{}\nthree\n", "가나다라".repeat(60)));
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("a.txt");
    let at = no(&s, "one");
    pull(&mut s, &[at, (at.0, at.1 + 2)]);
    assert_eq!(took(&s), ["a.txt:1-2"]);
    // 번호가 없는 조각의 왼쪽은 번호가 아니다
    pull(&mut s, &[(at.0, at.1 + 2)]);
    assert_eq!(took(&s), [""; 0]);
}

/// 나란한 diff에서는 오른쪽, 위아래 diff에서는 바뀐 줄의 번호만 복사한다
#[test]
fn a_diff_copies_only_the_new_side() {
    for (w, split) in [(160, true), (100, false)] {
        let r = Repo::new();
        let lines = |skip: usize| -> String {
            (1..=60)
                .filter(|n| *n != skip)
                .map(|n| format!("v{n} = {}\n", if skip == 0 || n != 30 { n } else { 0 }))
                .collect()
        };
        write(&r.root, "a.py", &lines(0));
        commit(&r.root, "처음 a");
        // 28번째 줄을 지우고 30번째 줄을 바꿔, 새 코드에서는 29번이 된다
        write(&r.root, "a.py", &lines(28));
        let mut s = Screen::sized(&r.root, w, 40, false);
        s.menu("미커밋");
        s.click("a.py");
        let new = no(&s, "v30 = 0");
        pull(&mut s, &[new]);
        assert_eq!(took(&s), ["a.py:29"], "{}", s.text());
        let old = no(&s, "v30 = 30");
        pull(&mut s, &[old]);
        assert_eq!(took(&s), [""; 0], "지운 줄: {}", s.text());
        // 지운 줄을 지나 끌어도 새 코드의 번호다
        let (top, end) = if split {
            let half = |t: &str| {
                let y = s.at(t, false).unwrap().1;
                (new.0, y)
            };
            (half("v26 = 26"), half("v32 = 32"))
        } else {
            (no(&s, "v26 = 26"), no(&s, "v32 = 32"))
        };
        let gone = (top.0, no(&s, "v28 = 28").1);
        pull(&mut s, &[top, gone, end]);
        pull(&mut s, &[end, top]);
        assert_eq!(took(&s), ["a.py:26-31", "a.py:26-31"], "{}", s.text());
        // 그대로인 줄도 왼쪽은 이전 코드다
        if split {
            let left = no(&s, "v32 = 32");
            assert!(left.0 < new.0);
            pull(&mut s, &[left]);
            assert_eq!(took(&s), [""; 0]);
        }
        s.misses("저장 안 함");
        assert_eq!(s.caret, None);
    }
}

/// 지난 코드의 번호는 지금 파일의 줄이 아니다
#[test]
fn only_the_present_code_is_copied() {
    let r = Repo::new();
    git(&r.root, &["branch", "old"]);
    write(&r.root, "past.py", "one = 1\n");
    commit(&r.root, "지난 것");
    let mut s = Screen::open(&r.root);
    s.click("  old  ");
    s.click("README.md");
    let at = no(&s, "# shop");
    pull(&mut s, &[at]);
    for _ in 0..2 {
        s.key(KeyCode::Backspace, NONE);
    }
    s.click("커밋 그래프");
    s.click_right("지난 것");
    s.click("past.py");
    let at = no(&s, "one = 1");
    pull(&mut s, &[at]);
    assert_eq!(took(&s), [""; 0]);
}

/// 워크트리에서는 그 워크트리 기준, 서브모듈에서는 서브모듈의 경로까지 붙인다
#[test]
fn places_are_from_the_worktree() {
    let (r, sub) = (Repo::new(), Repo::new());
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    commit(&r.root, "서브모듈");
    r.tree("aa");
    let mut s = Screen::open(&r.root);
    s.click("  aa");
    s.click("README.md");
    let at = no(&s, "# shop");
    pull(&mut s, &[at]);
    s.menu("Git");
    s.click("▸ 서브모듈");
    s.click("libs/kit");
    s.click("README.md");
    let at = no(&s, "# shop");
    pull(&mut s, &[at]);
    assert_eq!(took(&s), ["README.md:1", "libs/kit/README.md:1"]);
}

/// 끄는 사이에 다른 파일이 열리면 복사하지 않는다
#[test]
fn another_file_forgets_the_drag() {
    let (_r, mut s) = opened();
    let at = no(&s, "v4 = 4");
    press(&mut s, at);
    s.mouse(MouseEventKind::Down(MouseButton::Middle), at, NONE);
    s.settle();
    s.misses("v4 = 4");
    release(&mut s, at);
    assert_eq!(took(&s), [""; 0]);
}

#[test]
fn a_failed_copy_says_why() {
    let (_r, mut s) = opened();
    s.app.copy = Arc::new(|_| Err("clip.exe 프로그램을 켜지 못했습니다".into()));
    let at = no(&s, "v4 = 4");
    pull(&mut s, &[at]);
    s.sees("복사하지 못했습니다: clip.exe 프로그램을 켜지 못했습니다");
    // 터미널에 맡기는 방법이면 보낼 글자를 모아 둔다
    s.app.copy = Arc::new(|t| Ok(Some(format!("<{t}>"))));
    pull(&mut s, &[at]);
    assert_eq!(s.app.print, "<src/app/main.py:4>");
}
