//! Wickit server: web app, API, live feeds and storage in one process.

pub mod alerts;
pub mod api;
mod assets;
pub mod auth;
pub mod clock;
pub mod config;
pub mod engine;
pub mod providers;
pub mod scripts;
pub mod store;
pub mod symbols;
pub mod vault;
mod ws;

use std::{io, sync::Arc, time::Duration};

use axum::Router;
use tokio::{net::TcpListener, sync::watch};

use alerts::Alerts;
use auth::Auth;
use config::Config;
use engine::Engine;
use scripts::Scripts;
use store::Store;
use vault::{Credentials, FileVault};

#[derive(Clone)]
pub struct App {
    pub engine: Arc<Engine>,
    pub alerts: Arc<Alerts>,
    pub scripts: Arc<Scripts>,
    pub store: Arc<Store>,
    pub auth: Arc<dyn Auth>,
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
    let alerts = Alerts::open(
        engine.clone(),
        store.clone(),
        vault.clone(),
        config.push.transport().map_err(io::Error::other)?,
        config.push_contact.clone(),
    );
    let alerts = Arc::new(alerts.await.map_err(io::Error::other)?);
    tasks.push(tokio::spawn(alerts.clone().run()));
    let post = alerts.clone();
    tasks.push(tokio::spawn(async move {
        post.post.run(|| post.announce()).await;
    }));
    let scripts = Arc::new(Scripts::new(store.clone(), &config.tradingview));
    let (stopping_tx, stopping) = watch::channel(false);
    let app = App {
        engine,
        alerts: alerts.clone(),
        scripts,
        store: store.clone(),
        auth: config.auth.build(),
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
    alerts.save_all().await;
    if let Err(e) = store.call(Store::checkpoint).await {
        tracing::error!(error = %e, "final checkpoint failed");
    }
    tracing::info!("stopped");
    Ok(())
}
