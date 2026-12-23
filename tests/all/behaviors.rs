//! 사용자가 정한 동작을 화면에서 확인한다. 번호는 동작 목록의 번호다.

use crate::common::{NONE, Repo, Screen, commit, git, index, long, need_ty, row, until, write};
use crossterm::event::{KeyCode, KeyModifiers};
use peektree::app::Tab;
use peektree::theme;

#[test]
fn b01_02_03_worktrees_are_all_listed_by_last_edit() {
    let r = Repo::new();
    for i in 0..60 {
        r.tree(&format!("t{i:02}"));
    }
    let late = r.root.join("wt/t33");
    write(&late, "src/app/new.py", "x = 1\n");
    write(&late, "src/app/util.py", "y = 1\n");
    write(&late, "docs/b.md", "b\n");
    let mut s = Screen::sized(&r.root, 160, 100, false);
    assert_eq!(s.size("워크트리"), Some(61), "{}", s.text());
    for i in 0..60 {
        s.sees(&format!("t{i:02}"));
    }
    // 메인 폴더가 맨 위, 방금 고친 워크트리가 바로 아래
    let main = index(&s, "▾ 워크트리") + 1;
    assert_eq!(left(&s, main), "shop");
    assert_eq!(index(&s, "t33"), main + 1);
    // 이름과, 커밋하지 않은 변경이 있다는 점만 보여 준다
    assert_eq!(left(&s, main + 1), "t33 •");
    assert_eq!(left(&s, index(&s, "● main")), "● main");
    // 목록을 내려도 메인 폴더는 위에 남는다
    s.buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 160, 40));
    s.wheel(true, 100, true);
    assert_eq!(left(&s, 1), "shop");
}

/// 왼쪽 목록의 한 줄
fn left(s: &Screen, y: usize) -> String {
    s.list()[y - 1].trim_matches([' ', '❯']).into()
}

#[test]
fn b02_edits_within_the_same_second_keep_their_order() {
    let r = Repo::new();
    let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for (name, ms) in [("aa", 100), ("bb", 900), ("cc", 500)] {
        let p = r.tree(name).join("new.py");
        std::fs::write(&p, "x = 1\n").unwrap();
        let f = std::fs::File::options().write(true).open(&p).unwrap();
        f.set_modified(base + std::time::Duration::from_millis(ms)).unwrap();
    }
    let s = Screen::open(&r.root);
    let at = ["  bb", "  cc", "  aa"].map(|n| index(&s, n));
    assert!(at.is_sorted(), "{at:?}");
}

#[test]
fn b04_uncommitted_changes_show_their_kind_and_new_files() {
    let r = Repo::new();
    let t = r.tree("a");
    write(&t, "src/app/util.py", "def named(x):\n    return x + 1\n\n\nLIMIT = 3\n");
    write(&t, "src/app/fresh.py", "one = 1\ntwo = 2\n");
    std::fs::remove_file(t.join("README.md")).unwrap();
    git(&t, &["mv", "docs/a.md", "docs/c.md"]);
    let mut s = Screen::open(&t);
    s.menu_of("미커밋", 4);
    for (name, want, color) in [
        // 고친 것과 더한 것은 이름의 색이 알리므로 글자를 붙이지 않는다
        ("util.py", "util.py +1 -1", theme::MODIFIED),
        ("fresh.py", "fresh.py +2", theme::ADDED),
        ("README.md", "README.md D -1", theme::DELETED),
        ("c.md", "c.md R", theme::MODIFIED),
    ] {
        let l = row(&s, name);
        let l = l.split("왼쪽에서").next().unwrap().trim_end();
        let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(l.ends_with(want), "{l}");
        assert_eq!(s.color(name, true).0, color);
    }
    s.click("fresh.py");
    s.sees("추가 +2");
    assert_eq!(s.color("one", false).1, theme::ADD_BG);
    assert_eq!(s.color("two", false).1, theme::ADD_BG);
    s.click("c.md");
    s.sees("이전 이름 docs/a.md");
    s.sees("이름만 바뀌고 내용은 같습니다.");
}

#[test]
fn b05_commits_since_the_base_open_one_by_one() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "src/one.py", "a = 1\n");
    commit(&r.root, "첫 작업");
    write(&r.root, "src/two.py", "b = 2\n");
    commit(&r.root, "둘째 작업");
    write(&r.root, "src/three.py", "c = 3\n");
    let mut s = Screen::open(&r.root);
    assert_eq!(s.count("미커밋"), Some(1), "{}", s.text());
    s.menu_of("커밋", 2);
    assert!(index(&s, "둘째 작업") < index(&s, "첫 작업"));
    s.misses("처음");
    s.click("첫 작업");
    s.sees("one.py");
    s.misses("two.py");
    s.click("one.py");
    s.sees("a = 1");
    s.click("둘째 작업");
    assert!(s.at("one.py", true).is_none());
    s.click("two.py");
    s.sees("b = 2");
}

#[test]
fn b06_23_changes_sit_side_by_side_with_syntax_colors() {
    let r = Repo::new();
    let old = long(30);
    write(&r.root, "src/x.py", &old);
    commit(&r.root, "x");
    let wide = "z".repeat(150);
    write(&r.root, "src/x.py", &old.replace("v15 = 15\n", &format!("def v15():\n    return \"{wide}\"\n")));
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("x.py");
    s.sees("바뀌지 않은 11줄");
    // 이전 15번 줄과 바뀐 15번 줄이 같은 높이에 있다
    let l = row(&s, "v15 = 15");
    assert!(l.contains("def v15():"), "{l}");
    assert_eq!(s.color("v15 = 15", false).1, theme::DEL_BG);
    assert_eq!(s.color("def", false), (theme::tok(peektree::text::Tok::Keyword).fg.unwrap(), theme::ADD_BG));
    // 긴 줄은 끝까지 보인다
    assert_eq!(s.text().matches('z').count(), 150);
    // 좁으면 위아래로 놓는다
    s.buf = ratatui::buffer::Buffer::empty(ratatui::layout::Rect::new(0, 0, 110, 40));
    s.settle();
    assert!(index(&s, "v15 = 15") < index(&s, "def v15():"));
    assert_eq!(s.text().matches('z').count(), 150);
    assert_eq!(s.text().matches("v14 = 14").count(), 1, "같은 줄은 한 번만 보인다");
}

/// 커밋하지 않은 변경이 있는 워크트리는 이름 옆의 점으로 안다
#[test]
fn a_dot_marks_worktrees_with_changes() {
    let r = Repo::new();
    let (a, _b) = (r.tree("aa"), r.tree("bb"));
    write(&a, "new.py", "x = 1\n");
    let mut s = Screen::open(&r.root);
    let rows = |s: &Screen| {
        let all: Vec<String> = s.list().iter().map(|l| l.trim_matches([' ', '❯']).to_string()).collect();
        ["shop", "aa", "bb"].map(|n| all.iter().find(|l| l.starts_with(n)).unwrap().clone())
    };
    assert_eq!(rows(&s), ["shop", "aa •", "bb"], "{}", s.text());
    assert_eq!(s.color("•", true).0, theme::MODIFIED);
    // 이름이 길어 줄어도 점은 남는다
    let long = r.tree(&"long-name-".repeat(5));
    write(&long, "new.py", "x = 1\n");
    let s2 = Screen::open(&r.root);
    assert!(
        s2.list().iter().any(|l| l.contains("long-name-") && l.contains("…") && l.ends_with(" •")),
        "{}",
        s2.text()
    );
    // 고치거나 커밋하면 따라 바뀐다
    write(&r.root, "README.md", "# 고침\n");
    commit(&a, "에이전트의 커밋");
    for p in [&r.root, &a] {
        s.app.dirty(peektree::watch::Dirty::Tree(p.clone()));
    }
    s.settle();
    assert_eq!(rows(&s), ["shop •", "aa", "bb"], "{}", s.text());
}

/// 접힌 줄은 바로 아래 코드가 든 함수를 알려 준다
#[test]
fn a_fold_tells_the_function_below_it() {
    let r = Repo::new();
    let body = |name: &str| (0..12).map(|i| format!("        {name}{i} = {i}\n")).collect::<String>();
    let src = format!(
        "class Shop(Base):\n    def open(self, a):\n{}\n    def shut(self):\n{}\nend = 1\n",
        body("o"),
        body("s")
    );
    write(&r.root, "a.py", &src);
    commit(&r.root, "전");
    write(
        &r.root,
        "a.py",
        &src.replace("o9 = 9", "o9 = 0").replace("s1 = 1\n", "s1 = 0\n").replace("end = 1", "end = 0"),
    );
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("a.py");
    let lines = s.lines();
    let folds: Vec<&str> = lines.iter().filter_map(|l| Some(l[l.find("바뀌지 않은")?..].trim())).collect();
    assert_eq!(folds, ["바뀌지 않은 8줄 · def open(self, a)", "바뀌지 않은 5줄 · def shut(self)"], "{}", s.text());
}

/// 바뀐 줄에서는 달라진 글자에만 진한 바탕을 깐다
#[test]
fn only_the_changed_letters_stand_out() {
    let r = Repo::new();
    write(&r.root, "a.py", "def when(a, b):\n    x = one(a) + two(b)\n    gone = 1\n");
    commit(&r.root, "전");
    write(&r.root, "a.py", "def when_changed(a, b):\n    x = ten(a) + two(c)\n    print(\"all new\", b)\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("a.py");
    let look = |s: &Screen| -> Vec<String> {
        let mut out = vec![];
        for bg in [theme::DEL_HOT, theme::ADD_HOT] {
            for y in 1..s.buf.area.height - 1 {
                let hot = (0..s.buf.area.width).map(|x| &s.buf[(x, y)]);
                let t: String = hot.map(|c| if c.bg == bg { c.symbol() } else { " " }).collect();
                out.extend(t.split_whitespace().map(String::from));
            }
        }
        out
    };
    // 거의 다 다른 셋째 줄은 줄 전체의 색만으로 알린다
    let want = ["when", "one", "b", "when_changed", "ten", "c"];
    assert_eq!(look(&s), want, "{}", s.text());
    assert_eq!(s.color("(a, b)", false).1, theme::DEL_BG);
    assert_eq!(s.color("print", false).1, theme::ADD_BG);
    // 위아래로 놓여도 같다
    s.buf.resize(ratatui::layout::Rect::new(0, 0, 110, 40));
    s.settle();
    assert_eq!(look(&s), want, "{}", s.text());
}

#[test]
fn b07_21_files_open_first_and_unchanged_files_can_be_read() {
    let r = Repo::new();
    r.tree("a");
    git(&r.root, &["branch", "old"]);
    write(&r.root, "src/app/later.py", "later = 1\n");
    commit(&r.root, "나중");
    let mut s = Screen::open(&r.root);
    s.click("  a  ");
    assert_eq!(s.app.tab, Tab::Files);
    assert_eq!(s.head(), "a", "{}", s.text());
    s.click("▸ 📁 src/app");
    s.click("util.py");
    s.sees("def named(x):");
    s.misses("later.py");
    // 폴더에 꺼내지 않은 브랜치
    s.menu("Git");
    s.click("old");
    assert_eq!(s.app.tab, Tab::Files);
    s.misses("미커밋");
    s.click("main.py");
    s.sees("return named(a)");
    s.misses("later.py");
    s.jump("named(a)");
    s.sees("브랜치의 코드에서는 정의로 이동하지 않습니다");
}

#[test]
fn b08_files_are_found_by_part_of_their_name_changed_first() {
    let r = Repo::new();
    let t = r.tree("a");
    write(&t, "src/deep/zz_util_more.py", "z = 1\n");
    let mut s = Screen::open(&t);
    s.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
    s.sees("zz_util_more.py");
    s.typed("util");
    assert!(index(&s, "zz_util_more.py  src/deep") < index(&s, "util.py  src/app"));
    s.sees("6개 중 2개");
    s.typed("zzz");
    s.sees("그런 이름의 파일이 없습니다.");
    for _ in 0..3 {
        s.key(KeyCode::Backspace, NONE);
    }
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Enter, NONE);
    s.sees("LIMIT = 3");
    assert_eq!(s.app.tab, Tab::Files);
    s.sees("❯");
    s.key(KeyCode::Char('p'), KeyModifiers::SUPER);
    s.typed("ZZ_");
    s.key(KeyCode::Enter, NONE);
    assert_eq!(s.app.tab, Tab::Changes);
    s.sees("z = 1");
}

#[test]
fn b09_edits_appear_and_the_reading_place_stays() {
    let r = Repo::new();
    let t = r.tree("a");
    write(&t, "src/long.py", &long(200));
    let mut s = Screen::sized(&t, 160, 40, true);
    s.menu("파일");
    s.click("▸ 📁 src");
    s.click("long.py");
    s.wheel(false, 30, true);
    let top = s.lines()[1].clone();
    assert!(top.contains("v91 = 91"), "{top}");
    // 읽던 줄 위에 줄이 더해져도 같은 줄이 같은 높이에 있다
    write(&t, "src/long.py", &format!("new = 0\n{}", long(200)));
    until(&mut s, "고친 파일", |s| s.lines()[1].contains("  92   v91 = 91"));
    write(&t, "src/added.py", "q = 1\n");
    until(&mut s, "새 파일", |s| s.text().contains("added.py") && s.count("미커밋") == Some(2));
    // 새 워크트리와 새 커밋
    s.menu("Git");
    r.tree("born");
    until(&mut s, "새 워크트리", |s| s.text().contains("born") && s.size("워크트리") == Some(3));
    commit(&t, "에이전트의 커밋");
    until(&mut s, "커밋", |s| s.count("미커밋") == Some(0) && s.count("커밋") == Some(1));
    git(&r.root, &["worktree", "remove", "wt/born"]);
    until(&mut s, "지운 워크트리", |s| s.size("워크트리") == Some(2));
}

#[test]
fn b10_24_names_lead_to_definitions_and_uses_and_back() {
    need_ty();
    let r = Repo::new();
    write(&r.root, "pyproject.toml", "[project]\nname = \"app\"\nversion = \"0\"\nrequires-python = \">=3.11\"\n");
    write(&r.root, "src/app/__init__.py", "");
    write(&r.root, "src/app/user.py", &format!("from app.util import named\n{}print(named(1))\n", long(80)));
    commit(&r.root, "x");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("▸ 📁 src/app");
    s.click("user.py");
    s.wheel(false, 100, true);
    let before = s.lines()[3..].join("\n");
    s.jump("named(1)");
    s.sees("util.py  1번 줄");
    assert_eq!(s.color("def named", false).1, theme::HIT_BG);
    // 정의에서 누르면 사용하는 곳이 파일별로 나온다
    s.jump("named(x)");
    s.sees("named 사용 4곳, 파일 2개");
    // 뒤로는 먼저 이 창을 닫고, 다시 열 수 있다
    s.key(KeyCode::Backspace, NONE);
    s.misses("named 사용 4곳");
    s.sees("util.py  1번 줄");
    s.jump("named(x)");
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Enter, NONE);
    s.sees("main.py  5번 줄");
    s.click_right("← 뒤로");
    s.sees("util.py  1번 줄");
    // macOS 터미널은 Option+←를 Alt+B로 보낸다
    s.key(KeyCode::Char('b'), KeyModifiers::ALT);
    assert_eq!(s.lines()[3..].join("\n"), before, "읽던 줄로 돌아온다");
    // 끝의 LIMIT은 쓰는 곳이 없다
    s.click("util.py");
    s.jump("LIMIT");
    s.sees("LIMIT를 사용하는 곳이 없습니다");
}

#[test]
fn b11_13_packages_come_from_the_main_folder_and_missing_names_are_told() {
    need_ty();
    let r = Repo::new();
    let v = if cfg!(windows) { ".venv/Lib/site-packages" } else { ".venv/lib/python3.11/site-packages" };
    write(&r.root, ".venv/pyvenv.cfg", "home = /usr/bin\nversion_info = 3.11.0\n");
    write(&r.root, ".venv/bin/python", "");
    write(&r.root, &format!("{v}/kit/__init__.py"), "def tool():\n    return 1\n");
    write(&r.root, "src/app/ext.py", "from kit import tool\nfrom nowhere import Lost\n\ntool()\nLost()\n");
    commit(&r.root, "x");
    let t = r.tree("a");
    let mut s = Screen::open(&t);
    s.menu("파일");
    s.click("▸ 📁 src/app");
    s.click("ext.py");
    s.jump("tool()");
    s.sees("kit › __init__.py");
    s.sees("메인 폴더의 가상환경에 설치된 외부 패키지");
    s.sees("return 1");
    s.key(KeyCode::Backspace, NONE);
    s.jump("Lost()");
    s.sees("Lost의 정의를 찾지 못했습니다");
}

#[test]
fn b12_removed_lines_and_past_commits_do_not_jump() {
    let r = Repo::new();
    write(&r.root, "src/app/main.py", "from app.util import named\n\n\ndef go(a):\n    return other(a)\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("main.py");
    let seen = s.text();
    s.jump("named(a)");
    assert_eq!(s.text(), seen);
    s.key(KeyCode::Char('1'), NONE);
    s.click("▾ 브랜치");
    s.click("커밋 그래프");
    s.click_right("처음");
    assert!(s.head().starts_with("커밋 "), "{}", s.text());
    s.click("main.py");
    let seen = s.text();
    s.jump("named");
    assert_eq!(s.text(), seen);
}

#[test]
fn b14_15_refs_show_counts_distance_and_folder() {
    let r = Repo::new();
    git(&r.root, &["tag", "v1"]);
    let sub = Repo::new();
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    commit(&r.root, "서브모듈");
    git(&r.root, &["branch", "feat/two"]);
    for n in ["agent-1", "agent-2"] {
        git(&r.root, &["worktree", "add", "-q", "-b", &format!("worktree-{n}"), &format!("wt/{n}")]);
    }
    git(&r.root, &["switch", "-qc", "feat/one"]);
    commit(&r.root, "하나");
    commit(&r.root, "둘");
    let hash = git(&r.root, &["rev-parse", "main"]);
    git(&r.root, &["update-ref", "refs/remotes/origin/main", &hash]);
    git(&r.root, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
    let mut s = Screen::open(&r.root);
    assert_eq!(s.size("브랜치"), Some(5), "{}", s.text());
    assert_eq!(s.size("원격"), Some(1), "{}", s.text());
    assert_eq!(s.size("태그"), Some(1), "{}", s.text());
    assert_eq!(s.size("서브모듈"), Some(1), "{}", s.text());
    assert_eq!(s.size("워크트리용 브랜치"), Some(2), "{}", s.text());
    s.misses("worktree-agent-1");
    s.click("▸ feat");
    let l = row(&s, "one");
    assert!(l.contains("●") && l.contains("2↑") && !l.contains("하나") && !l.contains("둘"), "{l}");
    s.click("▸ 워크트리용");
    s.sees("worktree-agent-1");
    s.click("▸ 태그");
    s.click("v1");
    assert_eq!(s.head(), "v1", "{}", s.text());
    s.sees("파일");
    s.menu("Git");
    s.click("▸ 서브모듈");
    s.click("libs/kit");
    assert_eq!(s.head(), "libs/kit", "{}", s.text());
    assert_eq!(s.count("미커밋"), Some(0), "{}", s.text());
    s.click("README.md");
    s.sees("# shop");
    // 고르기만 하고 브랜치를 바꾸지 않는다
    s.menu("Git");
    s.click("  two");
    s.menu("커밋");
    s.sees("main 이후의 커밋이 없습니다.");
    assert_eq!(git(&r.root, &["branch", "--show-current"]), "feat/one");
}

#[test]
fn b16_stash_shows_its_changes_with_new_files() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 고침\n");
    write(&r.root, "note.py", "n = 1\n");
    git(&r.root, &["stash", "push", "-qu", "-m", "나중에 볼 것"]);
    let mut s = Screen::open(&r.root);
    s.click("▸ stash");
    assert!(row(&s, "나중에 볼 것").contains("2개"));
    s.click("나중에 볼 것");
    assert_eq!(s.count("변경"), Some(2), "{}", s.text());
    assert_eq!(s.app.tabs(), [Tab::Git, Tab::Changes]);
    s.sees("n = 1");
    s.click("README.md");
    s.sees("# 고침");
    assert_eq!(git(&r.root, &["stash", "list"]).lines().count(), 1);
}

#[test]
fn b17_18_graph_hangs_worktrees_and_folds_long_runs() {
    let r = Repo::new();
    for i in 0..5 {
        r.tree(&format!("t{i}"));
    }
    for i in 0..6 {
        commit(&r.root, &format!("이어지는 {i}"));
    }
    let mut s = Screen::open(&r.root);
    s.click("▾ 워크트리");
    s.click("커밋 그래프");
    s.sees("╭─");
    s.sees("워크트리 2개 더 보기");
    s.click_right("워크트리 2개 더 보기");
    s.sees("워크트리 접기");
    for i in 0..5 {
        s.sees(&format!("t{i}"));
    }
    s.sees("커밋 5개 펼치기");
    s.misses("이어지는 3");
    s.click_right("커밋 5개 펼치기");
    s.click_right("이어지는 3");
    assert!(s.head().starts_with("커밋 "), "{}", s.text());
    s.sees("바뀐 파일이 없습니다.");
}

/// 그래프는 왼쪽 목록이 아니라 코드 칸에 넓게 열리고, 뒤로 가면 보던 자리로 돌아온다
#[test]
fn the_graph_opens_wide_in_place_of_the_code() {
    let r = Repo::new();
    write(&r.root, "a.py", &long(100));
    let title = "왼쪽 목록에는 다 들어가지 않지만 넓은 곳에서는 끝까지 보이는 제목";
    commit(&r.root, title);
    for i in 0..60 {
        commit(&r.root, &format!("c{i:02}"));
        git(&r.root, &["branch", &format!("b{i:02}")]);
    }
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("a.py");
    s.wheel(false, 5, true);
    let code = s.text();
    s.menu("Git");
    s.click("▾ 브랜치");
    let list = s.list();
    s.click("커밋 그래프");
    assert!(s.lines()[0].ends_with("커밋 그래프"), "{}", s.text());
    let same = |l: &[String]| l.iter().map(|l| l.replace('❯', " ").trim_end().to_string()).collect::<Vec<_>>();
    assert_eq!(same(&s.list()), same(&list), "왼쪽 목록은 그대로다");
    s.sees("c59");
    s.misses("v1 = 1");
    // 다시 눌러도 자리를 하나 더 기억하지 않는다
    let n = s.app.depth();
    s.click("커밋 그래프");
    assert_eq!(s.app.depth(), n);
    // 휠, 막대, 키로 넘긴다. 끝을 지나치지 않는다
    s.wheel(false, 300, true);
    s.sees(title);
    s.wheel(false, 1, false);
    s.misses("처음");
    s.key(KeyCode::Home, NONE);
    s.sees("c59");
    s.left_click((159, 38));
    s.sees("처음");
    s.key(KeyCode::Char(' '), NONE);
    let graph = s.text();
    s.click_right(title);
    assert!(s.head().starts_with("커밋 "), "{}", s.text());
    s.sees("v1 = 1");
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.text(), graph);
    s.key(KeyCode::Backspace, NONE);
    s.menu("파일");
    assert_eq!(s.text(), code);
}

/// 그래프에서도 화살표와 Enter로 고르고, ←와 →로 왼쪽 목록과 오간다
#[test]
fn the_graph_listens_to_the_arrow_keys() {
    let r = Repo::new();
    for i in 0..60 {
        commit(&r.root, &format!("c{i:02}"));
    }
    git(&r.root, &["branch", "old", "HEAD~5"]);
    let mut s = Screen::open(&r.root);
    s.key(KeyCode::Up, NONE);
    s.key(KeyCode::Up, NONE);
    assert!(s.picked().contains("커밋 그래프"), "{}", s.text());
    s.key(KeyCode::Enter, NONE);
    let on = |s: &Screen| {
        let g = s.app.graph.as_ref().unwrap();
        let l = s.code()[g.pick.expect("고른 줄이 없음") - g.top + 1].clone();
        assert!(l.starts_with('❯'), "{l}\n{}", s.text());
        l
    };
    // 맨 위는 메인 폴더, 그 아래가 마지막 커밋이다
    for want in ["메 인", "c59", "커 밋"] {
        s.key(KeyCode::Down, NONE);
        assert!(on(&s).contains(want), "{want}\n{}", s.text());
    }
    s.misses("c57");
    s.key(KeyCode::Right, NONE);
    s.sees("c57");
    s.key(KeyCode::Left, NONE);
    s.misses("c57");
    s.key(KeyCode::Up, NONE);
    // 접을 것이 없으면 왼쪽 목록으로 가고, 거기서 →로 돌아온다
    s.key(KeyCode::Left, NONE);
    assert!(s.picked().contains("커밋 그래프"), "{}", s.text());
    s.key(KeyCode::Down, NONE);
    assert!(s.picked().contains("워크트리"));
    s.key(KeyCode::Up, NONE);
    s.key(KeyCode::Right, NONE);
    assert!(on(&s).contains("c59"), "{}", s.text());
    // 화면 밖으로 가면 따라 내려간다
    s.buf.resize(ratatui::layout::Rect::new(0, 0, 160, 10));
    s.settle();
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Right, NONE);
    for _ in 0..4 {
        s.key(KeyCode::Down, NONE);
    }
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Down, NONE);
    s.key(KeyCode::Down, NONE);
    assert!(!on(&s).is_empty(), "{}", s.text());
    let seen = s.text();
    s.key(KeyCode::Enter, NONE);
    assert!(s.head().starts_with("커밋 "), "{}", s.text());
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.text(), seen);
    // 다른 메뉴에서는 화살표가 그 메뉴의 목록을 고른다
    s.key(KeyCode::Char('2'), NONE);
    s.key(KeyCode::Down, NONE);
    assert!(!s.picked().is_empty() && s.app.cursor.is_some());
}

#[test]
fn b19_changed_files_fold_by_folder() {
    let r = Repo::new();
    write(&r.root, "docs/guide/x/one.md", "1\n");
    write(&r.root, "docs/guide/x/two.md", "2\n");
    write(&r.root, "src/app/three.py", "3\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 3);
    // 폴더 옆에 파일 수를 놓지 않는다
    let y = s.at("▾ 📂 docs/guide/x", true).unwrap().1 as usize;
    assert_eq!(s.list()[y - 1].trim(), "▾ 📂 docs/guide/x");
    s.click("▾ 📂 docs/guide/x");
    s.misses("one.md");
    s.click("▸ 📁 docs/guide/x");
    s.sees("one.md");
}

#[test]
fn b20_visiting_git_keeps_the_code_and_the_list() {
    let r = Repo::new();
    for i in 0..80 {
        write(&r.root, &format!("many/f{i:02}.py"), &long(100));
    }
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("▸ 📁 many");
    s.wheel(true, 8, true);
    s.click("f40.py");
    s.wheel(false, 5, true);
    let seen = s.text();
    s.menu("Git");
    assert_eq!(s.head(), "shop", "{}", s.text());
    s.sees("v16 = 16");
    s.menu("파일");
    assert_eq!(s.text(), seen);
}

#[test]
fn b22_everything_since_the_base_is_listed() {
    let r = Repo::new();
    git(&r.root, &["branch", "staging"]);
    commit(&r.root, "main만의 커밋");
    write(&r.root, "only_main.py", "m = 1\n");
    commit(&r.root, "main 둘째");
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "done.py", "d = 1\n");
    commit(&r.root, "작업");
    write(&r.root, "doing.py", "e = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    // staging이 있으면 staging이 처음 기준이다
    s.sees("3개 파일 +3 -0");
    // 고르기 전에는 아무 diff도 읽지 않는다
    s.sees("왼쪽에서 파일을 고르면 여기에 코드가 나옵니다.");
    for (f, t) in [("done.py", "d = 1"), ("doing.py", "e = 1"), ("only_main.py", "m = 1")] {
        s.click(f);
        s.sees(t);
    }
    s.click(" main ");
    s.sees("2개 파일 +2 -0");
    s.misses("m = 1");
    s.click_right("← 뒤로");
    s.sees("3개 파일 +3 -0");
    s.sees("m = 1");
}

#[test]
fn back_returns_across_worktrees_menus_and_places() {
    let r = Repo::new();
    let (a, b) = (r.tree("aa"), r.tree("bb"));
    for t in [&a, &b] {
        for i in 0..30 {
            write(t, &format!("many/f{i:02}.py"), &long(100).replace("v1 ", &format!("w{i} ")));
        }
    }
    let mut s = Screen::open(&a);
    let mut seen = vec![];
    let same = |s: &Screen, t: &[String]| assert_eq!(s.code(), t);
    let mut keep = |s: &Screen| seen.push(s.code());
    s.menu_of("미커밋", 30);
    s.wheel(true, 1, true);
    s.click("f20.py");
    s.wheel(false, 7, true);
    keep(&s);
    s.click("f25.py");
    s.wheel(false, 3, true);
    keep(&s);
    s.menu("diff");
    s.click("f10.py");
    s.wheel(false, 2, true);
    keep(&s);
    s.menu("Git");
    s.click("  bb •");
    s.click("▸ 📁 many");
    s.click("f05.py");
    s.wheel(false, 9, true);
    keep(&s);
    s.menu("Git");
    s.click("▾ 브랜치");
    s.click("커밋 그래프");
    s.click_right("처음");
    assert!(s.head().starts_with("커밋 "), "{}", s.text());
    // 거꾸로 하나씩 돌아온다. 메뉴만 바꾼 것은 세지 않는다
    s.key(KeyCode::Backspace, NONE);
    s.sees("← 뒤로  커밋 그래프");
    s.key(KeyCode::Backspace, NONE);
    s.menu("파일");
    same(&s, &seen[3]);
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.head(), "bb", "{}", s.text());
    s.key(KeyCode::Left, KeyModifiers::ALT);
    assert_eq!(s.head(), "aa", "{}", s.text());
    s.menu("diff");
    same(&s, &seen[2]);
    s.click_right("← 뒤로");
    same(&s, &seen[1]);
    s.click_right("← 뒤로");
    same(&s, &seen[0]);
    s.click_right("← 뒤로");
    assert!(!s.app.can_back());
    let before = s.text();
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.text(), before);
}

/// 기준을 바꿨다가 돌아오면 브랜치의 앞섬과 뒤처짐도 그 기준으로 센 값이다
#[test]
fn back_returns_the_distance_from_the_base() {
    let r = Repo::new();
    git(&r.root, &["branch", "staging"]);
    commit(&r.root, "하나");
    commit(&r.root, "둘");
    let mut s = Screen::open(&r.root);
    assert!(row(&s, "main ").contains("2↑"), "{}", s.text());
    s.menu("diff");
    s.click(" main ");
    s.menu("Git");
    assert!(row(&s, "staging ").contains("2↓"), "{}", s.text());
    s.key(KeyCode::Backspace, NONE);
    s.menu("Git");
    assert!(row(&s, "main ").contains("2↑"), "{}", s.text());
}

/// 전체 diff에서 기준을 바꿔도 읽던 파일이 그대로 나온다
#[test]
fn changing_the_base_keeps_the_file() {
    let r = Repo::new();
    git(&r.root, &["branch", "staging"]);
    write(&r.root, "aaa.py", &long(60));
    commit(&r.root, "main의 파일");
    for i in 0..5 {
        write(&r.root, &format!("f{i}.py"), &long(60));
    }
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.click("f3.py");
    assert!(s.lines()[0].contains("f3.py  추가 +60"), "{}", s.text());
    s.click(" main ");
    assert!(s.lines()[0].contains("f3.py  추가 +60"), "{}", s.text());
}

/// 조금만 넘치는 목록을 내려도 위에 고정한 줄이 모두 남는다
#[test]
fn pinned_lines_all_stay() {
    let r = Repo::new();
    for i in 0..33 {
        write(&r.root, &format!("f{i:02}.py"), "x = 1\n");
    }
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.sees("33개 파일 +33");
    s.wheel(true, 5, true);
    s.sees("f32.py");
    s.sees("33개 파일 +33");
}

/// 목록의 줄 수는 사용자의 git 설정과 상관없이 화면에 칠한 줄 수와 같다
#[test]
fn counts_match_the_painted_lines() {
    let r = Repo::new();
    git(&r.root, &["config", "diff.algorithm", "myers"]);
    write(&r.root, "x.py", "d\nc\nc\nb\n");
    commit(&r.root, "처음 모양");
    write(&r.root, "x.py", "c\na\nc\nd\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("x.py");
    let painted = |bg| (0..40).filter(|&y| (100..160).any(|x| s.buf[(x, y)].bg == bg)).count();
    s.sees(&format!("수정 +{}", painted(theme::ADD_BG)));
}

/// 열어 둔 서브모듈에서 고친 것도 따라 바뀐다
#[test]
fn an_open_submodule_follows_edits() {
    let r = Repo::new();
    let sub = Repo::new();
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    commit(&r.root, "서브모듈");
    let mut s = Screen::sized(&r.root, 160, 40, true);
    s.click("▸ 서브모듈");
    s.click("libs/kit");
    assert_eq!(s.count("미커밋"), Some(0), "{}", s.text());
    write(&r.root, "libs/kit/one.py", "a = 1\n");
    until(&mut s, "첫 파일", |s| s.text().contains("one.py") && s.count("미커밋") == Some(1));
    write(&r.root, "libs/kit/two.py", "b = 1\n");
    until(&mut s, "둘째 파일", |s| s.text().contains("two.py") && s.count("미커밋") == Some(2));
    git(&r.root.join("libs/kit"), &["switch", "-qc", "work"]);
    commit(&r.root.join("libs/kit"), "서브모듈의 커밋");
    until(&mut s, "커밋", |s| s.count("미커밋") == Some(0) && s.count("커밋") == Some(1));
}

/// 돌아온 자리에서는 왼쪽 목록도 떠날 때 보던 줄에 있다
#[test]
fn back_returns_the_list_across_worktrees() {
    let r = Repo::new();
    let (a, b) = (r.tree("aa"), r.tree("bb"));
    for t in [&a, &b] {
        for i in 0..90 {
            write(t, &format!("many/f{i:02}.py"), &long(100));
        }
    }
    let mut s = Screen::open(&a);
    s.menu("파일");
    s.click("▸ 📁 many");
    s.wheel(true, 8, true);
    s.click("f40.py");
    let files = s.text();
    s.menu_of("미커밋", 90);
    s.wheel(true, 5, true);
    let changes = s.text();
    s.menu("Git");
    s.click("  bb •");
    s.key(KeyCode::Backspace, NONE);
    s.menu_of("미커밋", 90);
    assert_eq!(s.text(), changes);
    s.menu("파일");
    assert_eq!(s.text(), files);
    // 목록을 보다가 바로 다른 곳으로 간 때
    s.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
    s.typed("util.py");
    s.key(KeyCode::Enter, NONE);
    s.sees("LIMIT = 3");
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.text(), files);
}

/// 정의로 가면서 폴더가 펼쳐져도 돌아오면 목록이 떠날 때와 같다
#[test]
fn back_from_a_definition_returns_the_list() {
    need_ty();
    let r = Repo::new();
    for i in 0..60 {
        write(&r.root, &format!("aaa/deep/d{i:02}.py"), "D = 1\n");
        write(&r.root, &format!("zzz/z{i:02}.py"), "from aaa.deep.d30 import D\n\nprint(D)\n");
    }
    write(&r.root, "aaa/__init__.py", "");
    write(&r.root, "aaa/deep/__init__.py", "");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("▸ 📁 zzz");
    s.wheel(true, 6, true);
    s.click("z30.py");
    let seen = s.text();
    s.jump("D)");
    s.sees("D = 1");
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.text(), seen);
}

/// 아무 데나 누르며 돌아다닌 뒤 뒤로를 계속 눌러, 지나온 화면이 거꾸로 똑같이 나오는지 본다
#[test]
fn back_retraces_a_random_walk() {
    let r = Repo::new();
    git(&r.root, &["branch", "staging"]);
    write(&r.root, "src/app/big.py", &long(150));
    commit(&r.root, "큰 파일");
    let (a, b) = (r.tree("aa"), r.tree("bb"));
    for t in [&a, &b, &r.root] {
        write(t, "src/app/big.py", &long(150).replace("v70 ", "w70 ").replace("v9 ", "\nx9 "));
        write(t, "src/app/new.py", &format!("import os\n{}", long(90)));
    }
    write(&r.root, "keep.py", "k = 1\n");
    git(&r.root, &["stash", "push", "-qu", "-m", "잠깐"]);
    let mut s = Screen::open(&a);
    for t in ["▸ stash", "▾ 브랜치"] {
        s.click(t);
    }
    s.menu("파일");
    s.click("▸ 📁 src/app");
    s.menu_of("커밋", 1);
    s.click("큰 파일");
    let mut seed: u32 = std::env::var("PEEK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(7);
    let mut dice = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (seed >> 16) as usize % n
    };
    // 목록이 넘치도록 창을 낮춘다
    s.buf.resize(ratatui::layout::Rect::new(0, 0, 160, 14));
    s.settle();
    let mut seen = vec![];
    let depth = |s: &Screen| s.app.depth();
    for _ in 0..450 {
        let n = depth(&s);
        let mut now = (s.app.cur.id.clone(), s.text());
        match dice(8) {
            0 => {
                if s.app.tab != Tab::Git {
                    s.key(KeyCode::Char('1'), NONE);
                }
                now.1 = s.text();
                let t = ["  aa ", "  bb ", "잠깐", "큰 파일", "shop  "][dice(5)];
                if s.at(t, true).is_some() {
                    s.click(t);
                }
            }
            // 접고 펼치는 것은 옮겨 간 것이 아니지만, 돌아오면 떠날 때 모양이어야 한다
            1 => {
                let t = ["▾ 📂 src/app", "▸ 📁 src/app", "▾ stash", "▸ stash"][dice(4)];
                if s.at(t, true).is_some() {
                    s.click(t);
                }
            }
            2 | 3 => {
                // 지금 메뉴를 다시 고르면 목록이 접힌다
                let i = dice(4) + 1;
                if s.app.tabs().get(i).is_some_and(|t| *t != s.app.tab) {
                    s.key(KeyCode::Char(['1', '2', '3', '4', '5'][i]), NONE);
                }
            }
            // 커밋 그래프를 열고, 열려 있으면 그 안의 것을 누른다
            4 => {
                if s.app.tab == Tab::Git && s.at("커밋 그래프", true).is_some_and(|p| p.1 > 0) {
                    s.click("커밋 그래프");
                } else if s.app.graph.is_some() {
                    let t = ["큰 파일", "  aa ", "잠깐"][dice(3)];
                    if s.at(t, false).is_some() {
                        s.click_right(t);
                    }
                }
            }
            _ => {
                let t = ["big.py", "new.py", "util.py", "README.md", " main ", " staging "][dice(6)];
                if s.at(t, true).is_some_and(|p| p.1 > 3) {
                    s.click(t);
                }
            }
        }
        match depth(&s) {
            d if d == n + 1 => seen.push(now),
            d => assert_eq!(d, n, "한 번에 두 번 기억함"),
        }
        s.wheel(dice(3) == 0, dice(12), dice(3) > 0);
    }
    assert!(seen.len() > 30, "{}번만 옮겨 다님", seen.len());
    while let Some((id, want)) = seen.pop() {
        s.key(KeyCode::Backspace, NONE);
        assert_eq!(depth(&s), seen.len());
        assert_eq!(s.app.cur.id, id);
        assert_eq!(s.text(), want, "{}번째로 돌아왔을 때", seen.len());
    }
    assert!(!s.app.can_back());
}

/// 전체 diff는 고른 파일의 diff만 보여 주고, 메뉴를 바꿔도 읽던 코드는 그대로 있다
#[test]
fn picking_a_file_in_the_whole_diff_shows_only_that_file() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    for n in ["one", "two", "three"] {
        write(&r.root, &format!("{n}.py"), &format!("in_{n} = 1\n"));
    }
    commit(&r.root, "작업");
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.misses("in_one");
    s.misses("in_two");
    s.click("two.py");
    s.sees("in_two");
    s.misses("in_one");
    s.misses("in_three");
    s.sees("two.py  추가 +1");
    assert!(row(&s, "❯").contains("two.py"), "{}", s.text());
    s.click("one.py");
    s.sees("in_one");
    s.misses("in_two");
    s.key(KeyCode::Backspace, NONE);
    s.sees("in_two");
    s.misses("in_one");
    s.menu("Git");
    s.sees("in_two");
    s.menu("파일");
    s.sees("two.py  추가 +1");
    assert!(row(&s, "❯").contains("two.py"), "{}", s.text());
    s.menu("diff");
    s.sees("in_two");
    s.misses("in_one");
    // 기준을 바꿔도 고른 파일을 이어서 보여 준다
    git(&r.root, &["branch", "staging"]);
    write(&r.root, "two.py", "in_two = 2\n");
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.click(" main ");
    s.click("one.py");
    s.sees("in_one");
    s.click(" staging ");
    s.sees("이 파일은 staging에서 갈라진 뒤 바뀌지 않았습니다.");
    s.click("two.py");
    s.click(" main ");
    s.sees("two.py  추가 +1");
    s.misses("in_one");
}

/// 전체 파일도 하나로만 이어지는 폴더는 한 줄로 합치고, 갈라지는 곳에서 나눈다
#[test]
fn folders_that_hold_only_one_folder_share_a_line() {
    let r = Repo::new();
    write(&r.root, "one/two/a/x.py", "x = 1\n");
    write(&r.root, "one/two/b/y.py", "y = 1\n");
    commit(&r.root, "이어지는 폴더");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("▸ 📁 one/two");
    s.sees("▸ 📁 a");
    s.click("▸ 📁 b");
    s.sees("y.py");
    // 찾아서 간 파일의 폴더도 펼쳐진다
    s.click("▾ 📂 one/two");
    s.misses("y.py");
    s.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
    s.typed("x.py");
    s.key(KeyCode::Enter, NONE);
    s.sees("▾ 📂 one/two");
    s.sees("▾ 📂 a");
    assert!(row(&s, "❯").contains("x.py"), "{}", s.text());
}

/// 전체 diff의 폴더는 처음부터 펼쳐져 있고, 접은 것은 다녀와도 접혀 있다
#[test]
fn folders_of_the_whole_diff_start_open() {
    let r = Repo::new();
    write(&r.root, "a/b/one.py", "x = 1\n");
    write(&r.root, "a/two.py", "x = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    for t in ["▾ 📂 a", "▾ 📂 b", "one.py", "two.py"] {
        assert!(s.at(t, true).is_some(), "{t}\n{}", s.text());
    }
    s.click("▾ 📂 b");
    assert!(s.at("one.py", true).is_none() && s.at("▸ 📁 b", true).is_some(), "{}", s.text());
    s.menu("파일");
    assert!(s.at("▸ 📁 docs", true).is_some(), "전체 파일은 접혀서 시작한다\n{}", s.text());
    s.menu("diff");
    assert!(s.at("one.py", true).is_none(), "{}", s.text());
}
