use std::{env, process::ExitCode, time::Duration};

use tokio::{
    net::TcpListener,
    signal::unix::{SignalKind, signal},
};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    filter::Targets, fmt, layer::SubscriberExt as _, util::SubscriberInitExt as _,
};
use wickit_core::date;
use wickit_server::{accounts::owner_code, clock, config::Config, serve, store::Store};

fn main() -> ExitCode {
    let level = env::var("WICKIT_LOG")
        .ok()
        .and_then(|l| l.parse().ok())
        .unwrap_or(LevelFilter::INFO);
    // Our own level; libraries only speak up when something is wrong.
    let filter = Targets::new()
        .with_target("wickit_server", level)
        .with_default(LevelFilter::WARN);
    tracing_subscriber::registry()
        .with(fmt::layer().with_target(false).with_ansi(false))
        .with(filter)
        .init();
    if let Some(ms) = env::var("WICKIT_NOW").ok().and_then(|t| date::parse_ms(&t)) {
        tracing::warn!("the clock was set to WICKIT_NOW, for tests only");
        clock::start_at(ms);
    }
    let config = match Config::from_env() {
        Ok(config) => config,
        Err(why) => {
            tracing::error!("{why}");
            return ExitCode::FAILURE;
        }
    };
    if env::args().nth(1).as_deref() == Some("code") {
        return code(&config);
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        // Letting go of a deeply nested script goes as deep as it is. Memory that is never touched
        // costs nothing.
        .thread_stack_size(8 * 1024 * 1024)
        .thread_keep_alive(Duration::from_secs(5))
        .enable_all()
        .build()
        .expect("the async runtime starts");
    match runtime.block_on(run(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(error = %e, "stopped");
            ExitCode::FAILURE
        }
    }
}

/// For an owner who lost every way in: `docker exec wickit wickit-server code`.
fn code(config: &Config) -> ExitCode {
    let made = Store::open(&config.data.join("wickit.db")).and_then(|s| owner_code(&s));
    match made {
        Ok(code) => {
            println!("Enter this code on the sign-in page within an hour: {code}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("The database could not be used: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn run(config: Config) -> std::io::Result<()> {
    let listener = TcpListener::bind(config.bind).await?;
    let mut term = signal(SignalKind::terminate())?;
    let mut int = signal(SignalKind::interrupt())?;
    tracing::info!(address = %listener.local_addr()?, auth = ?config.auth, demo = config.demo, "listening");
    serve(config, listener, async move {
        tokio::select! {
            _ = term.recv() => {}
            _ = int.recv() => {}
        }
    })
    .await
}
