//! What runs for each person: their alerts and their scripts.

use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
};

use tokio::task::JoinHandle;

use crate::{
    accounts::UserId,
    alerts::{Alerts, post::Post},
    engine::Engine,
    scripts::{Scripts, tradingview::TradingView},
    store::Store,
};

pub struct Space {
    pub user: UserId,
    pub alerts: Arc<Alerts>,
    pub scripts: Arc<Scripts>,
    task: JoinHandle<()>,
}

pub struct Spaces {
    engine: Arc<Engine>,
    store: Arc<Store>,
    site: Arc<TradingView>,
    pub post: Arc<Post>,
    all: Mutex<HashMap<UserId, Arc<Space>>>,
    /// Held while one is made, so that nobody's alerts are watched twice.
    opening: tokio::sync::Mutex<()>,
}

impl Spaces {
    pub fn new(
        engine: Arc<Engine>,
        store: Arc<Store>,
        site: Arc<TradingView>,
        post: Arc<Post>,
    ) -> Self {
        Self {
            engine,
            store,
            site,
            post,
            all: Mutex::default(),
            opening: tokio::sync::Mutex::default(),
        }
    }

    fn get(&self, user: UserId) -> Option<Arc<Space>> {
        self.all.lock().unwrap().get(&user).cloned()
    }

    /// The space of someone who has an account. It is opened when they come for the first time.
    pub async fn of(&self, user: UserId) -> io::Result<Arc<Space>> {
        if let Some(space) = self.get(user) {
            return Ok(space);
        }
        let _turn = self.opening.lock().await;
        if let Some(space) = self.get(user) {
            return Ok(space);
        }
        let (engine, store) = (self.engine.clone(), self.store.clone());
        let scripts = Arc::new(Scripts::new(user, store.clone(), self.site.clone()));
        let alerts = Alerts::open(user, engine, store, scripts.clone(), self.post.clone());
        let alerts = Arc::new(alerts.await?);
        let space = Arc::new(Space {
            user,
            task: tokio::spawn(alerts.clone().run()),
            alerts,
            scripts,
        });
        self.all.lock().unwrap().insert(user, space.clone());
        Ok(space)
    }

    /// Alerts are watched from the start, whether or not anybody comes.
    pub async fn open_all(&self) -> io::Result<()> {
        let users = self.store.call(Store::users).await;
        for user in users.map_err(io::Error::other)? {
            self.of(user.id).await?;
        }
        Ok(())
    }

    /// Stops everything of someone.
    pub fn close(&self, user: UserId) {
        if let Some(space) = self.all.lock().unwrap().remove(&user) {
            space.task.abort();
        }
    }

    pub async fn save_all(&self) {
        let all: Vec<_> = self.all.lock().unwrap().drain().map(|(_, s)| s).collect();
        for space in all {
            space.task.abort();
            space.alerts.save_all().await;
        }
    }
}
