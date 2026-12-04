#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::hint::black_box;

use super::thread::{BINARY_STACK_BYTES, run_on_thread};

/// Uses about `depth` KB of stack, one KB for each call.
fn deep(depth: usize) -> usize {
    let block = black_box([1u8; 1024]);
    if depth == 0 {
        usize::from(block[0])
    } else {
        deep(black_box(depth - 1)) + usize::from(block[1])
    }
}

#[test]
fn the_command_thread_has_the_stack_it_is_given() {
    // At least 3 MB deep on a 16 MB thread: more than the 2 MB of a thread of the test harness.
    let found = run_on_thread("test", BINARY_STACK_BYTES, || deep(3 * 1024)).unwrap();
    assert_eq!(found, 3 * 1024 + 1);
}

#[test]
fn the_binary_stack_is_16_mb() {
    assert_eq!(BINARY_STACK_BYTES, 16 * 1024 * 1024);
}

#[test]
fn a_value_comes_back_from_the_thread() {
    assert_eq!(run_on_thread("test", 1024 * 1024, || 7).unwrap(), 7);
}

#[test]
fn a_panic_on_the_thread_is_an_error_and_not_a_crash() {
    let error =
        run_on_thread("command", 1024 * 1024, || -> u8 { panic!("on purpose") }).unwrap_err();
    assert_eq!(error, "the command thread stopped on a panic");
}

#[test]
fn a_thread_that_cannot_be_started_is_an_error_that_says_so() {
    // A stack no machine has, so the thread is refused (or the address space is).
    let error = run_on_thread("command", usize::MAX / 2, || 1).unwrap_err();
    assert!(
        error.starts_with("cannot start the command thread: "),
        "{error}"
    );
}
