//! 폴더와 파일 이름에 맞는 그림을 고른다. 그림과 이름표는 Material Icon Theme 5.41.0에서
//! `icons/make.py`로 만들었다. 라이선스는 `icons/LICENSE`에 있다. 메뉴와 Git 목록의 선 그림은
//! 직접 그린 것이고 `icons/lines.py`로 만들었다.

use std::collections::HashMap;
use std::sync::LazyLock;

static IMAGES: &[u8] = include_bytes!("icons/images.bin");
static LINES: &[u8] = include_bytes!("icons/lines.bin");

/// 몇 번째 그림인지
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Icon(u16);

struct Image {
    /// 그림을 못 그릴 때 쓰는 글자
    emoji: &'static str,
    rgba: &'static [u8],
    /// 한 변의 픽셀 수
    size: usize,
    /// 차지하는 글자 칸과 줄의 수
    cells: (u16, u16),
}

#[derive(Default)]
struct Theme {
    images: Vec<Image>,
    icons: HashMap<&'static str, Icon>,
    names: HashMap<&'static str, Icon>,
    ends: HashMap<&'static str, Icon>,
    /// 닫힌 그림과 펼친 그림
    folders: HashMap<&'static str, [Icon; 2]>,
    lines: HashMap<&'static str, Icon>,
}

static THEME: LazyLock<Theme> = LazyLock::new(|| {
    let mut t = Theme::default();
    let mut rest = IMAGES;
    for l in include_str!("icons/names.txt").lines() {
        let mut l = l.split('\t');
        let (kind, icon) = (l.next().unwrap(), l.next().unwrap());
        if kind == "icon" {
            let (rgba, more) = rest.split_at(l.next().unwrap().parse().unwrap());
            rest = more;
            t.icons.insert(icon, Icon(t.images.len() as u16));
            t.images.push(Image { emoji: emoji(icon), rgba, size: 40, cells: (2, 1) });
            continue;
        }
        let shut = t.icons[icon];
        match kind {
            "name" => t.names.extend(l.map(|n| (n, shut))),
            "end" => t.ends.extend(l.map(|n| (n, shut))),
            _ => {
                let open = t.icons[format!("{icon}-open").as_str()];
                t.folders.extend(l.map(|n| (n, [shut, open])));
            }
        }
    }
    let mut rest = LINES;
    for l in include_str!("icons/lines.txt").lines() {
        let (name, n) = l.split_once('\t').unwrap();
        let (rgba, more) = rest.split_at(n.parse().unwrap());
        rest = more;
        t.lines.insert(name, Icon(t.images.len() as u16));
        let cells = if name.starts_with("menu-") { (4, 2) } else { (2, 1) };
        t.images.push(Image { emoji: "", rgba, size: 80, cells });
    }
    t
});

impl Icon {
    /// 두 칸짜리 이모지
    pub fn emoji(self) -> &'static str {
        THEME.images[self.0 as usize].emoji
    }

    /// zlib으로 줄인 RGBA 픽셀
    pub fn packed(self) -> &'static [u8] {
        THEME.images[self.0 as usize].rgba
    }

    /// 그림 한 변의 픽셀 수
    pub fn size(self) -> usize {
        THEME.images[self.0 as usize].size
    }

    /// 차지하는 글자 칸과 줄의 수
    pub fn cells(self) -> (u16, u16) {
        THEME.images[self.0 as usize].cells
    }

    pub fn id(self) -> u16 {
        self.0
    }
}

/// 그림 이름에 맞는 이모지. 어느 터미널에서나 두 칸이 되도록 뒤에 모양을 고르는 글자가 붙지 않는 것만 쓴다
fn emoji(icon: &str) -> &'static str {
    match icon {
        "python" | "jupyter" => "🐍",
        "rust" => "🦀",
        "java" | "jar" | "javaclass" => "☕",
        "ruby" | "gemfile" => "💎",
        "php" => "🐘",
        "docker" => "🐳",
        "html" | "http" => "🌐",
        "css" | "sass" | "less" | "stylus" | "postcss" | "tailwindcss" => "🎨",
        "test-js" | "test-jsx" | "test-ts" | "jest" | "vitest" | "playwright" | "cypress" => "🧪",
        "console" | "command" | "powershell" => "💻",
        "database" | "prisma" => "💾",
        "table" => "📊",
        "image" | "svg" | "favicon" => "🌄",
        "video" => "🎬",
        "audio" => "🎵",
        "font" => "🔤",
        "zip" => "📦",
        "pdf" => "📕",
        "log" => "📋",
        "key" | "certificate" => "🔑",
        "lock" => "🔒",
        "license" => "📜",
        "markdown" | "mdx" | "readme" | "claude" | "gemini-ai" | "changelog" | "contributing" | "architecture"
        | "todo" | "document" | "word" | "asciidoc" => "📝",
        "git" | "makefile" | "cmake" | "just" | "toml" | "yaml" | "json" | "xml" | "settings" | "python-misc"
        | "editorconfig" | "tsconfig" | "jsconfig" | "nodejs" | "npm" | "pnpm" | "yarn" | "uv" | "ruff" | "poetry"
        | "eslint" | "prettier" | "pre-commit" | "tune" | "vite" | "webpack" | "go-mod" | "gradle" => "🔧",
        _ if !icon.starts_with("folder") => "📄",
        _ if icon.ends_with("-open") => "📂",
        _ => "📁",
    }
}

/// 이름과, 바로 위 폴더까지 붙인 이름
fn tail(p: &str) -> (&str, &str) {
    let mut cuts = p.rmatch_indices('/').map(|x| x.0 + 1);
    let name = cuts.next().unwrap_or(0);
    (&p[name..], &p[cuts.next().unwrap_or(0)..])
}

/// 이름 전체로 찾고, 없으면 긴 확장자부터 찾는다
pub fn file(path: &str) -> Icon {
    let t = &*THEME;
    let p = path.to_lowercase();
    let (name, near) = tail(&p);
    let end = || name.match_indices('.').find_map(|(i, _)| t.ends.get(&name[i + 1..]));
    *t.names.get(near).or_else(|| t.names.get(name)).or_else(end).unwrap_or(&t.icons["file"])
}

pub fn folder(path: &str, open: bool) -> Icon {
    let t = &*THEME;
    let p = path.to_lowercase();
    let (name, near) = tail(&p);
    let two = t.folders.get(near).or_else(|| t.folders.get(name)).copied();
    two.unwrap_or_else(|| [t.icons["folder"], t.icons["folder-open"]])[usize::from(open)]
}

/// 메뉴와 Git 목록의 선 그림. 이름은 `icons/lines.py`에 있다
pub fn line(name: &str) -> Icon {
    THEME.lines[name]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(i: Icon) -> &'static str {
        THEME.icons.iter().find(|x| *x.1 == i).unwrap().0
    }

    #[test]
    fn names_find_the_same_icons_as_the_theme() {
        for (path, want) in [
            ("a/b.py", "python"),
            ("a/B.PY", "python"),
            ("Dockerfile", "docker"),
            ("x/README.md", "readme"),
            ("x/other.md", "markdown"),
            ("a.ts", "typescript"),
            ("a.test.ts", "test-ts"),
            (".gitignore", "git"),
            ("strange", "file"),
            ("strange.zzz", "file"),
        ] {
            assert_eq!(named(file(path)), want, "{path}");
        }
        assert_eq!(named(folder("a/src", false)), "folder-src");
        assert_eq!(named(folder("a/src", true)), "folder-src-open");
        assert_eq!(named(folder("strange", false)), "folder");
        assert_eq!(named(folder("strange", true)), "folder-open");
    }

    #[test]
    fn every_emoji_fills_two_cells() {
        for (name, i) in &THEME.icons {
            let e = i.emoji();
            assert_eq!((crate::text::width(e), e.chars().count()), (2, 1), "{name}");
        }
    }

    #[test]
    fn every_image_can_be_read() {
        let mut used = 0;
        for i in &THEME.images {
            used += i.rgba.len();
            let px = miniz_oxide::inflate::decompress_to_vec_zlib(i.rgba).unwrap();
            assert_eq!(px.len(), i.size * i.size * 4);
            assert!(i.rgba.len() <= 3072, "kitty에 한 번에 보낼 수 없음");
        }
        assert_eq!(used, IMAGES.len() + LINES.len(), "그림과 이름표가 맞지 않음");
    }
}
