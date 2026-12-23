//! Wickit server: web app, API, live feeds and storage in one process.

pub mod accounts;
pub mod alerts;
pub mod api;
mod assets;
pub mod auth;
pub mod backups;
pub mod clock;
pub mod config;
pub mod engine;
pub mod providers;
pub mod scripts;
pub mod spaces;
pub mod store;
pub mod symbols;
pub mod vault;
mod ws;

use std::{io, sync::Arc, time::Duration};

use axum::Router;
use tokio::{net::TcpListener, sync::watch};

use accounts::{Accounts, owner_code};
use alerts::post::Post;
use auth::Mode;
use backups::Backups;
use config::Config;
use engine::{Engine, outbox::Outbox};
use scripts::tradingview::TradingView;
use spaces::Spaces;
use store::Store;
use vault::{Credentials, FileVault};

#[derive(Clone)]
pub struct App {
    pub engine: Arc<Engine>,
    pub accounts: Arc<Accounts>,
    pub spaces: Arc<Spaces>,
    pub backups: Arc<Backups>,
    pub store: Arc<Store>,
    pub vault: Arc<dyn Credentials>,
    /// Turns true when the server is going down.
    pub stopping: watch::Receiver<bool>,
}

/// Serves until `stop` resolves, then lets open requests finish and saves everything.
pub async fn serve(
    config: Config,
    listener: TcpListener,
    stop: impl Future<Output = ()> + Send + 'static,
) -> io::Result<()> {
    std::fs::create_dir_all(&config.data)?;
    let store = Store::open(&config.data.join("wickit.db")).map_err(io::Error::other)?;
    let store = Arc::new(store);
    let vault = FileVault::open(&config.data.join("vault.json"), &config.key_file);
    let vault: Arc<dyn Credentials> = Arc::new(vault.map_err(io::Error::other)?);
    let providers = config.providers(&vault);
    let engine = Arc::new(Engine::new(providers, &store, config.linger));
    let mut tasks = engine.start();
    let accounts = Accounts::open(store.clone(), config.auth.build()).map_err(io::Error::other)?;
    let post = Arc::new(Post::new(
        store.clone(),
        vault.clone(),
        config.push.transport().map_err(io::Error::other)?,
        config.push_contact.clone(),
    ));
    let site = Arc::new(TradingView::new(&config.tradingview));
    let spaces = Spaces::new(engine.clone(), store.clone(), site, post.clone());
    let spaces = Arc::new(spaces);
    spaces.open_all().await?;
    let clients = engine.clients.clone();
    let backups = Backups::new(&config.data, store.clone(), spaces.clone(), clients.clone());
    let backups = Arc::new(backups);
    let daily = backups.clone();
    tasks.push(tokio::spawn(async move { daily.run().await }));
    tasks.push(tokio::spawn(async move {
        post.run(|user| clients.of(user, Outbox::alerts)).await;
    }));
    if config.auth == Mode::Accounts {
        let fresh = |s: &Store| s.unclaimed()?.then(|| owner_code(s)).transpose();
        if let Some(code) = store.call(fresh).await.map_err(io::Error::other)? {
            tracing::info!("no owner yet: open Wickit within an hour and enter the code {code}");
        }
    }
    let (stopping_tx, stopping) = watch::channel(false);
    let app = App {
        engine,
        accounts: Arc::new(accounts),
        spaces: spaces.clone(),
        backups,
        store: store.clone(),
        vault,
        stopping: stopping.clone(),
    };
    let router: Router = api::router(app, &config.web);
    tokio::spawn(async move {
        stop.await;
        let _ = stopping_tx.send(true);
    });
    let mut down = stopping.clone();
    let graceful = async move {
        let _ = down.wait_for(|stop| *stop).await;
    };
    let server = axum::serve(listener, router).with_graceful_shutdown(graceful);
    let mut down = stopping;
    let deadline = async move {
        let _ = down.wait_for(|stop| *stop).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    tokio::select! {
        result = server => result?,
        () = deadline => tracing::warn!("some connections did not close in time"),
    }
    for task in tasks {
        task.abort();
    }
    spaces.save_all().await;
    if let Err(e) = store.call(Store::checkpoint).await {
        tracing::error!(error = %e, "final checkpoint failed");
    }
    tracing::info!("stopped");
    Ok(())
}
