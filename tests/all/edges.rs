//! 지워진 것, 읽지 못하는 것, 늦게 온 답, 비어 있는 저장소에서도 맞는 화면이 나오는지 본다.

use crate::common::{NONE, Repo, Screen, commit, git, index, long, need_ty, row, until, write};
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEventKind};
use peektree::app::{Act, Id};
use peektree::git::RefKind;
use peektree::theme;
use peektree::watch::{Dirty, How};
use std::path::Path;
use std::time::{Duration, Instant};

const CTRL: KeyModifiers = KeyModifiers::CONTROL;

/// 저장소가 바뀌었다는 알림이 온 것처럼 다시 읽는다
fn reread(s: &mut Screen) {
    s.app.dirty(Dirty::Repo);
    s.settle();
}

fn reread_tree(s: &mut Screen, p: &Path) {
    s.app.dirty(Dirty::Tree(p.into()));
    s.settle();
}

fn tip(s: &Screen) -> &str {
    s.app.tip.as_ref().map_or("", |t| &t.text)
}

// 지워진 것

#[test]
fn a_removed_worktree_is_told_once_and_skipped_by_back() {
    let r = Repo::new();
    let (a, b) = (r.tree("aa"), r.tree("bb"));
    let mut s = Screen::open(&r.root);
    s.click("  aa  ");
    s.menu("Git");
    s.click("  bb  ");
    git(&r.root, &["worktree", "remove", "--force", b.to_str().unwrap()]);
    reread(&mut s);
    assert_eq!(tip(&s), "보고 있던 워크트리 폴더가 지워졌습니다");
    s.app.tip = None;
    reread(&mut s);
    assert_eq!(tip(&s), "");
    git(&r.root, &["worktree", "remove", "--force", a.to_str().unwrap()]);
    reread(&mut s);
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.head(), "shop", "{}", s.text());
    assert_eq!(s.app.depth(), 0);
}

#[test]
fn a_worktree_whose_folder_vanished_says_why() {
    let r = Repo::new();
    let a = r.tree("aa");
    write(&a, "README.md", "# 고침\n");
    git(&a, &["switch", "-qc", "work"]);
    commit(&a, "작업");
    write(&a, "README.md", "# 또 고침\n");
    let mut s = Screen::open(&a);
    s.key(KeyCode::Char('5'), NONE);
    s.menu_of("미커밋", 1);
    s.click("README.md");
    s.sees("# 또 고침");
    let id = s.app.cur.id.clone();
    let gone = format!("{} 폴더가 없습니다", s.app.cur.dir.display());
    let short = &*gone.chars().take(20).collect::<String>();
    std::fs::remove_dir_all(&a).unwrap();
    // 보던 중에 없어지면 변경이 없다고 하지 않고 이유를 알린다
    reread_tree(&mut s, &a);
    s.misses("커밋하지 않은 변경이 없습니다.");
    assert_eq!(s.app.cur.changes.ok(), None);
    assert!(s.lines()[1].contains(short), "{}", s.text());
    s.key(KeyCode::Char('5'), NONE);
    s.click("작업");
    assert!(s.list().join("").contains(short), "{}", s.text());
    s.key(KeyCode::Char('1'), NONE);
    // 브랜치 줄에도 워크트리 이름이 있어 고른 줄을 본다
    assert!(row(&s, "❯   aa ").contains(&short[..10]), "{}", s.text());
    // 새로 골라도 메뉴마다 이유가 나온다
    s.click("shop  ");
    s.app.act(Act::Open(id));
    s.settle();
    for t in ["2", "3", "4", "5"] {
        // 지금 메뉴를 다시 고르면 목록이 접힌다
        if s.app.tab != s.app.tabs()[t.parse::<usize>().unwrap() - 1] {
            s.key(KeyCode::Char(t.chars().next().unwrap()), NONE);
        }
        let list = s.list().join("");
        let want = if t == "3" { "기준과 이어진 커밋이 없습니다." } else { short };
        assert!(list.contains(want), "{t}\n{}", s.text());
    }
}

#[test]
fn back_to_a_commit_of_a_vanished_folder_says_why() {
    let r = Repo::new();
    let a = r.tree("aa");
    write(&a, "one.py", "a = 1\n");
    commit(&a, "작업");
    let mut s = Screen::open(&a);
    s.key(KeyCode::Char('5'), NONE);
    s.click("작업");
    s.click("one.py");
    s.sees("a = 1");
    s.key(KeyCode::Char('1'), NONE);
    s.click("shop  ");
    std::fs::remove_dir_all(&a).unwrap();
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.head(), "aa", "{}", s.text());
    assert!(s.lines()[1].contains("폴더가 없습니다"), "{}", s.text());
}

#[test]
fn an_open_branch_is_followed_until_it_is_removed() {
    let r = Repo::new();
    git(&r.root, &["branch", "old"]);
    let mut s = Screen::open(&r.root);
    s.click("  old  ");
    s.misses("later.py");
    write(&r.root, "later.py", "later = 1\n");
    commit(&r.root, "나중");
    reread(&mut s);
    s.misses("later.py");
    git(&r.root, &["branch", "-f", "old", "main"]);
    reread(&mut s);
    s.sees("later.py");
    git(&r.root, &["branch", "-D", "old"]);
    reread(&mut s);
    assert_eq!(tip(&s), "보고 있던 브랜치가 지워졌습니다");
    s.app.tip = None;
    git(&r.root, &["branch", "other"]);
    reread(&mut s);
    assert_eq!(tip(&s), "", "한 번만 알린다");
    s.sees("later.py");
}

#[test]
fn choosing_something_gone_stays_here() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    for (id, want) in [
        (Id::Tree("/gone".into()), "지워진 워크트리입니다"),
        (Id::Ref(RefKind::Local, "gone".into()), "지워진 브랜치입니다"),
        (Id::Stash("gone".into()), "지워진 stash입니다"),
        (Id::Submodule("gone".into()), "아직 받지 않은 서브모듈입니다"),
    ] {
        s.app.act(Act::Open(id));
        s.settle();
        assert_eq!(tip(&s), want);
        assert_eq!((&s.app.cur.id, s.app.depth()), (&Id::Tree(r.root.clone()), 0));
    }
    s.app.act(Act::Open(Id::Commit("gone".into())));
    s.settle();
    let left = &s.list()[0];
    assert!(left.contains("gone"), "git이 말한 이유: {left}");
}

#[test]
fn finding_from_a_stash_goes_to_the_last_folder() {
    let r = Repo::new();
    let a = r.tree("aa");
    write(&r.root, "README.md", "# 고침\n");
    git(&r.root, &["stash", "push", "-qm", "잠깐"]);
    let mut s = Screen::open(&r.root);
    s.click("  aa  ");
    s.key(KeyCode::Char('1'), NONE);
    s.click("▸ stash");
    s.click("잠깐");
    s.key(KeyCode::Char('p'), CTRL);
    s.sees("aa의 파일 5개");
    s.typed("util");
    s.key(KeyCode::Enter, NONE);
    assert_eq!(s.head(), "aa", "{}", s.text());
    s.sees("LIMIT = 3");
    for _ in 0..2 {
        s.key(KeyCode::Backspace, NONE);
    }
    assert_eq!(s.count("변경"), Some(1), "{}", s.text());
    // 그 폴더가 지워졌으면 그대로 있는다
    git(&r.root, &["worktree", "remove", "--force", a.to_str().unwrap()]);
    reread(&mut s);
    let depth = s.app.depth();
    s.key(KeyCode::Char('p'), CTRL);
    assert_eq!(tip(&s), "지워진 워크트리입니다");
    assert!(s.app.find.is_none());
    assert_eq!(s.app.depth(), depth);
    assert_eq!(s.count("변경"), Some(1), "{}", s.text());
}

#[test]
fn a_reverted_file_says_so() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 고침\n");
    write(&r.root, "docs/a.md", "# 고침\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 2);
    s.click("README.md");
    s.sees("수정 +1 -1");
    git(&r.root, &["checkout", "README.md"]);
    reread_tree(&mut s, &r.root);
    assert_eq!(s.count("미커밋"), Some(1), "{}", s.text());
    s.sees("이 파일에는 이제 커밋하지 않은 변경이 없습니다.");
}

// 다시 읽기

#[test]
fn a_page_of_all_changes_and_the_graph_follow_edits() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.click("커밋 그래프");
    commit(&r.root, "새 커밋");
    reread(&mut s);
    s.sees("새 커밋");
    s.menu("diff");
    s.sees("main과 같습니다.");
    write(&r.root, "fresh.py", "x = 1\n");
    reread_tree(&mut s, &r.root);
    s.sees("1개 파일 +1");
    assert_eq!(tip(&s), "", "따라 바뀌기만 하고 아래 키 안내를 덮지 않는다");
    s.click("fresh.py");
    s.sees("x = 1");
}

/// 상태로 알아낸 파일 목록은 폴더를 모두 뒤진 목록과 같다
#[test]
fn the_file_list_from_the_status_is_the_same_as_a_full_search() {
    let r = Repo::new();
    let sub = Repo::new();
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    let all = "stay edit rm mv mvrm uncache uncache_ignore unstaged_rm both ours theirs";
    for n in all.split(' ') {
        write(&r.root, &format!("d/{n}.py"), &format!("{n}\n"));
    }
    write(&r.root, ".gitignore", "*ignore*\n.venv\n");
    git(&r.root, &["add", "-Af"]);
    commit(&r.root, "처음 모양");
    let same = |what: &str| {
        let s = peektree::git::summary(&r.root, "");
        let (fast, full) = (peektree::git::listed(&r.root, &s).unwrap(), peektree::git::files(&r.root, None).unwrap());
        assert_eq!(fast.iter().collect::<Vec<_>>(), full.iter().collect::<Vec<_>>(), "{what}");
        full.iter().map(String::from).collect::<Vec<_>>()
    };
    same("그대로");
    // 충돌
    git(&r.root, &["switch", "-qc", "other"]);
    for n in ["both", "ours"] {
        write(&r.root, &format!("d/{n}.py"), "저쪽\n");
    }
    std::fs::remove_file(r.root.join("d/theirs.py")).unwrap();
    commit(&r.root, "저쪽");
    git(&r.root, &["switch", "-q", "-"]);
    for n in ["both", "theirs"] {
        write(&r.root, &format!("d/{n}.py"), "이쪽\n");
    }
    std::fs::remove_file(r.root.join("d/ours.py")).unwrap();
    commit(&r.root, "이쪽");
    let _ = std::process::Command::new("git").args(["merge", "-q", "other"]).current_dir(&r.root).output();
    same("충돌");
    std::fs::remove_file(r.root.join("d/both.py")).unwrap();
    same("충돌한 파일을 지움");
    git(&r.root, &["reset", "-q", "--hard"]);
    // 색인과 폴더가 서로 다른 모든 모양
    write(&r.root, "d/edit.py", "고침\n");
    git(&r.root, &["rm", "-q", "d/rm.py"]);
    git(&r.root, &["mv", "d/mv.py", "e.py"]);
    git(&r.root, &["mv", "d/mvrm.py", "f.py"]);
    std::fs::remove_file(r.root.join("f.py")).unwrap();
    git(&r.root, &["rm", "-q", "--cached", "d/uncache.py", "d/uncache_ignore.py"]);
    std::fs::remove_file(r.root.join("d/unstaged_rm.py")).unwrap();
    write(&r.root, "added_then_gone.py", "1\n");
    write(&r.root, "added.py", "1\n");
    git(&r.root, &["add", "added.py", "added_then_gone.py"]);
    std::fs::remove_file(r.root.join("added_then_gone.py")).unwrap();
    write(&r.root, "새 폴더/new.py", "1\n");
    write(&r.root, "ignored.py", "1\n");
    write(&r.root, "libs/kit/dirty.py", "1\n");
    git(&r.root, &["init", "-q", "nested"]);
    write(&r.root, "nested/in.py", "1\n");
    let l = same("모두 섞임");
    for (p, there) in [("e.py", true), ("f.py", false), ("d/uncache.py", true), ("d/uncache_ignore.py", false)] {
        assert_eq!(l.iter().any(|x| x == p), there, "{p} {l:?}");
    }
}

/// 전체 diff를 보지 않는 동안 바뀐 것도 다시 보면 나온다
#[test]
fn the_whole_diff_is_fresh_when_opened_again() {
    let r = Repo::new();
    write(&r.root, "a.py", "a = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.click("a.py");
    s.menu("파일");
    s.click("README.md");
    write(&r.root, "b.py", "b = 1\n");
    write(&r.root, "a.py", "a = 2\n");
    reread_tree(&mut s, &r.root);
    // 뒤로 가면 고른 파일의 새 diff가, 메뉴를 열면 새 목록이 나온다
    s.key(KeyCode::Backspace, NONE);
    s.sees("a = 2");
    s.click("README.md");
    write(&r.root, "c.py", "c = 1\n");
    reread_tree(&mut s, &r.root);
    s.menu("diff");
    s.sees("3개 파일 +3");
    s.sees("c.py");
}

/// 고친 파일이 이미 있어도 새 파일과 지운 파일이 전체 파일 목록에 바로 나온다
#[test]
fn the_file_list_follows_new_and_deleted_files() {
    let r = Repo::new();
    write(&r.root, "a.py", "a = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.sees("a.py");
    write(&r.root, "a.py", "a = 2\n");
    reread_tree(&mut s, &r.root);
    s.sees("README.md");
    write(&r.root, "b.py", "b = 1\n");
    std::fs::remove_file(r.root.join("README.md")).unwrap();
    reread_tree(&mut s, &r.root);
    s.sees("a.py");
    s.sees("b.py");
    s.misses("README.md");
}

/// 상태에 나오지 않는 파일도 고치면 다시 읽는다
#[test]
fn an_edit_hidden_from_the_status_is_shown() {
    let r = Repo::new();
    git(&r.root, &["update-index", "--assume-unchanged", "README.md"]);
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("README.md");
    write(&r.root, "README.md", "# 조용히 고침\n");
    reread_tree(&mut s, &r.root);
    s.sees("# 조용히 고침");
    assert_eq!(s.count("미커밋"), Some(0), "{}", s.text());
}

#[test]
fn late_answers_for_another_worktree_are_dropped() {
    let r = Repo::new();
    let a = r.tree("aa");
    write(&a, "only_a.py", "a = 1\n");
    let mut s = Screen::open(&r.root);
    // 읽은 결과가 오기 전에 다시 돌아온다
    s.app.act(Act::Open(Id::Tree(a)));
    s.app.act(Act::Open(Id::Tree(r.root.clone())));
    s.settle();
    assert_eq!(s.head(), "shop", "{}", s.text());
    assert_eq!(s.count("미커밋"), Some(0), "{}", s.text());
    s.misses("only_a.py");
}

#[test]
fn the_list_does_not_move_under_the_mouse() {
    let r = Repo::new();
    let (a, b) = (r.tree("aa"), r.tree("bb"));
    write(&b, "b.py", "b = 1\n");
    std::thread::sleep(Duration::from_millis(20));
    write(&a, "a.py", "a = 1\n");
    let mut s = Screen::open(&r.root);
    assert!(index(&s, "  aa") < index(&s, "  bb"));
    std::thread::sleep(Duration::from_millis(20));
    write(&b, "b.py", "b = 2\n");
    let at = s.spot("  aa");
    s.mouse(MouseEventKind::Moved, at, NONE);
    s.app.dirty(Dirty::Tree(b.clone()));
    s.app.settle(&s.rx);
    s.draw();
    assert!(index(&s, "  aa") < index(&s, "  bb"));
    s.mouse(MouseEventKind::Moved, (5, 5), NONE);
    s.draw();
    assert_eq!(s.color("  bb", true).1, theme::FRESH, "방금 바뀐 줄은 밝다");
    // 마우스가 쉬면 순서를 맞춘다
    s.app.hover = Some(Instant::now() - Duration::from_secs(2));
    s.app.tick();
    s.draw();
    assert!(index(&s, "  bb") < index(&s, "  aa"));
    // 시간이 지나면 밝은 줄이 돌아온다
    s.app.fresh.values_mut().for_each(|t| *t = Instant::now());
    s.app.tick();
    s.draw();
    assert_eq!(s.color("  bb", true).1, theme::SIDE);
}

#[test]
fn messages_go_away_by_themselves() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.app.say("알림");
    s.app.tick();
    s.draw();
    s.sees("알림");
    assert!(s.app.tick() <= Duration::from_millis(3500), "사라질 때 깨어난다");
    s.app.tip.as_mut().unwrap().until = Instant::now();
    s.app.tick();
    assert!(s.app.stale, "다시 그려야 화면에서도 사라진다");
    s.draw();
    s.misses("알림");
}

#[cfg(target_os = "linux")]
#[test]
fn a_new_file_in_a_new_folder_is_seen_when_watching_folder_by_folder() {
    let r = Repo::new();
    let mut s = Screen::raw(&r.root, 160, 40, Some(|_| How::Folders));
    s.settle();
    write(&r.root, "born/first.py", "a = 1\n");
    until(&mut s, "새 폴더의 파일", |s| s.count("미커밋") == Some(1));
    write(&r.root, "born/second.py", "b = 1\n");
    until(&mut s, "새 폴더의 둘째 파일", |s| s.count("미커밋") == Some(2));
}

#[test]
fn without_notices_it_reads_again_by_itself() {
    let r = Repo::new();
    r.tree("aa");
    let mut s = Screen::raw(&r.root, 160, 40, Some(|_| How::Poll));
    s.settle();
    write(&r.root, "born.py", "a = 1\n");
    git(&r.root, &["branch", "born"]);
    until(&mut s, "새 파일", |s| s.count("미커밋") == Some(1));
    until(&mut s, "새 브랜치", |s| s.size("브랜치") == Some(2));
}

/// 나중에 생긴 워크트리에서 고친 것도 안다
#[test]
fn a_worktree_born_later_is_watched_too() {
    let r = Repo::new();
    let mut s = Screen::sized(&r.root, 160, 40, true);
    let t = r.tree("born");
    until(&mut s, "새 워크트리", |s| s.size("워크트리") == Some(2));
    // 처음 읽은 뒤의 수정이어야 살피고 있는지 안다
    let files = |s: &Screen| {
        let t = s.app.trees.iter().find(|t| t.name == "born");
        t.and_then(|t| t.status.as_ref()).map(|s| s.files.len())
    };
    until(&mut s, "첫 상태", |s| files(s) == Some(0));
    write(&t, "one.py", "a = 1\n");
    until(&mut s, "새 워크트리의 파일", |s| files(s) == Some(1));
}

/// 다른 커밋으로 옮겨서 생긴 폴더 안을 고친 것도 안다
#[test]
fn a_folder_that_came_with_another_commit_is_watched_too() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "came/deep/one.py", "a = 1\n");
    commit(&r.root, "새 폴더");
    git(&r.root, &["switch", "-q", "main"]);
    let mut s = Screen::sized(&r.root, 160, 40, true);
    git(&r.root, &["switch", "-q", "work"]);
    let head = |s: &Screen| s.app.trees[0].head.clone();
    let was = head(&s);
    until(&mut s, "옮긴 커밋", |s| head(s) != was);
    // 옮긴 뒤의 다시 읽기가 끝나야 살피고 있는지 안다
    std::thread::sleep(std::time::Duration::from_secs(1));
    s.settle();
    write(&r.root, "came/deep/one.py", "a = 2\n");
    until(&mut s, "새 폴더의 수정", |s| s.count("미커밋") == Some(1));
}

/// 이미 목록에서 빠진 워크트리의 알림이 늦게 와도 아무 일이 없다
#[test]
fn a_late_notice_of_a_removed_worktree_is_ignored() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    let seen = s.text();
    s.app.dirty(Dirty::Tree(r.root.join("wt/gone")));
    s.settle();
    assert_eq!(s.text(), seen);
}

#[test]
fn losing_the_notices_is_told_once() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.app.watched(false);
    assert_eq!(tip(&s), "");
    s.app.watched(true);
    assert_eq!(tip(&s), "이 폴더에서는 변경 알림을 받지 못해 몇 초마다 다시 읽습니다");
    s.app.tip = None;
    s.app.watched(true);
    assert_eq!(tip(&s), "");
    write(&r.root, "born.py", "a = 1\n");
    until(&mut s, "새 파일", |s| s.count("미커밋") == Some(1));
}

// 이동

#[test]
fn before_anything_is_read_the_keys_already_work() {
    let r = Repo::new();
    let mut s = Screen::raw(&r.root, 160, 40, None);
    s.ui.event(&mut s.app, crossterm::event::Event::Key(KeyCode::Char('5').into()));
    s.draw();
    s.sees("불러오는 중");
    s.ui.event(&mut s.app, crossterm::event::Event::Key(KeyCode::Char('3').into()));
    s.draw();
    s.sees("불러오는 중");
    s.settle();
    s.sees("main과 같습니다.");
    // 파일 목록이 오기 전에 연 찾기는 목록이 오면 이어진다
    let mut s = Screen::raw(&r.root, 160, 40, None);
    s.app.start_find();
    s.app.find.as_mut().unwrap().query = "util".into();
    s.draw();
    s.sees("불러오는 중");
    s.settle();
    s.sees("5개 중 1개");
}

#[test]
fn back_remembers_the_last_200_places() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    for i in 0..205 {
        s.click(["README.md", ".gitignore"][i % 2]);
    }
    assert_eq!(s.app.depth(), 200);
    for _ in 0..200 {
        s.key(KeyCode::Backspace, NONE);
    }
    assert!(!s.app.can_back());
    s.sees("# shop");
}

#[test]
fn leaving_the_whole_diff_keeps_the_file() {
    let r = Repo::new();
    write(&r.root, "a.py", &long(60));
    write(&r.root, "b.py", "b = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.click("b.py");
    let depth = s.app.depth();
    // 이미 고른 기준은 다시 골라도 그대로다
    s.app.act(Act::Base("main".into()));
    assert_eq!(s.app.depth(), depth);
    s.click("a.py");
    s.menu_of("미커밋", 2);
    s.sees("a.py  추가 +60");
    s.menu("diff");
    s.key(KeyCode::Char('5'), NONE);
    s.sees("a.py  추가 +60");
}

#[test]
fn a_submodule_without_the_base_uses_its_own() {
    let r = Repo::new();
    let sub = Repo::new();
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    commit(&r.root, "서브모듈");
    git(&r.root, &["branch", "staging"]);
    let mut s = Screen::open(&r.root);
    assert_eq!(s.app.against.as_deref(), Some("staging"));
    s.click("▸ 서브모듈");
    s.click("libs/kit");
    assert_eq!(s.app.against.as_deref(), Some("main"));
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.app.against.as_deref(), Some("staging"));
}

// 정의로 이동

#[test]
fn trouble_with_ty_is_told_where_you_clicked() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.app.find_ty = |_, _| None;
    for t in ["파일", "▸ 📁 src/app", "main.py"] {
        s.click(t);
    }
    s.jump("named(a)");
    s.sees("ty를 찾지 못했습니다. `uv tool install ty`로 설치하면 정의로 이동할 수 있습니다");
    // 뒤에서 난 오류로 앱이 멈추지 않는다
    s.app.find_ty = |_, _| panic!("시험으로 낸 오류");
    s.jump("named(a)");
    s.sees("읽는 중에 오류가 나서 일부를 보여 주지 못합니다");
    s.app.find_ty = |_, _| None;
    s.jump("named(a)");
    s.sees("ty를 찾지 못했습니다.");
}

#[test]
fn definitions_inside_packages_and_the_standard_library() {
    need_ty();
    let r = Repo::new();
    let v = if cfg!(windows) { ".venv/Lib/site-packages" } else { ".venv/lib/python3.11/site-packages" };
    write(&r.root, ".venv/pyvenv.cfg", "home = /usr/bin\nversion_info = 3.11.0\n");
    write(&r.root, ".venv/bin/python", "");
    write(&r.root, &format!("{v}/kit/__init__.py"), "from os import getcwd\ndef tool():\n    return getcwd()\n");
    write(&r.root, "ext.py", "from kit import tool\n\ntool()\n");
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.click("ext.py");
    s.jump("tool()");
    s.sees("kit › __init__.py");
    s.sees("외부 패키지");
    // 전체 diff 메뉴에서 정의로 갔다가 목록에서 파일을 누르면 그 파일의 diff가 나온다
    let seen = s.app.depth();
    s.click("ext.py");
    s.sees("ext.py  추가 +3");
    s.key(KeyCode::Backspace, NONE);
    assert_eq!(s.app.depth(), seen);
    s.jump("getcwd()");
    s.sees("Python 표준 라이브러리");
    s.sees("os › __init__.pyi");
}

#[test]
fn a_late_definition_does_not_pull_you_back() {
    need_ty();
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    for t in ["파일", "▸ 📁 src/app", "main.py"] {
        s.click(t);
    }
    let at = s.at("named(a)", false).unwrap();
    s.mouse(MouseEventKind::Down(MouseButton::Left), at, CTRL);
    s.app.act(Act::File("README.md".into()));
    s.settle();
    s.sees("# shop");
    s.misses("1번 줄");
}

/// 정의로 간 뒤 위쪽을 고치면 표시한 줄도 함께 옮겨 간다
#[test]
fn the_marked_line_follows_edits() {
    need_ty();
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    for t in ["파일", "▸ 📁 src/app", "main.py"] {
        s.click(t);
    }
    s.click("▾ 📂 src/app");
    s.jump("named(a)");
    s.sees("util.py  1번 줄");
    assert!(s.at("util.py", true).is_some(), "정의가 있는 파일의 폴더가 펼쳐진다");
    write(&r.root, "src/app/util.py", "new = 0\nnew = 1\ndef named(x):\n    return x\n");
    reread_tree(&mut s, &r.root);
    s.sees("util.py  3번 줄");
    assert_eq!(s.color("def named", false).1, theme::HIT_BG);
}

/// 아래쪽에서 누르면 사용하는 곳이 누른 줄 위에 나온다
#[test]
fn uses_open_above_when_there_is_no_room_below() {
    need_ty();
    let r = Repo::new();
    let calls = "last()\n".repeat(20);
    write(&r.root, "x.py", &format!("{}def last():\n    return 1\n{calls}", long(32)));
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("x.py");
    let (_, y) = s.at("last():", false).unwrap();
    assert!(y > 30);
    s.jump("last():");
    s.sees("last 사용 20곳, 파일 1개");
    assert!(s.lines()[y as usize].contains("def last():"), "누른 줄을 가리지 않는다\n{}", s.text());
    assert!(s.spot("last 사용 20곳").1 < y);
}

/// 목록에 없는 파일로 가면 목록은 보던 자리에 그대로 있다
#[test]
fn a_definition_in_an_ignored_file_leaves_the_list() {
    need_ty();
    let r = Repo::new();
    write(&r.root, ".gitignore", "made.py\n");
    write(&r.root, "made.py", "G = 1\n");
    write(&r.root, "zz.py", "from made import G\n\nprint(G)\n");
    for i in 0..60 {
        write(&r.root, &format!("f{i:02}.py"), "x = 1\n");
    }
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.wheel(true, 30, true);
    s.click("zz.py");
    let top = s.app.tops[&s.app.tab];
    assert!(top > 0);
    s.jump("G)");
    s.sees("made.py  1번 줄");
    assert_eq!(s.app.tops[&s.app.tab], top);
}

// 보기 드문 저장소와 파일

#[test]
fn a_repo_without_a_base_branch_says_so() {
    let r = Repo::new();
    git(&r.root, &["branch", "-m", "main", "dev"]);
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    assert_eq!(s.text().matches("기준인 main, staging이 없습니다.").count(), 1, "{}", s.text());
    s.key(KeyCode::Char('5'), NONE);
    assert!(s.list()[0].contains("기준인 main, staging이 없습니다."));
}

#[test]
fn sections_with_nothing_in_them_are_hidden() {
    let r = Repo::new();
    let mut s = Screen::open(&r.root);
    s.misses("태그");
    git(&r.root, &["tag", "v1"]);
    reread(&mut s);
    s.click("▸ 태그");
    s.sees("v1");
    // 펼쳐 둔 채로 다 없어져도 숨긴다
    git(&r.root, &["tag", "-d", "v1"]);
    reread(&mut s);
    s.misses("태그");
}

#[test]
fn empty_sections_say_so_and_long_titles_wrap() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    let word = "가나다라마바사".repeat(8);
    write(&r.root, "x.py", "x = 1\n");
    commit(&r.root, &format!("앞에 온 짧은 말 {word} 끝"));
    let mut s = Screen::open(&r.root);
    s.click("▸ 원격");
    s.sees("원격 브랜치가 없습니다");
    for t in ["stash", "태그", "서브모듈"] {
        s.misses(t);
    }
    s.key(KeyCode::Char('5'), NONE);
    // 제목은 잘리지 않고 여러 줄에 나온다
    let list = s.list();
    let title: String = list.iter().take_while(|l| !l.contains("1개 파일")).map(|l| l.trim()).collect();
    assert_eq!(title.replace(' ', ""), format!("앞에온짧은말{word}끝"));
}

#[test]
fn remote_branches_are_grouped_by_remote() {
    let r = Repo::new();
    for b in ["main", "work"] {
        git(&r.root, &["update-ref", &format!("refs/remotes/origin/{b}"), "HEAD"]);
    }
    let mut s = Screen::open(&r.root);
    s.click("▸ 원격");
    s.click("▸ origin");
    s.sees("    work");
}

#[test]
fn folders_shared_by_only_some_files_split_there() {
    let r = Repo::new();
    write(&r.root, "one/two/a/x.py", "x = 1\n");
    write(&r.root, "one/two/b/y.py", "y = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 2);
    s.sees("▾ 📂 one/two");
    s.sees("▾ 📂 a");
    s.sees("▾ 📂 b");
}

#[test]
fn files_that_cannot_be_painted_say_why() {
    let r = Repo::new();
    std::fs::write(r.root.join("pic.bin"), [0u8; 10]).unwrap();
    write(&r.root, "gone.py", "x = 1\n");
    write(&r.root, "back.py", "x = 1\n");
    write(&r.root, "crlf.py", "x = 1\n");
    write(&r.root, "same.py", "x = 1\n");
    commit(&r.root, "파일들");
    std::fs::write(r.root.join("pic.bin"), vec![0u8; 3000]).unwrap();
    std::fs::remove_file(r.root.join("gone.py")).unwrap();
    git(&r.root, &["rm", "-q", "--cached", "back.py", "same.py"]);
    write(&r.root, "back.py", "x = 2\n");
    write(&r.root, "crlf.py", "x = 1\r\n");
    write(&r.root, "empty.py", "");
    std::fs::write(r.root.join("new.bin"), [0u8; 10]).unwrap();
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 7);
    for (f, want) in [
        ("pic.bin", "글자 파일이 아니라서 내용을 보여 주지 않습니다. 크기 10바이트 → 2.9KB"),
        ("empty.py", "빈 파일입니다."),
        ("crlf.py", "줄 끝의 줄바꿈 글자만 바뀌었습니다."),
        ("gone.py", "gone.py  삭제 -1"),
        // git 색인에서만 빠진 파일. 화면에 칠한 줄 수와 같아야 한다
        ("back.py", "back.py  수정 +1 -1"),
        ("same.py", "내용은 같고, 실행 권한이나 git에 올린 상태만 바뀌었습니다."),
    ] {
        s.click(f);
        s.sees(want);
    }
    s.menu("diff");
    // 색인에서 빠졌어도 기준과 비교해 고친 파일로 센다
    s.click("back.py");
    let at = s.at("back.py", true).unwrap().1 as usize;
    assert!(s.lines()[at].contains("+1 -1"), "{}", s.text());
    s.menu("파일");
    for (f, want) in [("empty.py", "빈 파일입니다."), ("new.bin", "내용을 보여 주지 않습니다. 크기 10바이트")]
    {
        s.click(f);
        s.sees(want);
    }
}

#[test]
fn submodule_changes_show_the_commits() {
    let r = Repo::new();
    let sub = Repo::new();
    git(&r.root, &["submodule", "add", "-q", sub.root.to_str().unwrap(), "libs/kit"]);
    commit(&r.root, "서브모듈");
    let old = git(&r.root.join("libs/kit"), &["rev-parse", "HEAD"]);
    commit(&r.root.join("libs/kit"), "새 커밋");
    let new = git(&r.root.join("libs/kit"), &["rev-parse", "HEAD"]);
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("kit");
    s.sees(&format!("서브모듈 커밋 {}", &old[..20]));
    s.sees(&format!("서브모듈 커밋 {}", &new[..20]));
    s.menu("diff");
    s.sees(&format!("서브모듈 커밋 {}", &old[..20]));
    s.sees(&format!("서브모듈 커밋 {}", &new[..20]));
    // 커밋은 그대로이고 안의 파일만 고친 때
    commit(&r.root, "서브모듈 올림");
    write(&r.root, "libs/kit/README.md", "# 고침\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("kit");
    s.sees("서브모듈 안에 커밋하지 않은 변경이 있습니다.");
    git(&r.root, &["submodule", "deinit", "-f", "libs/kit"]);
    let mut s = Screen::open(&r.root);
    s.click("▸ 서브모듈");
    s.sees("아직 받지 않음");
    s.click("libs/kit");
    assert_eq!(tip(&s), "아직 받지 않은 서브모듈입니다");
}

#[cfg(unix)]
#[test]
fn links_and_modes_are_shown() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let r = Repo::new();
    let x = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(r.root.join("README.md"), x).unwrap();
    symlink("docs/a.md", r.root.join("link")).unwrap();
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 2);
    assert!(row(&s, "link").contains("+1"));
    s.click("link");
    s.sees("docs/a.md");
    s.click("README.md");
    s.sees("내용은 같고, 실행 권한이나 git에 올린 상태만 바뀌었습니다.");
}

#[test]
fn renames_are_shown_in_every_menu() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    git(&r.root, &["mv", "src/app/util.py", "src/app/tool.py"]);
    write(&r.root, "x.py", "x = 1\n");
    commit(&r.root, "이름을 바꿈");
    let mut s = Screen::open(&r.root);
    s.key(KeyCode::Char('5'), NONE);
    assert!(row(&s, "2개 파일").contains("방금"), "이름을 바꾼 파일은 하나로 센다\n{}", s.text());
    s.menu("diff");
    s.click("tool.py");
    s.sees("이전 이름 src/app/util.py");
}

#[test]
fn long_histories_stop_after_the_last_branch() {
    let r = Repo::new();
    for i in 0..30 {
        commit(&r.root, &format!("c{i:02}"));
    }
    let mut s = Screen::open(&r.root);
    s.click("▾ 워크트리");
    s.click("커밋 그래프");
    let n = s.app.history.as_ref().unwrap().len();
    assert_eq!(n, 6, "보이는 가지가 모두 나오면 조금만 더 읽는다");
}

#[test]
fn a_shorter_list_keeps_a_chosen_line() {
    let r = Repo::new();
    for i in 0..5 {
        write(&r.root, &format!("f{i}.py"), "x = 1\n");
    }
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 5);
    s.key(KeyCode::Up, NONE);
    assert!(s.picked().contains("f4.py"));
    for i in 2..5 {
        std::fs::remove_file(r.root.join(format!("f{i}.py"))).unwrap();
    }
    reread_tree(&mut s, &r.root);
    assert!(s.picked().contains("f1.py"));
}

#[test]
fn one_side_that_wraps_leaves_room_on_the_other() {
    let r = Repo::new();
    write(&r.root, "x.py", "a = 1\nend = 1\n");
    commit(&r.root, "짧은 줄");
    write(&r.root, "x.py", &format!("a = \"{}\"\nend = 1\n", "길".repeat(60)));
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("x.py");
    let (x, y) = s.at("a = 1", false).unwrap();
    let end = s.at("end = 1", false).unwrap().1;
    assert!(end - y >= 3, "{}", s.text());
    for y in y..end {
        assert_eq!(s.buf[(x, y)].bg, theme::DEL_BG, "이어진 줄의 왼쪽도 지운 색이다");
    }
}

#[test]
fn code_has_its_colors() {
    let r = Repo::new();
    let src = "class A:\n    def go(self):  # 설명\n        return f((([\"\\n\"])))\n";
    write(&r.root, "x.py", src);
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    s.click("x.py");
    let fg = |t: &str, n: u16| {
        let (x, y) = s.at(t, false).unwrap();
        s.buf[(x + n, y)].fg
    };
    let c = |n: u32| ratatui::style::Color::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8);
    assert_eq!(fg("self", 0), c(0xf69d50));
    assert_eq!(fg("# 설명", 0), c(0x6a9955));
    assert_eq!(fg("\\n", 0), c(0xd7ba7d));
    // 괄호는 깊이마다 색이 다르고 네 번째에 처음 색으로 돌아온다
    assert_eq!([1, 2, 3, 4].map(|n| fg("f(((", n)), [0xffd700, 0xda70d6, 0x179fff, 0xffd700].map(c));
}

#[test]
fn a_repo_without_commits_can_be_read() {
    let d = tempfile::tempdir().unwrap();
    let at = peektree::git::canon(d.path());
    git(&at, &["init", "-qb", "main"]);
    let mut s = Screen::open(&at);
    s.menu("파일");
    s.sees("파일이 없습니다.");
    write(&at, "a.py", "a = 1\nb = 2\n");
    write(&at, "b.py", "b = 1\n");
    git(&at, &["add", "a.py"]);
    reread_tree(&mut s, &at);
    s.click("a.py");
    s.sees("b = 2");
    s.menu_of("미커밋", 2);
    for (f, n) in [("a.py", "+2"), ("b.py", "+1")] {
        let y = s.at(f, true).unwrap().1 as usize;
        assert!(s.lines()[y].contains(n), "{}", s.text());
    }
    assert_eq!(s.color("b.py", true).0, theme::ADDED);
    s.key(KeyCode::Char('5'), NONE);
    s.sees("기준인 main, staging이 없습니다.");
    s.menu("Git");
    s.click("커밋 그래프");
    s.sees("미커밋");
}

#[test]
fn a_bare_repo_opens_its_worktree() {
    let r = Repo::new();
    let bare = r.root.parent().unwrap().join("shop.git");
    git(&r.root, &["clone", "-q", "--bare", ".", bare.to_str().unwrap()]);
    let (tx, _rx) = std::sync::mpsc::channel();
    let e = peektree::app::App::open(&bare, tx, None).err();
    assert_eq!(e.as_deref(), Some("이 저장소에는 볼 수 있는 폴더가 없습니다"));
    let t = r.root.parent().unwrap().join("tree");
    git(&bare, &["worktree", "add", "-q", t.to_str().unwrap(), "main"]);
    let mut s = Screen::open(&bare);
    assert_eq!(s.size("워크트리"), Some(1), "{}", s.text());
    s.menu("파일");
    s.click("README.md");
    s.sees("# shop");
}

#[test]
fn an_empty_commit_says_so() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    commit(&r.root, "빈 커밋");
    let mut s = Screen::open(&r.root);
    s.key(KeyCode::Char('5'), NONE);
    s.sees("0개 파일");
    s.click("빈 커밋");
    s.sees("바뀐 파일이 없습니다.");
}

#[test]
fn finding_a_file_in_a_folded_folder_unfolds_it() {
    let r = Repo::new();
    write(&r.root, "src/app/new.py", "n = 1\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    s.click("▾ 📂 src/app");
    assert!(s.at("new.py", true).is_none());
    s.key(KeyCode::Char('p'), CTRL);
    s.typed("new");
    // 마우스가 놓인 줄은 고른 줄과 다르게 밝다
    s.key(KeyCode::Char('u'), CTRL);
    s.typed("py");
    let at = s.spot("main.py");
    s.mouse(MouseEventKind::Moved, at, NONE);
    s.draw();
    assert_eq!(s.buf[at].bg, theme::HOVER);
    s.left_click(s.spot("new.py"));
    assert!(s.at("new.py", true).is_some());
    s.sees("n = 1");
}

#[test]
fn a_branch_page_does_not_claim_uncommitted_changes() {
    let r = Repo::new();
    git(&r.root, &["switch", "-qc", "work"]);
    write(&r.root, "x.py", "x = 1\n");
    commit(&r.root, "작업");
    git(&r.root, &["switch", "-q", "main"]);
    write(&r.root, "mine.py", "m = 1\n");
    git(&r.root, &["update-ref", "refs/remotes/origin/far", "work"]);
    let mut s = Screen::open(&r.root);
    s.menu("diff");
    s.sees("1개 파일 +");
    s.click("mine.py");
    s.menu("Git");
    s.click("커밋 그래프");
    assert_eq!(s.color("origin/far", false).0, theme::REMOTE);
    s.click("  work  ");
    s.menu("diff");
    s.sees("1개 파일");
    s.misses("mine.py");
    s.click("x.py");
    s.sees("x = 1");
}

/// git에 올린 뒤 폴더에서만 되돌린 파일은 상태에는 나오지만 줄 수가 없다
#[test]
fn a_change_only_in_the_index_has_no_line_count() {
    let r = Repo::new();
    write(&r.root, "README.md", "# 올림\n");
    git(&r.root, &["add", "README.md"]);
    write(&r.root, "README.md", "# shop\n");
    let mut s = Screen::open(&r.root);
    s.menu_of("미커밋", 1);
    assert!(!row(&s, "README.md").contains('+'));
    s.click("README.md");
    s.sees("내용은 같고, 실행 권한이나 git에 올린 상태만 바뀌었습니다.");
}

/// 목록의 긴 이름은 가운데를 줄여 끝에서 갈리는 이름을 가려낸다. 커밋 제목은 끝을 줄인다
#[test]
fn long_names_keep_their_end() {
    let r = Repo::new();
    for end in ["approval", "refusal"] {
        write(&r.root, &format!("reject_sales_order_request_after_{end}.py"), "x = 1\n");
    }
    git(&r.root, &["switch", "-qc", "work"]);
    commit(&r.root, &format!("아주 길어서 {}다 들어가지 않는 커밋의 제목입니다", "넓은 곳에도 ".repeat(12)));
    let mut s = Screen::open(&r.root);
    s.menu("파일");
    for end in ["proval.py", "fusal.py"] {
        let l = s.list().into_iter().find(|l| l.contains(end)).unwrap_or_else(|| panic!("{}", s.text()));
        assert!(l.contains("reject_sales_order") && l.contains('…'), "{l}");
    }
    s.menu("Git");
    s.click("커밋 그래프");
    s.sees("아주 길어서");
    s.misses("제목입니다");
}
