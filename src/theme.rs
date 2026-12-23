//! VS Code Dark+에 맞춘 색

use crate::text::Tok;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};

const fn rgb(c: u32) -> Color {
    Color::Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

pub const BG: Color = rgb(0x1e1e1e);
pub const SIDE: Color = rgb(0x252526);
pub const INK: Color = rgb(0xcccccc);
pub const CODE: Color = rgb(0xd4d4d4);
pub const STRONG: Color = rgb(0xffffff);
pub const SOFT: Color = rgb(0x9d9d9d);
pub const DIM: Color = rgb(0x858585);
pub const OFF: Color = rgb(0x5a5a5a);
pub const LINE: Color = rgb(0x454545);
pub const GUIDE: Color = rgb(0x404040);
pub const ON: Color = rgb(0x37373d);
pub const BAND: Color = rgb(0x303031);
pub const HOVER: Color = rgb(0x2a2d2e);
pub const POINTER: Color = rgb(0x4fc1ff);
pub const MATCH: Color = rgb(0x2aaaff);
pub const LINK: Color = rgb(0x4e94ce);
pub const MODIFIED: Color = rgb(0xe2c08d);
pub const ADDED: Color = rgb(0x73c991);
pub const DELETED: Color = rgb(0xf48771);
pub const ADD_BG: Color = rgb(0x2b3a2a);
pub const DEL_BG: Color = rgb(0x4b2526);
/// 바뀐 줄에서 달라진 글자의 바탕
pub const ADD_HOT: Color = rgb(0x2f7436);
pub const DEL_HOT: Color = rgb(0x843638);
pub const NONE_BG: Color = rgb(0x232323);
pub const HIT_BG: Color = rgb(0x3a3d41);
pub const HEAD_BG: Color = rgb(0x333333);
pub const FRESH: Color = rgb(0x4d4a2f);
pub const REMOTE: Color = rgb(0xc586c0);
pub const THUMB: Color = rgb(0x424242);

pub fn fg(c: Color) -> Style {
    Style::new().fg(c)
}

pub fn bold(c: Color) -> Style {
    fg(c).add_modifier(Modifier::BOLD)
}

pub fn lane(i: u8) -> Color {
    [rgb(0x4ec9b0), rgb(0xc586c0), rgb(0xdcdcaa), rgb(0x569cd6), DIM][i as usize % 5]
}

pub fn tok(t: Tok) -> Style {
    match t {
        Tok::Plain => fg(CODE),
        Tok::Variable => fg(rgb(0x9cdcfe)),
        Tok::Parameter => fg(rgb(0xadbac7)),
        Tok::Myself => fg(rgb(0xf69d50)).add_modifier(Modifier::ITALIC),
        Tok::Function => fg(rgb(0xdcdcaa)),
        Tok::Builtin => fg(rgb(0x6cb6ff)),
        Tok::Type => fg(rgb(0x4ec9b0)),
        Tok::Constant => bold(rgb(0x4fc1ff)),
        Tok::Keyword => fg(rgb(0x569cd6)),
        Tok::Control => fg(rgb(0xc586c0)),
        Tok::String => fg(rgb(0xce9178)),
        Tok::Escape => fg(rgb(0xd7ba7d)),
        Tok::Number => fg(rgb(0xb5cea8)),
        Tok::Comment => fg(rgb(0x6a9955)),
        Tok::Bracket0 => fg(rgb(0xffd700)),
        Tok::Bracket1 => fg(rgb(0xda70d6)),
        Tok::Bracket2 => fg(rgb(0x179fff)),
        Tok::Title => bold(rgb(0x569cd6)),
    }
}

/// 1677만 색을 그리지 못하는 터미널인지
pub fn few_colors(env: impl Fn(&str) -> Option<String>) -> bool {
    if matches!(env("COLORTERM").as_deref(), Some("truecolor" | "24bit")) {
        return false;
    }
    // macOS 26부터 기본 터미널도 모든 색을 그린다. 그 전 판의 번호는 460보다 작다
    if env("TERM_PROGRAM").as_deref() == Some("Apple_Terminal") {
        let v = env("TERM_PROGRAM_VERSION").and_then(|v| v.split('.').next()?.parse::<u32>().ok());
        return v.is_none_or(|v| v < 460);
    }
    env("TERM").as_deref() == Some("linux")
}

/// 색을 256가지로 줄인다
pub fn reduce(buf: &mut Buffer) {
    for c in &mut buf.content {
        c.fg = near(c.fg);
        c.bg = near(c.bg);
    }
}

fn near(c: Color) -> Color {
    let Color::Rgb(r, g, b) = c else { return c };
    let (lo, hi) = (r.min(g).min(b), r.max(g).max(b));
    if hi - lo < 12 {
        // 회색 24단계
        return Color::Indexed(232 + ((r as u16).saturating_sub(8) / 10).min(23) as u8);
    }
    let q = |v: u8| {
        if v < 48 {
            0
        } else if v < 115 {
            1
        } else {
            (v - 35) / 40
        }
    };
    Color::Indexed(16 + 36 * q(r) + 6 * q(g) + q(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_mac_terminal_gets_fewer_colors() {
        let env = |v: &'static str| {
            move |k: &str| match k {
                "TERM_PROGRAM" => Some("Apple_Terminal".to_string()),
                "TERM_PROGRAM_VERSION" => Some(v.to_string()),
                _ => None,
            }
        };
        assert!(few_colors(env("455.1")));
        assert!(!few_colors(env("488.9")));
        assert!(!few_colors(|_| None));
        assert_eq!(near(BG), Color::Indexed(234));
    }

    #[test]
    fn a_plain_linux_console_gets_fewer_colors() {
        assert!(few_colors(|k| (k == "TERM").then(|| "linux".into())));
        assert!(!few_colors(|k| (k == "COLORTERM").then(|| "truecolor".into())));
    }

    #[test]
    fn reduced_colors_stay_close() {
        // 256색 가운데 가장 가까운 번호
        for (c, want) in
            [(0xff0000, 196), (0x00ff00, 46), (0x0000ff, 21), (0x4ec9b0, 79), (0xffffff, 255), (0x000000, 232)]
        {
            assert_eq!(near(rgb(c)), Color::Indexed(want), "{c:06x}");
        }
        assert_eq!(near(Color::Reset), Color::Reset);
    }
}
