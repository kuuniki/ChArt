//! Copies of what people made: layouts, lists, drawings, alerts and indicators. One file for each
//! person and day beside the database, and the same file to download and to put back.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest as _, Sha256};
use wickit_alerts::Alert;
use wickit_core::date::DAY;

use crate::{
    accounts::UserId,
    clock,
    engine::Clients,
    scripts::{
        self, MAX_SOURCE,
        db::{About, Saved},
    },
    spaces::{Space, Spaces},
    store::{Put, Store},
};

/// The form of the file.
const FORM: u32 = 1;
/// The newest ones stay, however close together. One is made before anything is put back.
const NEWEST: usize = 5;
const DAYS: i64 = 14;
const MONTHS: i64 = 366;
/// What a file may unpack to.
const MOST_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Copy {
    /// Says what kind of file this is.
    pub wickit: u32,
    pub name: String,
    pub made: i64,
    /// Documents by their key.
    pub state: BTreeMap<String, Box<RawValue>>,
    pub alerts: Vec<OneAlert>,
    pub scripts: Vec<OneScript>,
}

#[derive(Serialize, Deserialize)]
pub struct OneAlert {
    pub on: bool,
    pub alert: Alert,
}

#[derive(Serialize, Deserialize)]
pub struct OneScript {
    id: String,
    name: String,
    short: String,
    author: String,
    link: String,
    licence: String,
    origin: String,
    version: String,
    made: i64,
    source: String,
    libraries: BTreeMap<String, String>,
}

impl From<Saved> for OneScript {
    fn from(s: Saved) -> Self {
        let a = s.about;
        Self {
            id: a.id,
            name: a.name,
            short: a.short,
            author: a.author,
            link: a.link,
            licence: a.licence,
            origin: a.origin,
            version: a.version,
            made: a.made,
            source: s.source,
            libraries: serde_json::from_str(&s.libraries).unwrap_or_default(),
        }
    }
}

impl From<OneScript> for Saved {
    fn from(s: OneScript) -> Self {
        Self {
            about: About {
                id: s.id,
                name: s.name,
                short: s.short,
                author: s.author,
                link: s.link,
                licence: s.licence,
                origin: s.origin,
                version: s.version,
                made: s.made,
            },
            source: s.source,
            libraries: serde_json::to_string(&s.libraries).expect("texts become JSON"),
        }
    }
}

/// Reads a file, also one that someone picked by mistake.
pub fn read(bytes: &[u8]) -> Result<Copy, &'static str> {
    let copy: Copy = serde_json::from_slice(bytes)
        .map_err(|_| "This is not a file with the data of a Wickit account.")?;
    if copy.wickit > FORM {
        return Err("This file is from a newer Wickit. Update this one first.");
    }
    let fits = |s: &OneScript| s.id.starts_with("script:") && s.source.len() <= MAX_SOURCE;
    if copy.scripts.len() > scripts::MOST || !copy.scripts.iter().all(fits) {
        return Err("This file has scripts that Wickit cannot keep.");
    }
    Ok(copy)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    /// When it was made, which also names it.
    pub made: i64,
    pub size: u64,
    #[serde(skip)]
    hash: String,
}

impl Kept {
    fn file(&self) -> String {
        format!("{}-{}.json.gz", self.made, self.hash)
    }
}

pub struct Backups {
    folder: PathBuf,
    store: Arc<Store>,
    spaces: Arc<Spaces>,
    clients: Arc<Clients>,
}

/// Newest first.
fn list(folder: &Path) -> io::Result<Vec<Kept>> {
    let entries = match fs::read_dir(folder) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut all = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let parts = name.to_str().and_then(|n| n.strip_suffix(".json.gz"));
        let Some((made, hash)) = parts.and_then(|n| n.split_once('-')) else {
            continue;
        };
        if let Ok(made) = made.parse() {
            let (size, hash) = (entry.metadata()?.len(), hash.to_owned());
            all.push(Kept { made, size, hash });
        }
    }
    all.sort_by_key(|k| std::cmp::Reverse(k.made));
    Ok(all)
}

/// Those that nobody needs any more. `all` is newest first.
fn too_many(all: &[Kept], now: i64) -> Vec<&Kept> {
    let (mut days, mut months) = (BTreeSet::new(), BTreeSet::new());
    let old = all.iter().enumerate().filter(|(i, k)| {
        let (day, age) = (k.made.div_euclid(DAY), (now - k.made).div_euclid(DAY));
        let daily = days.insert(day) && age < DAYS;
        let monthly = months.insert(day.div_euclid(30)) && age < MONTHS;
        *i >= NEWEST && !daily && !monthly
    });
    old.map(|(_, k)| k).collect()
}

/// Off the async threads.
async fn aside<T: Send + 'static>(
    job: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let done = tokio::task::spawn_blocking(job).await;
    done.map_err(io::Error::other)?
}

impl Backups {
    pub fn new(data: &Path, store: Arc<Store>, spaces: Arc<Spaces>, clients: Arc<Clients>) -> Self {
        Self {
            folder: data.join("backups"),
            store,
            spaces,
            clients,
        }
    }

    fn folder(&self, of: UserId) -> PathBuf {
        self.folder.join(of.0.to_string())
    }

    /// Everything that someone made, as it is now.
    pub async fn copy(&self, space: &Space) -> io::Result<Copy> {
        let of = space.user;
        let read = move |s: &Store| {
            let mut scripts = Vec::new();
            for about in s.scripts(of)? {
                scripts.extend(s.script(of, &about.id)?.map(OneScript::from));
            }
            Ok((s.user(of)?, s.all_state(of)?, scripts))
        };
        let (user, state, scripts) = self.store.call(read).await.map_err(io::Error::other)?;
        let alerts = space.alerts.all().await;
        Ok(Copy {
            wickit: FORM,
            name: user.map(|u| u.name).unwrap_or_default(),
            made: clock::now(),
            state,
            alerts: alerts
                .into_iter()
                .map(|(alert, on)| OneAlert { on, alert })
                .collect(),
            scripts,
        })
    }

    /// Keeps a copy, unless the newest one is the same.
    pub async fn keep(&self, space: &Space) -> io::Result<bool> {
        let mut copy = self.copy(space).await?;
        let folder = self.folder(space.user);
        aside(move || {
            // The same content gets the same hash, whenever it is made.
            let made = std::mem::take(&mut copy.made);
            let hash: String = Sha256::digest(serde_json::to_vec(&copy)?)[..8]
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            let all = list(&folder)?;
            if all.first().is_some_and(|k| k.hash == hash) {
                return Ok(false);
            }
            // The time is also the name, so two in one second need different ones.
            let made = all.first().map_or(made, |k| made.max(k.made + 1));
            copy.made = made;
            fs::create_dir_all(&folder)?;
            let size = 0;
            let kept = Kept { made, size, hash };
            let (part, file) = (folder.join("part"), folder.join(kept.file()));
            let mut out = GzEncoder::new(fs::File::create(&part)?, Compression::default());
            out.write_all(&serde_json::to_vec(&copy)?)?;
            out.finish()?.sync_all()?;
            // A half-written file never gets the name of a whole one.
            fs::rename(&part, &file)?;
            let all = list(&folder)?;
            for old in too_many(&all, made) {
                fs::remove_file(folder.join(old.file()))?;
            }
            Ok(true)
        })
        .await
    }

    pub async fn list(&self, of: UserId) -> io::Result<Vec<Kept>> {
        let folder = self.folder(of);
        aside(move || list(&folder)).await
    }

    /// The content of a copy, if it is there.
    pub async fn get(&self, of: UserId, made: i64) -> io::Result<Option<Vec<u8>>> {
        let folder = self.folder(of);
        aside(move || {
            let Some(kept) = list(&folder)?.into_iter().find(|k| k.made == made) else {
                return Ok(None);
            };
            let file = fs::File::open(folder.join(kept.file()))?;
            let mut text = Vec::new();
            GzDecoder::new(file)
                .take(MOST_BYTES)
                .read_to_end(&mut text)?;
            Ok(Some(text))
        })
        .await
    }

    /// Deletes the copies of someone who left.
    pub async fn forget(&self, of: UserId) -> io::Result<()> {
        let folder = self.folder(of);
        aside(move || match fs::remove_dir_all(&folder) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        })
        .await
    }

    /// Makes everything as it was in the copy. What was there is kept as a copy first. `known` says
    /// which documents there can be. The answer is what could not be put back.
    pub async fn put_back(
        &self,
        space: &Space,
        copy: Copy,
        known: impl Fn(&str, &str) -> bool,
    ) -> io::Result<Vec<String>> {
        self.keep(space).await?;
        let mut problems = BTreeSet::new();
        self.scripts(space, copy.scripts).await?;
        let mut state = copy.state;
        state.retain(|key, json| known(key, json.get()));
        self.state(space, state).await?;
        let wanted: BTreeSet<_> = copy.alerts.iter().map(|a| a.alert.id.clone()).collect();
        for (alert, _) in space.alerts.all().await {
            if !wanted.contains(&alert.id) {
                problems.extend(space.alerts.remove(&alert.id).await.err());
            }
        }
        for OneAlert { on, alert } in copy.alerts {
            let (id, name) = (alert.id.clone(), alert.ticker.clone());
            let mut done = space.alerts.put(alert).await;
            if done.is_ok() {
                done = space.alerts.switch(&id, on).await;
            }
            problems.extend(done.err().map(|why| format!("Alert on {name}: {why}")));
        }
        tracing::info!(user = space.user.0, "a backup was put back");
        Ok(problems.into_iter().collect())
    }

    async fn scripts(&self, space: &Space, scripts: Vec<OneScript>) -> io::Result<()> {
        let of = space.user;
        let put = move |s: &Store| {
            let new: Vec<Saved> = scripts.into_iter().map(Saved::from).collect();
            let mut touched = BTreeSet::new();
            for old in s.scripts(of)? {
                if new.iter().all(|n| n.about.id != old.id) {
                    s.remove_script(of, &old.id, clock::now())?;
                    touched.insert(old.id);
                }
            }
            for script in &new {
                s.save_script(of, script)?;
                touched.insert(script.about.id.clone());
            }
            Ok(touched)
        };
        let touched = self.store.call(put).await.map_err(io::Error::other)?;
        self.clients.of(of, |c| c.scripts());
        for id in touched {
            space.alerts.rewritten(id).await;
        }
        Ok(())
    }

    /// Other devices follow, because each document gets a new revision.
    async fn state(&self, space: &Space, state: BTreeMap<String, Box<RawValue>>) -> io::Result<()> {
        let of = space.user;
        let put = move |s: &Store| {
            let mut state: BTreeMap<String, String> = state
                .into_iter()
                .map(|(key, json)| (key, json.get().to_owned()))
                .collect();
            for key in s.all_state(of)?.into_keys() {
                // An empty document, because pages take a missing one for a server that lost it.
                state.entry(key).or_insert_with(|| "{}".into());
            }
            let mut saved = Vec::new();
            for (key, json) in state {
                let now = s.state(of, &key)?;
                if now.value.is_some_and(|v| v.get() == json) {
                    continue;
                }
                if let Put::Saved(rev) = s.put_state(of, &key, now.rev, &json)? {
                    saved.push((key, rev, json));
                }
            }
            Ok(saved)
        };
        for (key, rev, json) in self.store.call(put).await.map_err(io::Error::other)? {
            self.clients.of(of, |c| c.saved(&key, rev));
            space.alerts.drawn(&key, &json).await;
        }
        Ok(())
    }

    /// Makes the copies of each day.
    pub async fn run(&self) {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            if let Err(e) = self.keep_daily().await {
                tracing::error!(error = %e, "the daily backup failed");
            }
            tokio::time::sleep(Duration::from_secs(3540)).await;
        }
    }

    async fn keep_daily(&self) -> io::Result<()> {
        let users = self.store.call(Store::users).await;
        for user in users.map_err(io::Error::other)? {
            let newest = self.list(user.id).await?.first().map(|k| k.made);
            let today = clock::now().div_euclid(DAY);
            if newest.is_none_or(|made| made.div_euclid(DAY) < today)
                && self.keep(&*self.spaces.of(user.id).await?).await?
            {
                tracing::info!(user = user.id.0, "backup made");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_year_of_copies_thins_out() {
        let kept = |made| Kept {
            made,
            size: 1,
            hash: "x".into(),
        };
        let now = 20_000 * DAY + 3600;
        let mut all: Vec<Kept> = (0..500).map(|i| kept(now - i * DAY)).collect();
        // Eight more on the same day.
        let extra: Vec<Kept> = (1..9).map(|i| kept(now - i * 60)).collect();
        all.splice(1..1, extra);
        let gone: Vec<i64> = too_many(&all, now).iter().map(|k| k.made).collect();
        all.retain(|k| !gone.contains(&k.made));
        let days: Vec<i64> = all.iter().map(|k| (now - k.made).div_euclid(DAY)).collect();
        assert_eq!(days[..5], [0; 5]);
        assert_eq!(days[5..18], (1..14).collect::<Vec<_>>()[..]);
        assert!((10..=13).contains(&(days.len() - 18)), "{days:?}");
        assert!(days.iter().all(|d| *d < 366));
        assert!(too_many(&all, now).is_empty(), "nothing more goes");
    }

    #[test]
    fn other_files_are_refused() {
        assert!(read(b"\x89PNG").is_err());
        assert!(read(b"{\"wickit\":1}").is_err());
        let empty = |form| {
            format!(
                r#"{{"wickit":{form},"name":"","made":1,"state":{{}},"alerts":[],"scripts":[]}}"#
            )
        };
        assert!(read(empty(1).as_bytes()).is_ok());
        assert_eq!(
            read(empty(2).as_bytes()).err(),
            Some("This file is from a newer Wickit. Update this one first.")
        );
    }
}
