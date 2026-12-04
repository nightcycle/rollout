//! The thread the binary's command runs on.
//!
//! The main thread has 1 MB of stack on Windows. The futures of an apply nest (the command, the engine's apply, a
//! resource, its calls, the waits), and in a debug build they overflowed it on 2026-12-04 after an experiment
//! was created and started in one run, before the report was printed. The binary runs its command on a thread of
//! its own with room instead ([`BINARY_STACK_BYTES`]).

/// The stack of the thread the binary's command runs on: 16 MB. The apply path needs under 400 KB in a debug
/// build (the tests hold it to 512 KB), so this is a margin of forty times for a deeper project or a slower build,
/// and the memory is address space that is only committed as the stack is used.
pub const BINARY_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Runs `body` on a new thread with `stack_bytes` of stack, and waits for it. A thread that cannot be started,
/// and a thread that panics, are an error that says so: neither crashes the caller.
pub fn run_on_thread<R: Send + 'static>(
    name: &str,
    stack_bytes: usize,
    body: impl FnOnce() -> R + Send + 'static,
) -> Result<R, String> {
    let handle = std::thread::Builder::new()
        .name(name.to_owned())
        .stack_size(stack_bytes)
        .spawn(body)
        .map_err(|error| format!("cannot start the {name} thread: {error}"))?;
    handle
        .join()
        .map_err(|_| format!("the {name} thread stopped on a panic"))
}
