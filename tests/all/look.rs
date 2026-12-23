//! 실제 저장소의 화면을 HTML로 남긴다. `PEEK_REPO`와 `PEEK_OUT`을 줄 때만 돈다.

mod common;
use common::Screen;
use crossterm::event::{KeyCode, KeyModifiers};

#[test]
fn save_screens() {
    let (Ok(repo), Ok(out)) = (std::env::var("PEEK_REPO"), std::env::var("PEEK_OUT")) else { return };
    let start = std::time::Instant::now();
    let mut s = Screen::sized(repo.as_ref(), 180, 48, false);
    println!("열기 {:?}", start.elapsed());
    let mut n = 0;
    let mut last = std::time::Instant::now();
    let mut save = |s: &Screen, name: &str| {
        println!("{name} {:?}", last.elapsed());
        n += 1;
        std::fs::write(format!("{out}/{n}-{name}.html"), s.html()).unwrap();
        last = std::time::Instant::now();
    };
    save(&s, "git");
    s.click("커밋 그래프");
    s.wheel(true, 3, true);
    save(&s, "graph");
    s.wheel(true, 300, true);
    s.click("agent-");
    save(&s, "files");
    s.key(KeyCode::Char('4'), KeyModifiers::NONE);
    save(&s, "changes");
    s.click(".py");
    save(&s, "diff");
    s.key(KeyCode::Char('3'), KeyModifiers::NONE);
    save(&s, "all");
    s.key(KeyCode::Char('5'), KeyModifiers::NONE);
    save(&s, "commits");
    s.key(KeyCode::Char('p'), KeyModifiers::CONTROL);
    s.typed("astutil");
    save(&s, "find");
    s.key(KeyCode::Enter, KeyModifiers::NONE);
    save(&s, "found");
    s.jump("error_at");
    save(&s, "definition");
    s.jump("error_at(");
    save(&s, "uses");
}
