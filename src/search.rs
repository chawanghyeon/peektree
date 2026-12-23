//! 코드 속 글자를 그대로, 대소문자만 가리지 않고 찾는다.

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
