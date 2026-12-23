//! `N`과 `Shift+N`으로 바뀐 곳을 차례로 본다.

use crate::common::{NONE, Repo, Screen, commit, git, long, row, write};
use crossterm::event::{KeyCode, KeyModifiers};
use peektree::app::Tab;

const SHIFT: KeyModifiers = KeyModifiers::SHIFT;

fn next(s: &mut Screen) {
    s.key(KeyCode::Char('n'), NONE);
}

fn prev(s: &mut Screen) {
    s.key(KeyCode::Char('N'), SHIFT);
}

/// `n`번 줄마다 고친 200줄
fn edited(at: &[usize]) -> String {
    at.iter().fold(long(200), |s, n| s.replace(&format!("v{n} = {n}\n"), &format!("v{n} = 0\n")))
}

/// 지금 있는 변경에 붙는 표시가 있는 줄의 코드
#[track_caller]
fn mark(s: &Screen) -> String {
    let l: Vec<String> = s.code().into_iter().skip(1).filter(|l| l.contains('❯')).collect();
    assert_eq!(l.len(), 1, "{}", s.text());
    let right = l[0].chars().skip(l[0].chars().count() / 2).collect::<String>();
    right.split_once('+').map_or_else(String::new, |x| x.1.trim().into())
}

fn title(s: &Screen) -> String {
    s.code()[0].clone()
}

/// 파일 셋을 고친 저장소. `b.py`에는 변경이 셋, 나머지에는 하나씩 있다
fn three() -> (Repo, Screen) {
    let r = Repo::new();
    for n in ["a.py", "b.py", "z/c.py"] {
        write(&r.root, n, &long(200));
    }
    commit(&r.root, "긴 파일");
    write(&r.root, "a.py", &edited(&[50]));
    write(&r.root, "b.py", &edited(&[20, 100, 180]));
    write(&r.root, "z/c.py", &edited(&[7]));
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 3);
    (r, s)
}

#[test]
fn n_walks_the_changes_and_goes_on_to_the_next_file() {
    let (_r, mut s) = three();
    // 폴더가 파일보다 먼저라 z/c.py, a.py, b.py 순서다
    s.click("c.py");
    assert!(!s.code()[1..].join("").contains('❯'), "누르기 전에는 표시가 없다\n{}", s.text());
    let seen = s.text();
    prev(&mut s);
    assert_eq!(s.text(), seen, "맨 처음에서는 그대로 있는다");
    let walk = [("a.py", "v50 = 0"), ("b.py", "v20 = 0"), ("b.py", "v100 = 0"), ("b.py", "v180 = 0")];
    for (file, line) in walk {
        next(&mut s);
        assert!(title(&s).contains(file), "{}", s.text());
        assert_eq!(mark(&s), line);
        assert!(row(&s, "❯").contains(file), "목록도 따라간다\n{}", s.text());
    }
    let seen = s.text();
    next(&mut s);
    assert_eq!(s.text(), seen, "맨 끝에서는 그대로 있는다");
    for (file, line) in walk.iter().rev().skip(1) {
        prev(&mut s);
        assert!(title(&s).contains(file), "{}", s.text());
        assert_eq!(mark(&s), *line);
    }
    prev(&mut s);
    assert!(title(&s).contains("c.py"));
    assert_eq!(mark(&s), "v7 = 0", "앞 파일의 마지막 변경이다");
}

/// 화면에 다 들어오지 않는 변경은 앞의 세 줄과 함께 맨 위로 온다
#[test]
fn a_far_change_comes_to_the_top() {
    let r = Repo::new();
    write(&r.root, "a.py", &long(200));
    commit(&r.root, "긴 파일");
    let at: Vec<usize> = (1..=19).map(|i| i * 10).collect();
    write(&r.root, "a.py", &edited(&at));
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("a.py");
    next(&mut s);
    assert_eq!(mark(&s), "v20 = 0");
    assert!(s.lines()[1].contains("바뀌지 않은 3줄") && s.code()[5].contains("v20 = 0"), "{}", s.text());
    // 표시가 화면에 있으면 거기서, 벗어나면 보이는 곳에서 이어 간다
    s.wheel(false, 1, true);
    next(&mut s);
    assert_eq!(mark(&s), "v30 = 0");
    s.wheel(false, 14, true);
    assert!(!s.code()[1..].join("").contains('❯'));
    // 맨 위에 걸친 변경은 보고 있는 것이라 그 앞뒤로 간다
    assert!(s.code()[3].contains("v80 = 0"), "{}", s.text());
    let seen = s.app.view.as_ref().unwrap().top;
    next(&mut s);
    assert_eq!(mark(&s), "v90 = 0");
    s.wheel(false, 14, true);
    s.app.seek(seen as u64);
    prev(&mut s);
    assert_eq!(mark(&s), "v80 = 0");
    s.wheel(false, 14, true);
    s.key(KeyCode::Home, NONE);
    let seen = s.text();
    prev(&mut s);
    assert_eq!(s.text(), seen, "처음보다 앞은 없다");
    // 한글 자판의 같은 자리도 듣는다
    s.key(KeyCode::Char('ㅜ'), NONE);
    assert_eq!(mark(&s), "v20 = 0");
    s.key(KeyCode::Char('ㅜ'), SHIFT);
    assert_eq!(mark(&s), "v10 = 0");
}

/// 지운 줄뿐인 변경과, 넓지 않아 위아래로 놓인 diff에서도 선다
#[test]
fn removed_lines_are_changes_too() {
    for wide in [160, 110] {
        let r = Repo::new();
        write(&r.root, "a.py", &long(200));
        commit(&r.root, "긴 파일");
        write(&r.root, "a.py", &long(200).replace("v30 = 30\nv31 = 31\n", "").replace("v90 = 90\n", "v90 = 0\n"));
        let mut s = Screen::sized(&r.root, wide, 40, false);
        s.menu_of("미커밋", 1);
        s.click("a.py");
        let at = |s: &Screen| s.code()[1..].iter().find(|l| l.contains('❯')).cloned().unwrap_or_default();
        next(&mut s);
        assert!(at(&s).contains("v90"), "{}", s.text());
        prev(&mut s);
        assert!(at(&s).contains("v30 = 30"), "{}", s.text());
    }
}

/// 뒤로 가면 읽던 자리, 표시, 왼쪽 목록까지 떠날 때와 같다
#[test]
fn back_from_the_next_file_returns_everything() {
    let r = Repo::new();
    for i in 0..60 {
        write(&r.root, &format!("many/f{i:02}.py"), &long(200));
    }
    write(&r.root, "zed/z.py", &long(200));
    commit(&r.root, "많은 파일");
    let all: Vec<usize> = (1..=20).map(|i| i * 10).collect();
    for i in 0..60 {
        write(&r.root, &format!("many/f{i:02}.py"), &edited(&all));
    }
    write(&r.root, "zed/z.py", &edited(&[9]));
    let mut s = Screen::open(&r.root);
    for (tab, name) in [(Tab::Changes, "미커밋"), (Tab::All, "diff")] {
        s.menu(name);
        s.wheel(true, 30, true);
        if s.at("▾ 📂 zed", true).is_some() {
            s.click("▾ 📂 zed");
        }
        s.click("f50.py");
        s.key(KeyCode::End, NONE);
        for _ in 0..3 {
            next(&mut s);
        }
        s.click("f51.py");
        s.key(KeyCode::Backspace, NONE);
        let depth = s.app.depth();
        let mut seen = vec![];
        while !title(&s).contains("z.py") {
            let (now, was) = (s.text(), title(&s));
            next(&mut s);
            if title(&s) != was {
                seen.push(now);
            }
        }
        // 접힌 폴더에 있는 파일이면 폴더를 펼쳐 어느 파일인지 보인다
        assert!(s.list().iter().any(|l| l.starts_with('❯') && l.contains("z.py")), "{}", s.text());
        assert_eq!((seen.len(), s.app.depth(), s.app.tab), (10, depth + 10, tab));
        while let Some(want) = seen.pop() {
            s.key(KeyCode::Backspace, NONE);
            assert_eq!(s.text(), want);
        }
        s.key(KeyCode::Home, NONE);
        s.menu("Git");
    }
}

/// 전체 diff와 커밋 하나의 diff에서도 그 목록 안에서 넘어간다
#[test]
fn each_list_is_walked_by_itself() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "one.py", "a = 1\n");
    write(&r.root, "two.py", "a = 1\n");
    commit(&r.root, "첫 작업");
    write(&r.root, "own.py", "a = 1\n");
    let mut s = Screen::open(&r.root);
    let walk = |s: &mut Screen, files: &[&str]| {
        for f in files {
            assert!(title(s).contains(f), "{f}\n{}", s.text());
            next(s);
        }
        assert!(title(s).contains(files.last().unwrap()));
    };
    s.menu("diff");
    s.click("one.py");
    walk(&mut s, &["one.py", "own.py", "two.py"]);
    s.menu("커밋");
    s.click("첫 작업");
    s.click("one.py");
    walk(&mut s, &["one.py", "two.py"]);
    // 목록에 없는 메뉴를 보고 있으면 그 메뉴는 그대로 둔다
    s.menu("Git");
    let list = s.list();
    prev(&mut s);
    assert!(title(&s).contains("one.py"));
    assert_eq!(s.list(), list);
}

/// 내용을 보여 줄 수 없는 파일도 건너뛰지 않고, 읽는 중이면 기다린다
#[test]
fn files_without_lines_are_stops_too() {
    let r = Repo::new();
    write(&r.root, "a.py", "a = 1\n");
    std::fs::write(r.root.join("b.bin"), [0, 1, 2]).unwrap();
    write(&r.root, "c.py", "c = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 3);
    s.click("a.py");
    next(&mut s);
    s.sees("글자 파일이 아니라서");
    next(&mut s);
    assert!(title(&s).contains("c.py"));
    prev(&mut s);
    s.sees("글자 파일이 아니라서");
    // 다 읽기 전에 두 번 누르면 하나만 넘어간다
    prev(&mut s);
    let key = |s: &mut Screen| {
        s.ui.event(&mut s.app, crossterm::event::Event::Key(KeyCode::Char('n').into()));
    };
    key(&mut s);
    key(&mut s);
    s.settle();
    assert!(title(&s).contains("b.bin"), "{}", s.text());
    // 보던 변경이 없어졌으면 그 자리의 다음 파일이다
    std::fs::remove_file(r.root.join("b.bin")).unwrap();
    s.app.dirty(peektree::watch::Dirty::Tree(r.root.clone()));
    s.settle();
    s.sees("이 파일에는 이제 커밋하지 않은 변경이 없습니다.");
    next(&mut s);
    assert!(title(&s).contains("c.py"));
}

/// 에이전트가 고쳐도 있던 변경에서 이어 간다
#[test]
fn the_place_follows_edits() {
    let (r, mut s) = three();
    s.click("b.py");
    next(&mut s);
    assert_eq!(mark(&s), "v100 = 0");
    write(&r.root, "b.py", &format!("new = 1\nnew = 2\n{}", edited(&[20, 100, 180])));
    s.app.dirty(peektree::watch::Dirty::Tree(r.root.clone()));
    s.settle();
    s.sees("new = 2");
    assert_eq!(mark(&s), "v100 = 0");
    next(&mut s);
    assert_eq!(mark(&s), "v180 = 0");
}

/// 파일 하나를 읽을 때는 아무 일도 하지 않고, 고치는 동안에는 글자다
#[test]
fn n_is_only_for_diffs() {
    let (_r, mut s) = three();
    let seen = s.text();
    next(&mut s);
    assert_eq!(s.text(), seen, "연 파일이 없다");
    s.menu("파일");
    s.click("README.md");
    let seen = s.text();
    next(&mut s);
    prev(&mut s);
    assert_eq!(s.text(), seen);
    s.misses("n 다음 변경");
    s.menu("미커밋");
    s.click("b.py");
    s.sees("n 다음 변경");
    s.click_right("v20 = 0");
    next(&mut s);
    prev(&mut s);
    s.sees("nNv20 = 0");
    s.sees("저장 안 함");
}
