//! 화면이 멈추지 않게 읽는 일을 여러 스레드에 나눠 맡긴다.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    /// 사용자가 기다리는 일
    fast: VecDeque<Job>,
    slow: VecDeque<Job>,
    closed: bool,
}

pub struct Pool(Arc<(Mutex<Queue>, Condvar)>);

impl Pool {
    pub fn new() -> Self {
        let q = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let n = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
        for i in 0..n {
            let q = q.clone();
            // 한 스레드는 급한 일만 맡아, 워크트리를 모두 읽는 동안에도 누른 파일이 바로 열린다
            std::thread::spawn(move || {
                while let Some(j) = next(&q, i == 0) {
                    j();
                }
            });
        }
        Self(q)
    }

    pub fn run(&self, fast: bool, j: impl FnOnce() + Send + 'static) {
        let mut q = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        if fast {
            q.fast.push_back(Box::new(j))
        } else {
            q.slow.push_back(Box::new(j))
        }
        drop(q);
        self.0.1.notify_all();
    }
}

impl Default for Pool {
    fn default() -> Self {
        Self::new()
    }
}

fn next(q: &(Mutex<Queue>, Condvar), only_fast: bool) -> Option<Job> {
    let mut g = q.0.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if g.closed {
            return None;
        }
        if let Some(j) = g.fast.pop_front() {
            return Some(j);
        }
        if !only_fast && let Some(j) = g.slow.pop_front() {
            return Some(j);
        }
        g = q.1.wait(g).unwrap_or_else(PoisonError::into_inner);
    }
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner).closed = true;
        self.0.1.notify_all();
    }
}
