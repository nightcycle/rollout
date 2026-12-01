//! The `rollout` binary. All logic lives in the library so it can be tested.

use std::process::ExitCode;
use std::time::Duration;

use rollout_http::{ReqwestTransport, SystemClock};

#[tokio::main]
async fn main() -> ExitCode {
    // A missing `.env` is fine, and variables already set win.
    let _ = dotenvy::dotenv();

    let user_agent = format!("rollout/{}", env!("CARGO_PKG_VERSION"));
    let transport = match ReqwestTransport::new(&user_agent, Duration::from_secs(60)) {
        Ok(transport) => transport,
        Err(error) => {
            eprintln!("error: cannot build the HTTP client: {error}");
            return ExitCode::from(1);
        }
    };

    let stdin = std::io::stdin();
    let code = rollout::run_with_input(
        std::env::args(),
        &|name| std::env::var(name).ok(),
        transport,
        SystemClock::new(),
        &mut stdin.lock(),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    )
    .await;
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
