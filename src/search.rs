//! 코드 속 글자를 그대로, 대소문자만 가리지 않고 찾는다.

use crate::app::{UseRow, Uses};
use crate::git::Res;
use crate::lsp::Place;
use crate::store::{Files, Store};
use crate::text::Text;
use std::path::Path;

/// 대소문자를 없앤 글자. 찾은 자리가 원래 글자의 자리와 같도록, 바꾸면 길이가 달라지는 글자는 그대로 둔다
fn fold(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    let low = |c: char| {
        let mut l = c.to_lowercase();
        let one = l.next().filter(|x| l.len() == 0 && x.len_utf8() == c.len_utf8());
        one.unwrap_or(c)
    };
    s.chars().map(low).collect()
}

/// 맞은 곳마다 시작하는 위치. 맞은 글자의 길이는 `query`와 같다
pub fn find(text: &str, query: &str) -> Vec<usize> {
    if query.is_empty() {
        return vec![];
    }
    fold(text).match_indices(&fold(query)).map(|m| m.0).collect()
}

/// 이만큼 찾으면 멈춘다. 더 있어도 눈으로 훑을 수 없다
const MANY: usize = 5000;
/// 긴 줄에서 맞은 곳의 앞뒤로 남기는 바이트. 창에 보이는 폭보다 넉넉하다
const NEAR: usize = 300;

/// 여러 파일에서 찾아 파일별로 늘어놓는다. 뒤의 값은 너무 많아 멈췄는지다.
/// `stop`이 참을 답하면 더 읽지 않는다
pub fn sweep(store: &Store, dir: &Path, files: &Files, query: &str, stop: impl Fn() -> bool) -> Res<(Uses, bool)> {
    let mut u = Uses { word: query.into(), pick: 1, ..Uses::default() };
    let mut more = false;
    for (path, hash) in Store::list(dir, files)? {
        if stop() || more {
            break;
        }
        let Some(src) = store.words(dir, &path, hash.as_deref()) else { continue };
        let mut hits = find(&src, query);
        more = u.count + hits.len() > MANY;
        hits.truncate(MANY - u.count);
        if hits.is_empty() {
            continue;
        }
        (u.count, u.files) = (u.count + hits.len(), u.files + 1);
        u.rows.push(UseRow::File(path.clone(), hits.len()));
        let t = Text::new(src);
        u.rows.extend(hits.into_iter().map(|at| line(&t, &path, at, query.len())));
    }
    Ok((u, more))
}

/// 목록의 한 줄. 긴 줄은 맞은 곳의 앞뒤만 남기고, 칸도 남긴 글자에서 센다
fn line(t: &Text, path: &str, at: usize, len: usize) -> UseRow {
    let line = t.line_of(at);
    let (all, at) = (t.line(line), at - t.start(line));
    let from = all.floor_char_boundary(at.saturating_sub(NEAR));
    let to = all.ceil_char_boundary((at + len + NEAR).min(all.len()));
    let col = at - from;
    let place = Place { path: path.into(), line: line as u32, col: col as u32, end: (col + len) as u32 };
    UseRow::Line { place, text: all[from..to].into() }
}
