//! 터미널을 준비하고, 입력과 읽은 결과를 받아 화면을 그린다.

use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen, SetTitle};
use crossterm::{cursor, execute, queue};
use peektree::app::{App, Msg};
use peektree::{theme, ui, watch};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use std::io::{IsTerminal, Write, stdout};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, channel};

const HELP: &str = "peektree: 워크트리마다 달라진 코드를 터미널에서 읽는 도구

쓰는 법: peektree [폴더]
  폴더를 주지 않으면 지금 폴더가 들어 있는 저장소를 엽니다.

  -h, --help     이 도움말
  -V, --version  판 번호";

fn main() -> ExitCode {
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

fn run(mut app: App, tx: &std::sync::mpsc::Sender<Msg>, rx: &Receiver<Msg>) -> std::io::Result<()> {
    std::panic::set_hook(on_panic(std::panic::take_hook()));
    terminal::enable_raw_mode()?;
    execute!(
        stdout(),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste,
        SetTitle(format!("peektree {}", app.repo.name))
    )?;
    if terminal::supports_keyboard_enhancement().unwrap_or(false) {
        execute!(stdout(), PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
    }
    let tx = tx.clone();
    std::thread::spawn(move || {
        while let Ok(e) = crossterm::event::read() {
            if tx.send(Msg::Input(e)).is_err() {
                return;
            }
        }
        // 창이 닫혀 더 읽을 수 없으면 끝낸다
        let _ = tx.send(Msg::Done(Box::new(|app| app.quit = true)));
    });

    let mut term = Terminal::new(CrosstermBackend::new(std::io::BufWriter::with_capacity(1 << 16, stdout())))?;
    let mut ui = ui::Ui::new(
        theme::few_colors(|k| std::env::var(k).ok()),
        cfg!(target_os = "macos").then_some(command_held as fn() -> bool),
    );
    let mut draw = true;
    loop {
        if draw {
            // 한 번에 바뀌게 해 깜박임을 막는다
            queue!(term.backend_mut(), terminal::BeginSynchronizedUpdate)?;
            term.draw(|f| {
                if let Some(at) = ui.draw(&mut app, f.buffer_mut()) {
                    f.set_cursor_position(at);
                }
            })?;
            queue!(term.backend_mut(), terminal::EndSynchronizedUpdate)?;
            Write::flush(term.backend_mut())?;
        }
        draw = false;
        let mut next = match rx.recv_timeout(app.tick()) {
            Ok(m) => Some(m),
            // 보내는 쪽은 앱이 들고 있으므로 끊기지 않는다. 시간이 되어 깨어난 것이다
            Err(_) => {
                draw = true;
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
