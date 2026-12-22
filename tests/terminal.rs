//! 진짜 터미널처럼 만든 창에서 프로그램을 켜고 끈다.

mod common;
use common::Repo;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

#[test]
fn a_click_works_and_quitting_gives_the_terminal_back() {
    let r = Repo::new();
    let size = PtySize { rows: 40, cols: 160, pixel_width: 0, pixel_height: 0 };
    let pty = native_pty_system().openpty(size).unwrap();
    let mut c = CommandBuilder::new(env!("CARGO_BIN_EXE_peektree"));
    c.arg(&r.root);
    c.env("TERM", "xterm-256color");
    let mut child = pty.slave.spawn_command(c).unwrap();
    drop(pty.slave);
    let (mut from, mut to) = (pty.master.try_clone_reader().unwrap(), pty.master.take_writer().unwrap());
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut b = [0; 1 << 16];
        while let Ok(n @ 1..) = from.read(&mut b) {
            if tx.send(b[..n].to_vec()).is_err() {
                return;
            }
        }
    });
    let mut out = String::new();
    let (mut click, mut quit) = (false, false);
    let end = Instant::now() + Duration::from_secs(20);
    while !out.contains("\x1b[?1049l") && Instant::now() < end {
        let Ok(b) = rx.recv_timeout(Duration::from_millis(100)) else { continue };
        let s = String::from_utf8_lossy(&b).into_owned();
        // 터미널이 해야 할 답: 커서 자리와 터미널의 종류
        if s.contains("\x1b[6n") {
            to.write_all(b"\x1b[1;1R").unwrap();
        }
        if s.contains("\x1b[c") {
            to.write_all(b"\x1b[?62c").unwrap();
        }
        out += &s;
        if !click && out.contains("Git") {
            // “전체 파일” 메뉴를 누르고 뗀다
            click = true;
            to.write_all(b"\x1b[<0;11;3M\x1b[<0;11;3m").unwrap();
        }
        if !quit && out.contains("README.md") {
            quit = true;
            to.write_all(b"q").unwrap();
        }
    }
    assert!(quit, "누른 메뉴가 나오지 않음\n{out:?}");
    assert!(out.contains("\x1b[?1049h") && out.contains("\x1b[?1049l"), "끝낸 뒤에도 다른 화면에 남음\n{out:?}");
    let end = Instant::now() + Duration::from_secs(10);
    let done = loop {
        match child.try_wait().unwrap() {
            Some(s) => break s,
            None if Instant::now() > end => panic!("끝나지 않음"),
            None => std::thread::sleep(Duration::from_millis(50)),
        }
    };
    assert!(done.success());
}
