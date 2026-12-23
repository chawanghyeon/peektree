//! 터미널을 준비하고, 입력과 읽은 결과를 받아 화면을 그린다.

use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen, SetTitle};
use crossterm::{cursor, execute, queue};
use peektree::app::{App, Msg};
use peektree::picture::{self, Pictures};
use peektree::{theme, ui, watch};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io::{IsTerminal, Write, stdout};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, Sender, channel};

const HELP: &str = "peektree: 워크트리마다 달라진 코드를 터미널에서 읽는 도구

쓰는 법: peektree [폴더]
  폴더를 주지 않으면 지금 폴더가 들어 있는 저장소를 엽니다.

  -h, --help     이 도움말
  -V, --version  판 번호";

/// 다 쓴 메모리를 운영체제에 바로 돌려준다. 기본 설정은 스레드마다 쥐고 있어 큰 저장소를 읽은 뒤에 줄지 않는다
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_back() {
    unsafe extern "C" {
        fn mallopt(what: i32, value: i32) -> i32;
    }
    // malloc.h의 M_ARENA_MAX, M_TRIM_THRESHOLD, M_MMAP_THRESHOLD
    for (what, value) in [(-8, 1), (-1, 128 * 1024), (-3, 128 * 1024)] {
        // SAFETY: 스레드를 만들기 전에 정해진 이름과 값만 넘긴다
        unsafe { mallopt(what, value) };
    }
}

fn main() -> ExitCode {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    give_back();
    let mut at = PathBuf::from(".");
    for a in std::env::args_os().skip(1) {
        match a.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            Some("-V" | "--version") => {
                println!("peektree {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            Some(o) if o.starts_with('-') => {
                eprintln!("모르는 옵션입니다: {o}\n\n{HELP}");
                return ExitCode::FAILURE;
            }
            _ => at = a.into(),
        }
    }
    if !stdout().is_terminal() {
        eprintln!("peektree는 터미널에서 실행해야 합니다");
        return ExitCode::FAILURE;
    }
    match start(&at) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn start(at: &Path) -> Result<(), String> {
    let (tx, rx) = channel();
    let app = App::open(at, tx.clone(), Some(watch::how))?;
    let r = run(app, &tx, &rx);
    leave();
    r.map_err(|e| format!("화면을 그리지 못했습니다: {e}"))
}

fn run(app: App, tx: &Sender<Msg>, rx: &Receiver<Msg>) -> std::io::Result<()> {
    std::panic::set_hook(on_panic(std::panic::take_hook()));
    terminal::enable_raw_mode()?;
    enter(&mut stdout(), &app.repo.name)?;
    let few = theme::few_colors(|k| std::env::var(k).ok());
    let pictures = if few { None } else { Pictures::new(&picture::ask(), picture::window_cell()) };
    if terminal::supports_keyboard_enhancement().unwrap_or(false) {
        execute!(stdout(), PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
    }
    let tx = tx.clone();
    std::thread::spawn(move || listen(&tx, crossterm::event::read));

    let mut term = Terminal::new(CrosstermBackend::new(std::io::BufWriter::with_capacity(1 << 16, stdout())))?;
    let mut ui = ui::Ui::new(few, cfg!(target_os = "macos").then_some(command_held as fn() -> bool));
    ui.pictures = pictures;
    play(app, ui, &mut term, rx)
}

/// 앱이 끝날 때까지 바뀐 것을 처리하고 그린다
fn play(
    mut app: App,
    mut ui: ui::Ui,
    term: &mut Terminal<CrosstermBackend<impl Write>>,
    rx: &Receiver<Msg>,
) -> std::io::Result<()> {
    let mut draw = true;
    loop {
        // 시간이 지나 사라질 것을 먼저 지우고 그린다
        let rest = app.tick();
        if draw || app.stale {
            // 한 번에 바뀌게 해 깜박임을 막는다
            queue!(term.backend_mut(), terminal::BeginSynchronizedUpdate)?;
            term.autoresize()?;
            if let Some(p) = &mut ui.pictures {
                p.fit(picture::window_cell());
            }
            let at = ui.draw(&mut app, term.get_frame().buffer_mut());
            // 자리 글자가 나가기 전에 그림이 가 있어야 한다
            if let Some(p) = &mut ui.pictures {
                queue!(term.backend_mut(), crossterm::style::Print(p.take()))?;
            }
            queue!(term.backend_mut(), crossterm::style::Print(std::mem::take(&mut app.print)))?;
            term.apply_buffer_with_cursor(at.map(Into::into))?;
            queue!(term.backend_mut(), terminal::EndSynchronizedUpdate)?;
            Write::flush(term.backend_mut())?;
        }
        draw = false;
        let mut next = match rx.recv_timeout(rest) {
            Ok(m) => Some(m),
            // 보내는 쪽은 앱이 들고 있으므로 끊기지 않는다. 시간이 되어 깨어난 것이므로
            // “방금” 같은 글자가 바뀌도록 목록을 다시 만든다
            Err(_) => {
                app.stale = true;
                None
            }
        };
        // 쌓인 것을 모두 처리하고 한 번만 그린다
        while let Some(m) = next {
            match m {
                Msg::Input(e) => draw |= ui.event(&mut app, e),
                Msg::Dirty(d) => app.dirty(d),
                Msg::Done(f) => {
                    f(&mut app);
                    draw = true;
                }
            }
            next = rx.try_recv().ok();
        }
        if app.quit {
            return Ok(());
        }
    }
}

/// 터미널을 화면 전체로 쓰고 마우스와 붙여 넣기를 받는다
fn enter(w: &mut impl Write, name: &str) -> std::io::Result<()> {
    let title = SetTitle(format!("peektree {name}"));
    execute!(w, EnterAlternateScreen, EnableMouseCapture, EnableBracketedPaste, title)
}

/// 입력을 앱에 넘긴다. 창이 닫혀 더 읽을 수 없으면 앱을 끝낸다
fn listen(tx: &Sender<Msg>, mut read: impl FnMut() -> std::io::Result<Event>) {
    while let Ok(e) = read() {
        if tx.send(Msg::Input(e)).is_err() {
            return;
        }
    }
    // 앱이 먼저 끝났으면 받을 곳이 없다
    let _ = tx.send(Msg::Done(Box::new(|app| app.quit = true)));
}

type Hook = Box<dyn Fn(&std::panic::PanicHookInfo) + Send + Sync>;

/// 화면을 그리는 스레드에서 난 오류만 터미널을 되돌리고 보여 준다.
/// 뒤에서 읽다가 난 오류는 앱이 알려 주므로 화면 위에 덮어쓰지 않는다
fn on_panic(hook: Hook) -> Hook {
    let main = std::thread::current().id();
    Box::new(move |i| {
        if std::thread::current().id() == main {
            leave();
            hook(i);
        }
    })
}

/// 터미널을 쓰기 전 상태로 되돌린다
fn leave() {
    // Windows는 이 명령을 못 한다고 답하므로 따로 보낸다. 함께 보내면 뒤의 것까지 나가지 않는다
    let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    // 창이 이미 닫혔으면 되돌릴 것이 없다
    let _ = execute!(stdout(), DisableBracketedPaste, DisableMouseCapture, LeaveAlternateScreen, cursor::Show);
    let _ = terminal::disable_raw_mode();
}

/// 터미널은 클릭할 때 Cmd가 눌렸는지 알려 주지 않으므로 macOS에 물어본다
#[cfg(target_os = "macos")]
fn command_held() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceFlagsState(state: i32) -> u64;
    }
    const COMBINED: i32 = 0;
    const COMMAND: u64 = 0x10_0000;
    // SAFETY: 인자 하나를 값으로 받아 지금 눌린 키의 비트만 돌려주는 함수다
    unsafe { CGEventSourceFlagsState(COMBINED) & COMMAND != 0 }
}

#[cfg(not(target_os = "macos"))]
fn command_held() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;
    use ratatui::{TerminalOptions, Viewport};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn a_closed_window_ends_the_app() {
        let d = tempfile::tempdir().unwrap();
        let init = std::process::Command::new("git").args(["init", "-q"]).current_dir(d.path()).status();
        assert!(init.unwrap().success());
        let (tx, rx) = channel();
        let mut n = 0;
        listen(&tx, || {
            n += 1;
            if n == 1 { Ok(Event::FocusGained) } else { Err(std::io::ErrorKind::BrokenPipe.into()) }
        });
        assert!(matches!(rx.recv(), Ok(Msg::Input(Event::FocusGained))));
        let Ok(Msg::Done(f)) = rx.recv() else { panic!("끝내라는 말이 없음") };
        let mut app = App::open(d.path(), tx.clone(), None).unwrap();
        f(&mut app);
        assert!(app.quit);
        // 앱이 먼저 끝나면 더 읽지 않는다
        drop(rx);
        let mut n = 0;
        listen(&tx, || {
            n += 1;
            Ok(Event::FocusGained)
        });
        assert_eq!(n, 1);
    }

    #[test]
    fn a_screen_that_cannot_be_written_is_an_error() {
        struct Closed;
        impl Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
        }
        assert!(Closed.flush().is_err());
        assert!(enter(&mut Closed, "shop").is_err());
    }

    /// 아무 일이 없어도 “방금”이 “1분 전”으로 바뀐다
    #[test]
    fn times_move_on_without_a_key() {
        #[derive(Clone, Default)]
        struct Out(Arc<Mutex<Vec<u8>>>);
        impl Write for Out {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend(b);
                Ok(b.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let d = tempfile::tempdir().unwrap();
        let init = std::process::Command::new("git").args(["init", "-q"]).current_dir(d.path()).status();
        assert!(init.unwrap().success());
        let who = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"];
        let first = ["commit", "-qm", "first", "--allow-empty"];
        let commit = std::process::Command::new("git").args(who).args(first).current_dir(d.path()).status();
        assert!(commit.unwrap().success());
        let f = std::fs::File::create(d.path().join("born.py")).unwrap();
        f.set_modified(std::time::SystemTime::now() - Duration::from_secs(57)).unwrap();
        let (tx, rx) = channel();
        let mut app = App::open(d.path(), tx.clone(), None).unwrap();
        app.idle = Duration::from_millis(50);
        // 시간은 커밋 그래프에 나온다
        app.act(peektree::app::Act::Fold("g".into()));
        let out = Out::default();
        let seen = out.clone();
        let user = std::thread::spawn(move || {
            let has = |t| String::from_utf8_lossy(&seen.0.lock().unwrap()).contains(t);
            let until = |t| {
                let end = Instant::now() + Duration::from_secs(30);
                while !has(t) && Instant::now() < end {
                    std::thread::sleep(Duration::from_millis(10));
                }
                has(t)
            };
            let first = until('방') && !has('분');
            let ok = first && until('분');
            tx.send(Msg::Done(Box::new(|app| app.quit = true))).unwrap();
            ok
        });
        let area = Viewport::Fixed(Rect::new(0, 0, 160, 40));
        let mut term = Terminal::with_options(CrosstermBackend::new(out), TerminalOptions { viewport: area }).unwrap();
        play(app, ui::Ui::default(), &mut term, &rx).unwrap();
        assert!(user.join().unwrap(), "글자가 바뀌지 않음");
    }

    /// 뒤에서 난 오류를 화면 위에 덮어쓰지 않는다
    #[test]
    fn only_a_panic_while_drawing_is_printed() {
        let n = Arc::new(AtomicUsize::new(0));
        let m = n.clone();
        let old = std::panic::take_hook();
        std::panic::set_hook(on_panic(Box::new(move |_| {
            m.fetch_add(1, Ordering::SeqCst);
        })));
        let other = std::thread::spawn(|| panic!("뒤에서 난 오류")).join().is_err();
        let behind = n.load(Ordering::SeqCst);
        let here = std::panic::catch_unwind(|| panic!("그리다 난 오류")).is_err();
        std::panic::set_hook(old);
        assert!(other && here);
        assert_eq!((behind, n.load(Ordering::SeqCst)), (0, 1));
    }
}
