//! 전체 diff를 main, staging 말고 다른 브랜치와 비교한다.

use crate::common::{NONE, Repo, Screen, commit, git, row, write};
use crossterm::event::{KeyCode, MouseEventKind};
use peektree::git::parse_refs;
use peektree::watch::Dirty;

/// main 위에 feature/order, 그 위에 지금 보는 feature/pay가 있는 저장소
fn stacked() -> Repo {
    let r = Repo::new();
    git(&r.root, &["branch", "staging"]);
    git(&r.root, &["update-ref", "refs/remotes/origin/feature/Refund", "HEAD"]);
    git(&r.root, &["switch", "-qc", "feature/order"]);
    write(&r.root, "order.py", "o = 1\n");
    commit(&r.root, "주문");
    git(&r.root, &["update-ref", "refs/remotes/origin/feature/order", "HEAD"]);
    git(&r.root, &["switch", "-qc", "feature/pay"]);
    write(&r.root, "pay.py", "p = 1\n");
    commit(&r.root, "결제");
    r
}

fn opened(r: &Repo) -> Screen {
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.click("다른 브랜치 ▾");
    s
}

#[test]
fn another_branch_can_be_the_base() {
    let r = stacked();
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    assert!(s.list()[0].starts_with(" staging  main  다른 브랜치 ▾"), "{}", s.text());
    s.sees("2개 파일 +2");
    s.click("order.py");
    s.click("다른 브랜치 ▾");
    // 늘 보이는 staging, main과 지금 보는 feature/pay는 뺀다
    s.sees("브랜치 2개 중 2개");
    assert!(row(&s, "feature/order").contains("로컬, origin"), "{}", s.text());
    let far = row(&s, "feature/Refund");
    assert!(far.contains("origin") && !far.contains("로컬"), "{far}");
    s.typed("ORD");
    s.sees("브랜치 2개 중 1개");
    s.misses("feature/Refund");
    s.key(KeyCode::Enter, NONE);
    assert_eq!(s.app.against.as_deref(), Some("feature/order"));
    assert!(s.list()[0].starts_with(" staging  main  feature/order ▾"), "{}", s.text());
    s.sees("1개 파일 +1");
    s.sees("이 파일은 feature/order에서 갈라진 뒤 바뀌지 않았습니다.");
    // 커밋 목록도 같은 기준을 쓴다
    s.menu_of("커밋", 1);
    s.sees("결제");
    s.misses("주문");
    s.menu("diff");
    s.key(KeyCode::Backspace, NONE);
    s.sees("2개 파일 +2");
    s.sees("다른 브랜치 ▾");
}

#[test]
fn the_branch_window_closes_without_choosing() {
    let r = stacked();
    let mut s = opened(&r);
    let depth = s.app.depth();
    s.key(KeyCode::Esc, NONE);
    s.misses("브랜치 2개");
    s.click("다른 브랜치 ▾");
    s.typed("없는 이름");
    s.sees("그런 이름의 브랜치가 없습니다.");
    s.key(KeyCode::Enter, NONE);
    s.sees("그런 이름의 브랜치가 없습니다.");
    s.left_click((150, 35));
    s.misses("브랜치 2개");
    assert_eq!((s.app.against.as_deref(), s.app.depth()), (Some("staging"), depth));
}

#[test]
fn a_long_list_of_branches_scrolls() {
    let r = stacked();
    for i in 0..60 {
        git(&r.root, &["update-ref", &format!("refs/heads/z/{i:02}"), "main"]);
    }
    let mut s = opened(&r);
    s.sees("브랜치 62개 중 62개");
    s.misses("z/59");
    s.key(KeyCode::PageDown, NONE);
    for _ in 0..70 {
        s.key(KeyCode::Down, NONE);
    }
    assert!(row(&s, "❯").contains("z/59"), "{}", s.text());
    for _ in 0..30 {
        s.mouse(MouseEventKind::ScrollUp, (20, 10), NONE);
    }
    s.settle();
    let at = s.spot("feature/order");
    s.left_click(at);
    assert_eq!(s.app.against.as_deref(), Some("feature/order"));
    // 다시 열면 고른 브랜치에서 시작한다
    s.app.act(peektree::app::Act::Base("z/40".into()));
    s.settle();
    s.click("z/40 ▾");
    assert!(row(&s, "❯").contains("z/40"), "{}", s.text());
}

/// 이름이 길거나 창이 좁아도 여는 칸이 보인다
#[test]
fn the_slot_fits_the_list() {
    let r = stacked();
    git(&r.root, &["branch", "master", "main"]);
    let long = "feature/아주-긴-이름의-브랜치-변환";
    git(&r.root, &["branch", long, "main"]);
    for w in [160, 80] {
        let mut s = Screen::sized(&r.root, w, 30, false);
        s.menu("diff");
        assert!(s.list()[0].contains("다른 ▾"), "{}", s.text());
        s.click("다른 ▾");
        s.typed("변환");
        s.key(KeyCode::Enter, NONE);
        assert_eq!(s.app.against.as_deref(), Some(long));
        assert!(s.list()[0].contains('…') && s.list()[0].contains('▾'), "{}", s.text());
    }
    // 아주 작은 창에서도 창을 열 수 있다
    let mut s = Screen::sized(&r.root, 40, 8, false);
    s.menu("diff");
    s.app.act(peektree::app::Act::Others);
    s.settle();
    s.key(KeyCode::Down, NONE);
}

#[test]
fn a_deleted_base_goes_back_to_the_first() {
    let r = stacked();
    let mut s = opened(&r);
    s.typed("order");
    s.key(KeyCode::Enter, NONE);
    s.sees("1개 파일 +1");
    git(&r.root, &["branch", "-qD", "feature/order"]);
    s.app.dirty(Dirty::Repo);
    s.settle();
    // 원격에 남아 있으면 그대로다
    assert_eq!(s.app.against.as_deref(), Some("feature/order"));
    git(&r.root, &["update-ref", "-d", "refs/remotes/origin/feature/order"]);
    s.app.dirty(Dirty::Repo);
    s.settle();
    assert_eq!(s.app.against.as_deref(), Some("staging"));
    s.sees("2개 파일 +2");
    // 창을 연 사이에 지워진 브랜치
    s.click("다른 브랜치 ▾");
    git(&r.root, &["update-ref", "-d", "refs/remotes/origin/feature/Refund"]);
    s.app.dirty(Dirty::Repo);
    s.settle();
    s.key(KeyCode::Enter, NONE);
    s.sees("지워진 브랜치입니다");
    assert_eq!(s.app.against.as_deref(), Some("staging"));
}

#[test]
fn a_repo_without_a_usual_base_can_choose_one() {
    let r = Repo::new();
    git(&r.root, &["branch", "-m", "main", "dev"]);
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "new.py", "n = 1\n");
    let mut s = opened(&r);
    s.key(KeyCode::Enter, NONE);
    assert_eq!(s.app.against.as_deref(), Some("dev"));
    s.sees("1개 파일 +1");
}

/// 서브모듈에서 고른 브랜치는 바깥 저장소의 브랜치가 바뀌어도 그대로다
#[test]
fn a_submodule_keeps_its_own_choice() {
    let (r, sub) = (Repo::new(), Repo::new());
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    commit(&r.root, "서브모듈");
    git(&r.root.join("libs/kit"), &["branch", "inner"]);
    let mut s = Screen::open(&r.root);
    s.click("▸ 서브모듈");
    s.click("libs/kit");
    s.menu("diff");
    s.click("다른 브랜치 ▾");
    s.sees("브랜치 1개 중 1개");
    s.key(KeyCode::Enter, NONE);
    assert_eq!(s.app.against.as_deref(), Some("inner"));
    git(&r.root, &["branch", "staging"]);
    s.app.dirty(Dirty::Repo);
    s.settle();
    assert_eq!(s.app.against.as_deref(), Some("inner"));
    // 뒤로 나오면 떠날 때의 기준으로 돌아온다
    while s.app.can_back() {
        s.key(KeyCode::Backspace, NONE);
    }
    assert_eq!((s.head().as_str(), s.app.against.as_deref()), ("shop", Some("main")));
}

#[test]
fn unsaved_text_keeps_the_base() {
    let r = stacked();
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.click("pay.py");
    s.click_right("p = 1");
    s.typed("x");
    s.click("다른 브랜치 ▾");
    s.key(KeyCode::Enter, NONE);
    s.sees("저장하지 않은 수정이 있습니다.");
    assert_eq!(s.app.against.as_deref(), Some("staging"));
}

/// 원격이 더 최근이어도 로컬을 먼저 적고, 시각은 둘 중 최근 것을 쓴다
#[test]
fn the_same_name_is_one_branch() {
    let line = |name: &str, time: i64| format!("refs/{name}\x1f{time}\x1f\x1f{time}\x1f\0");
    let refs = [("remotes/origin/a", 9), ("heads/b", 5), ("heads/a", 1), ("tags/a", 99)].map(|(n, t)| line(n, t));
    let refs = peektree::git::Refs { refs: parse_refs(&refs.concat()), ..Default::default() };
    let got: Vec<_> = refs.branches().into_iter().map(|b| (b.name, b.places.join(", "), b.time)).collect();
    assert_eq!(got, [("a".into(), "로컬, origin".into(), 9), ("b".into(), "로컬".into(), 5)]);
}
