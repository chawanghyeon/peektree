//! 커밋 그래프를 글자로 그린다. 워크트리와 stash는 시작한 커밋에 가지로 붙이고, 갈라지지 않는 구간은 한 줄로 접는다.

use crate::git::Commit;
use std::collections::{HashMap, HashSet};

/// 같은 커밋에서 시작한 워크트리가 이보다 많으면 최근 것만 보여 준다
const LEAVES: usize = 3;

/// 그래프의 줄기 색. 0부터 3까지는 줄기마다 돌아가고 4는 워크트리와 stash의 가지다.
pub const BRANCH: u8 = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// 고친 파일이 있는 워크트리
    Dirty,
    Clean,
    Stash,
}

/// 커밋에서 나온 워크트리나 stash
pub struct Leaf {
    pub commit: String,
    pub mark: Mark,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Commit(usize),
    /// `leaves`의 번호
    Leaf(usize),
    /// 더 보기. 펼친 상태면 두 번째 값이 참
    More(String, bool, usize),
    /// 접은 커밋들
    Run(String, bool, usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub cells: Vec<(char, u8)>,
    pub what: What,
}

type Lanes = Vec<Option<u32>>;

struct Pen(Vec<(char, u8)>);

impl Pen {
    fn put(&mut self, x: usize, ch: char, color: u8) {
        if self.0.len() <= x {
            self.0.resize(x + 1, (' ', 0));
        }
        self.0[x] = (ch, color);
    }

    fn lanes(&mut self, l: &Lanes, skip: impl Fn(usize) -> bool) {
        for (i, _) in l.iter().enumerate().filter(|(i, v)| v.is_some() && !skip(*i)) {
            self.put(i * 2, '│', color(i));
        }
    }
}

fn color(lane: usize) -> u8 {
    (lane % 4) as u8
}

/// `leaves`는 최근 것부터 놓여 있어야 한다. `open`은 펼친 줄의 이름이다.
pub fn lines(commits: &[Commit], leaves: &[Leaf], named: &HashSet<&str>, open: &HashSet<String>) -> Vec<Line> {
    let mut ids: HashMap<&str, u32> = HashMap::new();
    let mut id = |h| {
        let n = ids.len() as u32;
        *ids.entry(h).or_insert(n)
    };
    let own: Vec<u32> = commits.iter().map(|c| id(&c.hash)).collect();
    let parents: Vec<Vec<u32>> = commits.iter().map(|c| c.parents.iter().map(|p| id(p)).collect()).collect();
    let mut kids: HashMap<u32, usize> = HashMap::new();
    for p in parents.iter().flatten() {
        *kids.entry(*p).or_default() += 1;
    }
    let mut hang: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, l) in leaves.iter().enumerate() {
        hang.entry(&l.commit).or_default().push(i);
    }
    let plain = |i: usize| {
        let h = commits[i].hash.as_str();
        parents[i].len() == 1
            && kids.get(&own[i]) == Some(&1)
            && !hang.contains_key(h)
            && !named.contains(h)
            && own.get(i + 1) == parents[i].first()
            && i > 0
            && parents[i - 1].first() == Some(&own[i])
    };

    let mut out = vec![];
    let mut act: Lanes = vec![];
    let mut i = 0;
    while i < commits.len() {
        let h = commits[i].hash.as_str();
        let run = (i..commits.len()).take_while(|&k| plain(k)).count();
        if run > 2 {
            let lane = act.iter().position(|v| *v == Some(own[i])).unwrap_or(0);
            let shown = open.contains(h);
            let mut p = Pen(vec![]);
            p.lanes(&act, |_| false);
            if !shown {
                p.put(lane * 2, '┊', color(lane));
            }
            out.push(Line { cells: p.0, what: What::Run(h.into(), shown, run) });
            if shown {
                for k in i..i + run {
                    let mut p = Pen(vec![]);
                    p.lanes(&act, |_| false);
                    p.put(lane * 2, '●', color(lane));
                    out.push(Line { cells: p.0, what: What::Commit(k) });
                }
            }
            act[lane] = parents[i + run - 1].first().copied();
            i += run;
            continue;
        }

        let from: Vec<usize> = (0..act.len()).filter(|&k| act[k] == Some(own[i])).collect();
        let lane = from.first().copied().or_else(|| act.iter().position(Option::is_none)).unwrap_or(act.len());
        let trunk = act.len().max(lane + 1);
        let hung = hang.get(h).map_or(&[][..], Vec::as_slice);
        let key = format!("w{h}");
        let all = open.contains(&key);
        let few = !all && hung.len() > LEAVES + 1;
        let shown = if few { &hung[..LEAVES] } else { hung };
        for (k, &n) in shown.iter().enumerate() {
            let mut p = Pen(vec![]);
            p.lanes(&act, |_| false);
            p.put(trunk * 2, if k == 0 { '╭' } else { '├' }, BRANCH);
            p.put(trunk * 2 + 1, '─', BRANCH);
            let m = match leaves[n].mark {
                Mark::Dirty => '○',
                Mark::Clean => '◌',
                Mark::Stash => '◇',
            };
            p.put(trunk * 2 + 2, m, BRANCH);
            out.push(Line { cells: p.0, what: What::Leaf(n) });
        }
        if few || all && hung.len() > LEAVES + 1 {
            let mut p = Pen(vec![]);
            p.lanes(&act, |_| false);
            p.put(trunk * 2, '├', BRANCH);
            p.put(trunk * 2 + 1, '─', BRANCH);
            p.put(trunk * 2 + 2, '┄', BRANCH);
            out.push(Line { cells: p.0, what: What::More(key, all, hung.len() - LEAVES) });
        }

        // 이 커밋으로 모이는 줄기를 닫고, 첫 부모는 같은 줄기로 잇는다
        let mut p = Pen(vec![]);
        p.lanes(&act, |k| from.contains(&k));
        let mut ends: Vec<(usize, u8)> = from.iter().filter(|&&k| k != lane).map(|&k| (k, color(k))).collect();
        if !hung.is_empty() {
            ends.push((trunk, BRANCH));
        }
        for &k in &from {
            act[k] = None;
        }
        if act.len() <= lane {
            act.resize(lane + 1, None);
        }
        act[lane] = parents[i].first().copied();
        // 병합된 다른 부모는 이미 있는 줄기에 잇거나 새 줄기를 연다
        let mut opens = vec![];
        for q in parents[i].iter().skip(1) {
            if act.contains(&Some(*q)) {
                continue;
            }
            let k = (lane + 1..act.len())
                .find(|&k| act[k].is_none() && !ends.iter().any(|e| e.0 == k))
                .unwrap_or_else(|| act.len().max(ends.iter().map(|e| e.0 + 1).max().unwrap_or(0)));
            if act.len() <= k {
                act.resize(k + 1, None);
            }
            act[k] = Some(*q);
            opens.push(k);
        }
        let mut turns: Vec<(usize, u8, char, char)> = ends.iter().map(|&(k, c)| (k, c, '╯', '┴')).collect();
        turns.extend(opens.iter().map(|&k| (k, color(k), '╮', '┬')));
        turns.sort_unstable_by_key(|t| t.0);
        let last = turns.len().saturating_sub(1);
        for t in 0..turns.len() {
            let (k, c, end, mid) = turns[t];
            let s = if t == 0 { lane } else { turns[t - 1].0 };
            for x in s * 2 + 1..k * 2 {
                let cross = p.0.get(x).is_some_and(|c| c.0 != ' ');
                p.put(x, if cross { '┼' } else { '─' }, c);
            }
            // 왼쪽에 있는 줄기에서 갈라진 줄기는 왼쪽으로 잇지 않는다
            p.put(k * 2, if t == last { end } else { mid }, c);
        }
        p.put(lane * 2, '●', color(lane));
        out.push(Line { cells: p.0, what: What::Commit(i) });
        while act.last() == Some(&None) {
            act.pop();
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commits(list: &[(&str, &str)]) -> Vec<Commit> {
        list.iter()
            .map(|(h, p)| Commit {
                hash: h.to_string(),
                parents: p.split(' ').filter(|x| !x.is_empty()).map(Into::into).collect(),
                time: 0,
                subject: String::new(),
                files: None,
            })
            .collect()
    }

    fn draw(l: &[Line]) -> Vec<String> {
        l.iter()
            .map(|l| {
                let s: String = l.cells.iter().map(|c| c.0).collect();
                let w = match &l.what {
                    What::Commit(i) => format!("c{i}"),
                    What::Leaf(i) => format!("w{i}"),
                    What::More(_, _, n) => format!("+{n}"),
                    What::Run(_, _, n) => format!("~{n}"),
                };
                format!("{} {w}", s.trim_end())
            })
            .collect()
    }

    #[test]
    fn worktrees_hang_on_their_first_commit_and_runs_fold() {
        let c = commits(&[("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("e", "")]);
        let leaf = |mark| Leaf { commit: "a".into(), mark };
        let l = [leaf(Mark::Dirty), leaf(Mark::Stash), leaf(Mark::Clean), leaf(Mark::Clean), leaf(Mark::Clean)];
        let named = HashSet::new();
        let mut open = HashSet::new();
        assert_eq!(
            draw(&lines(&c, &l, &named, &open)),
            ["  ╭─○ w0", "  ├─◇ w1", "  ├─◌ w2", "  ├─┄ +2", "●─╯ c0", "┊ ~3", "● c4"]
        );
        open.extend(["b".to_string(), "wa".to_string()]);
        assert_eq!(
            draw(&lines(&c, &l, &named, &open)),
            [
                "  ╭─○ w0",
                "  ├─◇ w1",
                "  ├─◌ w2",
                "  ├─◌ w3",
                "  ├─◌ w4",
                "  ├─┄ +2",
                "●─╯ c0",
                "│ ~3",
                "● c1",
                "● c2",
                "● c3",
                "● c4"
            ]
        );
    }

    #[test]
    fn branches_join_where_they_split() {
        let c = commits(&[("x", "r"), ("y", "r"), ("z", "r"), ("r", "")]);
        assert_eq!(draw(&lines(&c, &[], &HashSet::new(), &HashSet::new())), ["● c0", "│ ● c1", "│ │ ● c2", "●─┴─╯ c3"]);
    }

    #[test]
    fn a_merge_opens_a_lane_for_its_second_parent() {
        let c = commits(&[("m", "a b"), ("a", "r"), ("b", "r"), ("r", "")]);
        assert_eq!(draw(&lines(&c, &[], &HashSet::new(), &HashSet::new())), ["●─╮ c0", "● │ c1", "│ ● c2", "●─╯ c3"]);
    }

    #[test]
    fn a_named_commit_is_never_folded() {
        let c = commits(&[("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("e", "")]);
        assert_eq!(draw(&lines(&c, &[], &HashSet::from(["c"]), &HashSet::new())).len(), 5);
    }

    #[test]
    fn a_merge_joins_a_lane_that_is_already_open() {
        let c = commits(&[("t", "b"), ("m", "a b"), ("b", "r"), ("a", "r"), ("r", "")]);
        assert_eq!(
            draw(&lines(&c, &[], &HashSet::new(), &HashSet::new())),
            ["● c0", "│ ● c1", "● │ c2", "│ ● c3", "●─╯ c4"]
        );
    }

    #[test]
    fn only_three_or_more_commits_are_folded() {
        let open = HashSet::new();
        let c = commits(&[("a", "b"), ("b", "c"), ("c", "d"), ("d", "")]);
        assert_eq!(draw(&lines(&c, &[], &HashSet::new(), &open)), ["● c0", "● c1", "● c2", "● c3"]);
        // 접은 뒤에도 같은 줄에서 이어진다
        let c = commits(&[("a", "b"), ("b", "c"), ("c", "d"), ("d", "e"), ("e", "f"), ("f", "")]);
        let named = HashSet::from(["e"]);
        assert_eq!(draw(&lines(&c, &[], &named, &open)), ["● c0", "┊ ~3", "● c4", "● c5"]);
    }
}
