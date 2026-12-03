//! The `rollout` binary. All logic lives in the library so it can be tested.

use std::io::IsTerminal;
use std::process::ExitCode;
use std::time::Duration;

use rollout_http::{Redirects, ReqwestTransport, SystemClock};

#[tokio::main]
async fn main() -> ExitCode {
    // A missing `.env` is fine, and variables already set win.
    let _ = dotenvy::dotenv();

    let user_agent = format!("rollout/{}", env!("CARGO_PKG_VERSION"));
    // `doctor` promises at most two requests. Following a redirect would make a third on the
    // wire, so its transport follows none.
    let redirects = if std::env::args().nth(1).as_deref() == Some("doctor") {
        Redirects::None
    } else {
        Redirects::SameHost
    };
    let transport =
        match ReqwestTransport::with_redirects(&user_agent, Duration::from_secs(60), redirects) {
            Ok(transport) => transport,
            Err(error) => {
                eprintln!("error: cannot build the HTTP client: {error}");
                return ExitCode::from(1);
            }
        };

    let stdin = std::io::stdin();
    // In CI the input is closed or held open by nobody; `apply` must not wait on it.
    let is_terminal = stdin.is_terminal();
    let code = rollout::run_with_terminal(
        std::env::args(),
        // By exact name on every system: `std::env::var` ignores case on Windows, so `${Map}` in
        // an `$include` would read `MAP` there and nothing elsewhere.
        &rollout::process_variable,
        transport,
        SystemClock::new(),
        &mut stdin.lock(),
        is_terminal,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await;
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
