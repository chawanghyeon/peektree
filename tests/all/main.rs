//! 시험을 실행 파일 하나로 묶어 모두 동시에 돌린다. 파일마다 따로 만들면 차례로 돌고,
//! macOS는 새 실행 파일마다 보안 검사를 한다.
//! 하나만 돌리려면 `cargo test --test all keys::`처럼 파일 이름을 준다.

mod behaviors;
mod common;
mod copy;
mod edges;
mod edit;
mod icons;
mod keys;
mod look;
mod next;
mod others;
mod search;
mod terminal;
