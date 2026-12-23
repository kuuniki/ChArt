//! Wickit with made-up stock and forex prices, for looking at the page without any keys.
//!
//! `WICKIT_NOW=2026-03-11T14:30:05Z WICKIT_AUTH=open cargo run -p wickit-server --example markets`
//!
//! Keys that work: `PKDEMO` with `demo-secret`, and the token `demo-token`.

#[path = "../tests/common/markets.rs"]
mod markets;

use markets::Market;
use tokio::net::TcpListener;
use wickit_core::date;
use wickit_server::{clock, config::Config, serve};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt().with_ansi(false).init();
    if let Some(ms) = std::env::var("WICKIT_NOW")
        .ok()
        .and_then(|t| date::parse_ms(&t))
    {
        clock::start_at(ms);
    }
    let (alpaca, oanda) = (Market::alpaca().await, Market::oanda().await);
    let mut config = Config::from_env().expect("the settings are valid");
    config.alpaca = alpaca.alpaca_urls();
    config.oanda = oanda.oanda_urls();
    let listener = TcpListener::bind(config.bind)
        .await
        .expect("the port is free");
    println!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { tokio::join!(alpaca.play(), oanda.play()) });
    let stop = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    serve(config, listener, stop).await.unwrap();
}
