//! 클립보드에 글자를 넣는다. 운영체제의 프로그램을 쓰고, 없는 곳에서는 터미널에 맡긴다.

use crate::git::Res;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Debug, PartialEq)]
enum Way {
    /// macOS. 기본 터미널은 OSC 52를 모른다
    Pbcopy,
    /// Windows와 WSL
    Clip,
    /// 터미널에 보내는 OSC 52. 원격으로 접속해도 쓰는 사람의 클립보드에 들어간다
    Terminal,
}

/// `kernel`은 리눅스 커널의 이름이다. WSL이면 microsoft가 들어 있다
fn way(os: &str, kernel: &str) -> Way {
    match os {
        "macos" => Way::Pbcopy,
        "windows" => Way::Clip,
        _ if kernel.to_lowercase().contains("microsoft") => Way::Clip,
        _ => Way::Terminal,
    }
}

/// 클립보드에 넣는다. 터미널에 맡길 때는 터미널에 보낼 글자를 답한다
pub fn copy(t: &str) -> Res<Option<String>> {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    match tool(&way(std::env::consts::OS, &kernel), t) {
        Some((mut c, b)) => feed(&mut c, b.as_bytes()).map(|()| None),
        None => Ok(Some(format!("\x1b]52;c;{}\x07", STANDARD.encode(t)))),
    }
}

/// 켤 프로그램과 거기에 넣어 줄 글자
fn tool<'a>(way: &Way, t: &'a str) -> Option<(Command, &'a str)> {
    match way {
        Way::Pbcopy => {
            let mut c = Command::new("pbcopy");
            // 언어 설정이 UTF-8이 아니면 한글이 깨진다
            c.env("LC_ALL", "en_US.UTF-8");
            Some((c, t))
        }
        Way::Clip if t.is_ascii() => Some((Command::new("clip.exe"), t)),
        // clip.exe는 글자의 방식을 어림잡아 “한:4”처럼 짧은 한글을 깨뜨린다
        Way::Clip => {
            let mut c = Command::new("powershell.exe");
            let text =
                format!("[Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('{}'))", STANDARD.encode(t));
            c.args(["-NoProfile", "-NonInteractive", "-Command", &format!("Set-Clipboard -Value ({text})")]);
            Some((c, ""))
        }
        Way::Terminal => None,
    }
}

/// 프로그램을 켜 글자를 넣어 준다
fn feed(c: &mut Command, b: &[u8]) -> Res<()> {
    let name = c.get_program().to_string_lossy().into_owned();
    // 쓰고 있는 콘솔의 제목과 설정을 건드리지 못하게 한다
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(c, 0x0800_0000);
    let mut run = || {
        let mut p = c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
        // 다 읽지 않고 끝났으면 종료 코드가 알려 준다
        let _ = p.stdin.take().map(|mut i| i.write_all(b));
        p.wait()
    };
    match run() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err(format!("{name} 프로그램이 실패했습니다")),
        Err(e) => Err(format!("{name} 프로그램을 켜지 못했습니다: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_system_has_its_way() {
        for (os, kernel, want) in [
            ("macos", "", Way::Pbcopy),
            ("windows", "", Way::Clip),
            ("linux", "5.15.167.4-microsoft-standard-WSL2\n", Way::Clip),
            ("linux", "4.4.0-19041-Microsoft\n", Way::Clip),
            ("linux", "6.8.0-45-generic\n", Way::Terminal),
            ("freebsd", "", Way::Terminal),
        ] {
            assert_eq!(way(os, kernel), want, "{os} {kernel}");
        }
    }

    #[test]
    fn each_way_gets_the_text_unbroken() {
        let of = |w: Way, t: &str| {
            let (c, b) = tool(&w, t)?;
            let args: Vec<_> = c.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            Some((c.get_program().to_string_lossy().into_owned(), args.join(" "), b.to_string()))
        };
        let (none, t) = (String::new(), "안.py:4");
        assert_eq!(of(Way::Pbcopy, t), Some(("pbcopy".into(), none.clone(), t.into())));
        assert_eq!(of(Way::Clip, "a.py:4"), Some(("clip.exe".into(), none, "a.py:4".into())));
        let (name, args, _) = of(Way::Clip, t).unwrap();
        assert_eq!(name, "powershell.exe");
        assert!(args.contains("'7JWILnB5OjQ='"), "{args}");
        assert_eq!(of(Way::Terminal, t), None);
    }

    #[test]
    fn a_program_that_fails_says_so() {
        let git = |a: &[&str], b: &[u8]| feed(Command::new("git").args(a), b);
        assert_eq!(git(&["hash-object", "--stdin"], b"a"), Ok(()));
        // 읽지 않고 끝나는 프로그램에 많이 넣어도 멈추지 않는다
        assert_eq!(git(&["--nope"], &vec![b'a'; 1 << 20]), Err("git 프로그램이 실패했습니다".into()));
        let e = feed(&mut Command::new("no-such-clip"), b"").unwrap_err();
        assert!(e.starts_with("no-such-clip 프로그램을 켜지 못했습니다: "), "{e}");
    }
}
