//! Indicators that people bring in: where their code comes from, and where it is kept.
//!
//! The code is only ever run by `wickit-script`, in the browser and for alerts.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

use sha2::{Digest, Sha256};
use wickit_script::{Libraries, Origin, Problem, Script, compile, imports};

use crate::{accounts::UserId, clock, store::Store};

pub mod db;
pub mod tradingview;

use db::{About, Saved};
use tradingview::{Fetched, Found, TradingView};

/// Every indicator that comes from a script has an id that begins like this.
pub const PREFIX: &str = "script:";
pub const MOST: usize = 300;
pub const MAX_SOURCE: usize = 1024 * 1024;
const MAX_LIBRARIES: usize = 40;
/// Reading goes as deep as the code is nested.
const STACK: usize = 32 * 1024 * 1024;
const FETCHING: &str = "scripts_fetching";

/// Why a script was not brought in, in words for the person who asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    Missing(String),
    /// It exists, but cannot become an indicator.
    Useless(String),
    /// Nothing can be said right now.
    Away(String),
    Off,
    Storage(String),
}

impl From<rusqlite::Error> for Refusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

/// What to bring in.
pub enum Wanted {
    Link(String),
    /// Exactly this name.
    Name(String),
    /// From a list of search results.
    Part {
        part: String,
        author: String,
        link: String,
    },
    /// Pasted. With an id it replaces that script.
    Code {
        source: String,
        id: Option<String>,
    },
}

pub struct Added {
    pub about: About,
    /// What works differently here.
    pub notes: Vec<String>,
}

/// The scripts of one person.
pub struct Scripts {
    of: UserId,
    store: Arc<Store>,
    site: Arc<TradingView>,
}

/// One script from one place keeps its id, so that bringing it in again updates it everywhere.
fn id_of(origin: &str) -> String {
    let digest = Sha256::digest(origin.as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{PREFIX}{hex}")
}

/// Reads a script where a deeply nested one has the room it needs.
pub async fn read(source: String, origin: Origin, libraries: Libraries) -> Result<Script, Problem> {
    let broken = || Problem::at(1, "This script cannot be read");
    let job = move || {
        let thread = std::thread::Builder::new().stack_size(STACK);
        let thread = thread.spawn(move || compile(&source, &origin, &libraries));
        thread.ok()?.join().ok()
    };
    match tokio::task::spawn_blocking(job).await {
        Ok(Some(done)) => done,
        _ => Err(broken()),
    }
}

impl Scripts {
    pub const fn new(of: UserId, store: Arc<Store>, site: Arc<TradingView>) -> Self {
        Self { of, store, site }
    }

    pub async fn list(&self) -> rusqlite::Result<Vec<About>> {
        let of = self.of;
        self.store.call(move |s| s.scripts(of)).await
    }

    pub async fn get(&self, id: String) -> rusqlite::Result<Option<Saved>> {
        let of = self.of;
        self.store.call(move |s| s.script(of, &id)).await
    }

    /// A script that is ready to run, or why it is not, in words for the person who uses it.
    pub async fn ready(&self, id: String) -> rusqlite::Result<Result<Script, String>> {
        let Some(saved) = self.get(id).await? else {
            return Ok(Err("This indicator was removed.".into()));
        };
        let origin = Origin {
            id: saved.about.id,
            name: saved.about.name,
            author: saved.about.author,
            link: saved.about.link,
        };
        let libraries = serde_json::from_str(&saved.libraries).unwrap_or_default();
        let script = read(saved.source, origin, libraries).await;
        Ok(script.map_err(|p| p.to_string()))
    }

    pub async fn remove(&self, id: String) -> rusqlite::Result<bool> {
        let (of, now) = (self.of, clock::now());
        self.store
            .call(move |s| s.remove_script(of, &id, now))
            .await
    }

    pub async fn restore(&self, id: String) -> rusqlite::Result<bool> {
        let of = self.of;
        self.store.call(move |s| s.restore_script(of, &id)).await
    }

    fn fetching_key(&self) -> String {
        match self.of {
            // From before there were accounts.
            UserId::OWNER => FETCHING.into(),
            UserId(id) => format!("{FETCHING}:{id}"),
        }
    }

    /// Whether scripts may be fetched from other sites.
    pub async fn fetching(&self) -> rusqlite::Result<bool> {
        let key = self.fetching_key();
        let saved = self.store.call(move |s| s.meta(&key)).await?;
        Ok(saved.as_deref() != Some("0"))
    }

    pub async fn set_fetching(&self, on: bool) -> rusqlite::Result<()> {
        let (key, value) = (self.fetching_key(), if on { "1" } else { "0" });
        self.store.call(move |s| s.set_meta(&key, value)).await
    }

    async fn may_fetch(&self) -> Result<(), Refusal> {
        if self.fetching().await? {
            Ok(())
        } else {
            Err(Refusal::Off)
        }
    }

    pub async fn find(&self, words: &str) -> Result<Vec<Found>, Refusal> {
        self.may_fetch().await?;
        self.site.find(words).await
    }

    pub async fn add(&self, wanted: Wanted) -> Result<Added, Refusal> {
        let (id, found) = match wanted {
            Wanted::Link(link) => {
                self.may_fetch().await?;
                let code = tradingview::code_in(&link).ok_or_else(|| {
                    Refusal::Missing(
                        "This is not the address of a script. It looks like tradingview.com/script/… with a code behind it.".into(),
                    )
                })?;
                let found = self.site.by_link(code).await?;
                (id_of(&found.part), found)
            }
            Wanted::Name(name) => {
                self.may_fetch().await?;
                let same = |f: &Found| f.open && f.name.to_lowercase() == name.to_lowercase();
                let all = self.site.find(&name).await?;
                let hit = all.into_iter().find(same).ok_or_else(|| {
                    Refusal::Missing(format!(
                        "TradingView has no open indicator with exactly this name: {name}."
                    ))
                })?;
                let found = self.site.by_part(&hit.part, hit.author, hit.link).await?;
                (id_of(&hit.part), found)
            }
            Wanted::Part { part, author, link } => {
                self.may_fetch().await?;
                let found = self.site.by_part(&part, author, link).await?;
                (id_of(&part), found)
            }
            Wanted::Code { source, id } => {
                let before = match &id {
                    Some(id) => self.get(id.clone()).await?,
                    None => None,
                };
                // Only one that is there can be replaced.
                let id = before.is_some().then_some(id).flatten();
                let (author, link) =
                    before.map_or_else(Default::default, |b| (b.about.author, b.about.link));
                let made = || id_of(&format!("own {} {}", clock::now(), fastrand::u64(..)));
                let found = Fetched {
                    part: String::new(),
                    name: String::new(),
                    author,
                    link,
                    version: String::new(),
                    source,
                };
                (id.unwrap_or_else(made), found)
            }
        };
        self.keep(id, found).await
    }

    /// Gets the newest version of a script from TradingView. `None` when it is here already.
    pub async fn renew(&self, id: String) -> Result<Option<Added>, Refusal> {
        self.may_fetch().await?;
        let gone = || Refusal::Missing("This script was removed.".into());
        let Saved { about, source, .. } = self.get(id).await?.ok_or_else(gone)?;
        if about.origin.is_empty() {
            return Err(Refusal::Useless(
                "This code was pasted or changed here, so it has no newer version.".into(),
            ));
        }
        let found = self
            .site
            .by_part(&about.origin, about.author, about.link)
            .await?;
        if found.version == about.version && found.source == source {
            return Ok(None);
        }
        self.keep(about.id, found).await.map(Some)
    }

    async fn keep(&self, id: String, found: Fetched) -> Result<Added, Refusal> {
        if found.source.len() > MAX_SOURCE {
            return Err(Refusal::Useless(
                "This script is too long. The limit is 1 MB.".into(),
            ));
        }
        let all = self.list().await?;
        if all.len() >= MOST && all.iter().all(|a| a.id != id) {
            return Err(Refusal::Useless(format!(
                "There is room for {MOST} scripts. Remove one first."
            )));
        }
        let libraries = self.libraries(&found.source).await?;
        let origin = Origin {
            id: id.clone(),
            name: found.name,
            author: found.author,
            link: found.link,
        };
        let script = read(
            found.source.clone(),
            origin,
            libraries.clone().into_iter().collect(),
        );
        let script = script.await.map_err(|p| Refusal::Useless(p.to_string()))?;
        let meta = script.meta();
        let credit = meta.credit.as_ref();
        let text =
            |f: fn(&wickit_indicators::Credit) -> &'static str| credit.map_or("", f).to_owned();
        let about = About {
            id,
            name: meta.name.into(),
            short: meta.short.into(),
            author: text(|c| c.author),
            link: text(|c| c.link),
            licence: text(|c| c.licence),
            origin: found.part,
            version: found.version,
            made: clock::now(),
        };
        let saved = Saved {
            about: about.clone(),
            source: found.source,
            libraries: serde_json::to_string(&libraries).expect("texts become JSON"),
        };
        let of = self.of;
        self.store.call(move |s| s.save_script(of, &saved)).await?;
        tracing::info!(name = about.name, author = about.author, "script added");
        Ok(Added {
            about,
            notes: script.notes().iter().map(ToString::to_string).collect(),
        })
    }

    /// The code of everything that a script builds on.
    async fn libraries(&self, source: &str) -> Result<BTreeMap<String, String>, Refusal> {
        let useless = |p: Problem| Refusal::Useless(p.to_string());
        let mut open: VecDeque<String> = needs(source.to_owned()).await.map_err(useless)?.into();
        let mut have = BTreeMap::new();
        while let Some(path) = open.pop_front() {
            if have.contains_key(&path) {
                continue;
            }
            if have.len() == MAX_LIBRARIES {
                return Err(Refusal::Useless(
                    "This script builds on too many libraries.".into(),
                ));
            }
            if !self.fetching().await? {
                return Err(Refusal::Useless(format!(
                    "This script needs the library {path}, and fetching from TradingView is switched off in Settings."
                )));
            }
            let code = self.site.library(&path).await?;
            let more = needs(code.clone()).await.map_err(|p| {
                Refusal::Useless(format!("The library {path} cannot be read. {p}."))
            })?;
            open.extend(more);
            have.insert(path, code);
        }
        Ok(have)
    }
}

async fn needs(source: String) -> Result<Vec<String>, Problem> {
    let job = move || {
        let thread = std::thread::Builder::new().stack_size(STACK);
        thread.spawn(move || imports(&source)).ok()?.join().ok()
    };
    match tokio::task::spawn_blocking(job).await {
        Ok(Some(done)) => done,
        _ => Err(Problem::at(1, "This script cannot be read")),
    }
}
