use std::{
    collections::{BTreeSet, HashMap},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use tokio::task::JoinHandle;
use wickit_core::Timeframe;

use crate::{
    accounts::{UserId, Who},
    providers::{Provider, SymbolInfo},
    store::Store,
    symbols::Catalog,
};

pub mod history;
mod hub;
pub mod live;
pub mod outbox;

use history::{HistoryError, Page};
pub use hub::Hub;
use outbox::Outbox;

/// Every connected browser tab.
#[derive(Default)]
pub struct Clients {
    all: Mutex<HashMap<u64, Arc<Outbox>>>,
    next: AtomicU64,
}

impl Clients {
    pub fn each(&self, f: impl Fn(&Outbox)) {
        for client in self.all.lock().unwrap().values() {
            f(client);
        }
    }

    /// The pages of one person.
    pub fn of(&self, user: UserId, f: impl Fn(&Outbox)) {
        self.each(|c| {
            if c.is(user) {
                f(c);
            }
        });
    }
}

pub struct Source {
    pub hub: Arc<Hub>,
    pub catalog: Catalog,
}

pub struct Engine {
    pub sources: Vec<Source>,
    pub clients: Arc<Clients>,
}

/// Why a symbol id could not be used, as a sentence for the user.
pub type Refusal = String;

impl Engine {
    pub fn new(providers: Vec<Arc<dyn Provider>>, store: &Arc<Store>, linger: Duration) -> Self {
        let clients = Arc::new(Clients::default());
        let sources = providers
            .into_iter()
            .map(|provider| Source {
                catalog: Catalog::new(provider.clone(), store.clone()),
                hub: Arc::new(Hub::new(provider, store.clone(), clients.clone(), linger)),
            })
            .collect();
        Self { sources, clients }
    }

    /// Starts the live feeds and symbol list upkeep.
    pub fn start(self: &Arc<Self>) -> Vec<JoinHandle<()>> {
        let mut tasks = Vec::new();
        for i in 0..self.sources.len() {
            tasks.push(tokio::spawn(self.sources[i].hub.clone().run()));
            let engine = self.clone();
            tasks.push(tokio::spawn(async move {
                engine.sources[i].catalog.keep_fresh().await;
            }));
        }
        tasks
    }

    /// The sources that this person may see. Alpaca and OANDA give their prices only to whoever holds
    /// the account, so those stay with the owner, whose keys they need.
    pub fn sources_of(&self, user: UserId) -> impl Iterator<Item = &Source> {
        self.sources.iter().filter(move |s| s.hub.open_to(user))
    }

    fn locate<'a>(&self, id: &'a str) -> Option<(&Source, &'a str)> {
        let (provider, native) = id.split_once(':')?;
        let source = self.sources.iter().find(|s| s.hub.info().id == provider)?;
        Some((source, native))
    }

    /// Finds the provider and native name behind a symbol id.
    pub async fn resolve(&self, user: UserId, id: &str) -> Result<(&Arc<Hub>, String), Refusal> {
        if let Some((source, native)) = self.locate(id)
            && source.hub.open_to(user)
            && source.catalog.knows(native).await
        {
            return Ok((&source.hub, native.to_owned()));
        }
        Err(format!("There is no symbol called {}.", printable(id)))
    }

    pub fn about(&self, id: &str) -> Option<SymbolInfo> {
        let (source, native) = self.locate(id)?;
        source.catalog.about(native)
    }

    pub fn unwatch(&self, id: &str, tf: Timeframe, client: &Outbox) {
        if let Some((source, native)) = self.locate(id) {
            source.hub.unwatch(native, tf, client);
        }
        client.forget(id, tf);
    }

    pub async fn candles(
        &self,
        hub: &Hub,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Page, HistoryError> {
        hub.feed
            .candles(native, tf, before, limit, |base| hub.tail(native, base))
            .await
    }

    pub fn join(&self, who: Option<Who>) -> Arc<Outbox> {
        let id = self.clients.next.fetch_add(1, Ordering::Relaxed);
        let user = who.as_ref().map(|w| w.user);
        let client = Arc::new(Outbox::new(id, who));
        self.clients.all.lock().unwrap().insert(id, client.clone());
        for source in user.into_iter().flat_map(|u| self.sources_of(u)) {
            let (state, message) = source.hub.state();
            client.status(source.hub.info().id, state, message);
        }
        client
    }

    pub fn leave(&self, client: &Outbox) {
        self.clients.all.lock().unwrap().remove(&client.id);
        for source in &self.sources {
            source.hub.leave(client);
        }
    }

    /// Replaces the quote list of `client`. Unknown symbols are skipped and reported.
    pub async fn quotes(&self, user: UserId, client: &Arc<Outbox>, symbols: &[String]) {
        let mut wanted: HashMap<&str, BTreeSet<String>> = HashMap::new();
        for id in symbols {
            match self.resolve(user, id).await {
                Ok((hub, native)) => {
                    wanted.entry(hub.info().id).or_default().insert(native);
                }
                Err(why) => client.error(why),
            }
        }
        for source in &self.sources {
            let natives = wanted.remove(source.hub.info().id).unwrap_or_default();
            source.hub.quotes(&natives, client);
        }
    }
}

fn printable(id: &str) -> String {
    id.chars().filter(|c| !c.is_control()).take(40).collect()
}
