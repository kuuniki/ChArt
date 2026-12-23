//! Accounts: who someone is, how they got in, and on which browsers they are signed in.
//!
//! There are three ways in. A passkey, a login that Tailscale vouches for, or a one-time code. Each of
//! them ends in a session: a random secret in a cookie, of which only the hash is saved here.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::http::{HeaderMap, header};
use ring::rand::{SecureRandom as _, SystemRandom};
use rusqlite::types::{ToSql, ToSqlOutput};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::{
    auth::{Auth, Identity},
    clock,
    store::Store,
};

mod cbor;
pub mod db;
pub mod webauthn;

use db::{Code, Kind, Passkey, Session, User};
use webauthn::Site;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct UserId(pub i64);

impl UserId {
    /// Invites others, and the keys of the data services are theirs.
    pub const OWNER: Self = Self(1);
}

impl ToSql for UserId {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

/// Who sent a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Who {
    pub user: UserId,
    /// The hash of the session. `None` where nobody has to sign in.
    pub session: Option<Arc<str>>,
}

/// Why something did not happen, in words for the person.
#[derive(Debug)]
pub enum Refusal {
    No(&'static str),
    /// Too many tries.
    Wait,
    Storage(rusqlite::Error),
}

impl From<rusqlite::Error> for Refusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e)
    }
}

type Result<T> = std::result::Result<T, Refusal>;

const COOKIE: &str = "__Host-wickit";
/// Browsers cut anything longer.
const COOKIE_AGE: i64 = 400 * 86_400;
/// A browser that was not used for so long is signed out.
const IDLE: i64 = 90 * 86_400;
const SEEN_EVERY: i64 = 3600;
const MOST_SESSIONS: usize = 50;
const MOST_PASSKEYS: usize = 20;
const MOST_INVITES: usize = 20;
/// How long a question to a passkey stays open.
const PATIENCE: i64 = 5 * 60;
const MOST_ASKED: usize = 500;
/// Wrong codes before nobody can try any more for a while.
const TRIES: u32 = 10;
const TRIES_IN: i64 = 10 * 60;
const DEVICE_CODE: i64 = 10 * 60;
const OWNER_CODE: i64 = 60 * 60;
const INVITE: i64 = 7 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    SignIn,
    Add(UserId),
}

pub struct Accounts {
    store: Arc<Store>,
    auth: Arc<dyn Auth>,
    /// By the hash of their secret.
    sessions: Mutex<HashMap<Arc<str>, (UserId, i64)>>,
    /// Questions to passkeys that wait for an answer.
    asked: Mutex<HashMap<String, (Purpose, i64)>>,
    /// Wrong codes, and since when.
    misses: Mutex<(u32, i64)>,
}

/// Someone who just got in. The secret goes to their browser and is not kept here.
pub struct Entered {
    pub user: User,
    /// The hash of the secret.
    pub session: String,
    pub cookie: String,
}

/// What a passkey answers when it signs in.
pub struct Answer {
    pub id: String,
    pub client_data: Vec<u8>,
    pub data: Vec<u8>,
    pub signature: Vec<u8>,
    /// Whose passkey it says it is.
    pub handle: Option<Vec<u8>>,
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system has random numbers");
    bytes
}

fn hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Without letters that look like others.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn make_code(letters: usize) -> String {
    let bytes = random::<32>();
    let letter = |b: &u8| char::from(LETTERS[usize::from(b % 32)]);
    bytes[..letters].iter().map(letter).collect()
}

/// In groups of four.
fn pretty(code: &str) -> String {
    let letters: Vec<char> = code.chars().collect();
    let groups: Vec<String> = letters.chunks(4).map(|c| c.iter().collect()).collect();
    groups.join("-")
}

/// Makes a code and saves its hash.
fn new_code(
    store: &Store,
    kind: Kind,
    user: Option<UserId>,
    name: String,
    lasts: Option<i64>,
) -> rusqlite::Result<(String, Option<i64>)> {
    let letters = if kind == Kind::Device { 8 } else { 20 };
    let (code, now) = (make_code(letters), clock::now());
    let ends = lasts.map(|s| now + s);
    store.add_code(&Code {
        hash: hash(&code),
        kind,
        user,
        name,
        made: now,
        ends,
    })?;
    Ok((pretty(&code), ends))
}

/// For the log or the terminal of the server, when nobody can get in as the owner.
pub fn owner_code(store: &Store) -> rusqlite::Result<String> {
    let made = new_code(store, Kind::Owner, None, String::new(), Some(OWNER_CODE))?;
    Ok(made.0)
}

/// However it was typed.
fn plain(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect()
}

/// A name that a person gave to something, or `None` when nothing is left of it.
pub fn tidy(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(40).collect();
    let name = name.trim_end().to_owned();
    (!name.is_empty()).then_some(name)
}

/// "Firefox on Linux", from what the browser says about itself.
pub fn browser(headers: &HeaderMap) -> String {
    let agent = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok());
    let agent = agent.unwrap_or_default();
    let first = |all: &[(&str, &'static str)]| {
        let hit = all.iter().find(|(mark, _)| agent.contains(mark));
        hit.map(|(_, name)| *name)
    };
    let app = first(&[
        ("FxiOS", "Firefox"),
        ("Firefox", "Firefox"),
        ("EdgiOS", "Edge"),
        ("Edg", "Edge"),
        ("OPR", "Opera"),
        ("Vivaldi", "Vivaldi"),
        ("CriOS", "Chrome"),
        ("Chrome", "Chrome"),
        ("Safari", "Safari"),
        // An app on the Home Screen of an iPhone leaves out the browser.
        ("AppleWebKit", "Wickit app"),
    ]);
    let system = first(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Mac OS X", "Mac"),
        ("CrOS", "Chromebook"),
        ("Linux", "Linux"),
    ]);
    match (app, system) {
        (Some(app), Some(system)) => format!("{app} on {system}"),
        (None, Some(system)) => format!("A browser on {system}"),
        (Some(app), None) => app.into(),
        (None, None) => "A browser".into(),
    }
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    let all = headers.get_all(header::COOKIE).iter();
    all.filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// The cookie that makes a browser forget who it is.
pub fn no_cookie() -> String {
    format!("{COOKIE}=; Path=/; Max-Age=0; Secure; HttpOnly; SameSite=Strict")
}

fn site(headers: &HeaderMap) -> Result<Site> {
    // The guard compared it with the host, so it is the address of our own page.
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok());
    origin
        .and_then(Site::of)
        .ok_or(Refusal::No("The browser did not say where the page is."))
}

impl Accounts {
    pub fn open(store: Arc<Store>, auth: Arc<dyn Auth>) -> rusqlite::Result<Self> {
        store.forget_sessions(clock::now() - IDLE)?;
        let known = store.sessions()?.into_iter();
        let sessions = known.map(|s| (s.hash.into(), (s.user, s.seen))).collect();
        if auth.everyone_is_owner() && store.user(UserId::OWNER)?.is_none() {
            store.claim("Local", None, clock::now())?;
        }
        Ok(Self {
            store,
            auth,
            sessions: Mutex::new(sessions),
            asked: Mutex::default(),
            misses: Mutex::default(),
        })
    }

    async fn call<T, F>(&self, f: F) -> rusqlite::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Store) -> rusqlite::Result<T> + Send + 'static,
    {
        self.store.call(f).await
    }

    /// Who sent this, going by the session alone.
    pub async fn who(&self, headers: &HeaderMap) -> rusqlite::Result<Option<Who>> {
        if self.auth.everyone_is_owner() {
            return Ok(Some(Who {
                user: UserId::OWNER,
                session: None,
            }));
        }
        let Some(secret) = cookie(headers) else {
            return Ok(None);
        };
        let (hash, now) = (hash(secret), clock::now());
        let (who, late) = {
            let mut all = self.sessions.lock().unwrap();
            let Some((key, _)) = all.get_key_value(&*hash) else {
                return Ok(None);
            };
            let key = key.clone();
            let (user, seen) = all.get_mut(&key).expect("it was just there");
            if *seen + IDLE < now {
                all.remove(&key);
                return Ok(None);
            }
            let late = *seen + SEEN_EVERY < now;
            if late {
                *seen = now;
            }
            let who = Who {
                user: *user,
                session: Some(key),
            };
            (who, late)
        };
        if late {
            self.call(move |s| s.session_seen(&hash, now)).await?;
        }
        Ok(Some(who))
    }

    /// The person whom Tailscale vouches for, when that alone lets them in.
    pub async fn vouched(&self, headers: &HeaderMap) -> rusqlite::Result<Option<String>> {
        let Some(Identity { login, name }) = self.auth.identify(headers) else {
            return Ok(None);
        };
        self.call(move |s| {
            if s.unclaimed()? {
                return Ok(Some(name));
            }
            let user = s.user_by_login(&login)?.filter(|u| u.direct);
            Ok(user.map(|u| u.name))
        })
        .await
    }

    /// Lets in whom Tailscale vouches for. The very first one becomes the owner.
    pub async fn enter_vouched(&self, headers: &HeaderMap) -> Result<Entered> {
        let no = Refusal::No("Tailscale does not know who you are. Use a passkey or a code.");
        let Identity { login, name } = self.auth.identify(headers).ok_or(no)?;
        let user = self
            .call(move |s| {
                let short = login.split('@').next().unwrap_or(&login);
                let name = tidy(if name == login { short } else { &name });
                let name = name.unwrap_or_else(|| "Owner".into());
                if let Some(owner) = s.claim(&name, Some(&login), clock::now())? {
                    tracing::info!("this Wickit has an owner now");
                    return Ok(Some(owner));
                }
                let user = s.user_by_login(&login)?.filter(|u| u.direct);
                // Accounts from before there were names are called like their login.
                if let Some(mut user) = user.clone()
                    && user.name == login
                {
                    s.rename_user(user.id, &name)?;
                    user.name = name;
                    return Ok(Some(user));
                }
                Ok(user)
            })
            .await?;
        let no = Refusal::No("Your Tailscale login has no account here. Ask for an invitation.");
        self.enter(user.ok_or(no)?, headers, "tailscale").await
    }

    /// Starts a session.
    async fn enter(&self, user: User, headers: &HeaderMap, way: &str) -> Result<Entered> {
        let secret = webauthn::encode(&random::<32>());
        let (hash, now) = (hash(&secret), clock::now());
        let session = Session {
            hash: hash.clone(),
            user: user.id,
            name: browser(headers),
            way: way.to_owned(),
            made: now,
            seen: now,
        };
        // The same browser signing in again replaces its old session.
        let old = self.who(headers).await?.and_then(|w| w.session);
        let replaced = old.as_deref().map(str::to_owned);
        self.call(move |s| s.add_session(&session, replaced.as_deref()))
            .await?;
        if let Some(old) = old {
            self.end(&old).await?;
        }
        let old = {
            let mut all = self.sessions.lock().unwrap();
            all.insert(hash.as_str().into(), (user.id, now));
            let mut mine: Vec<_> = all.iter().filter(|(_, (u, _))| *u == user.id).collect();
            mine.sort_by_key(|(_, (_, seen))| std::cmp::Reverse(*seen));
            let old = mine.into_iter().skip(MOST_SESSIONS).map(|(h, _)| h.clone());
            old.collect::<Vec<_>>()
        };
        for hash in old {
            self.end(&hash).await?;
        }
        tracing::info!(user = user.id.0, way, "signed in");
        let cookie = format!(
            "{COOKIE}={secret}; Path=/; Max-Age={COOKIE_AGE}; Secure; HttpOnly; SameSite=Strict"
        );
        Ok(Entered {
            user,
            session: hash,
            cookie,
        })
    }

    /// Ends a session. Its open pages have to be told by the caller.
    pub async fn end(&self, session: &str) -> rusqlite::Result<()> {
        self.sessions.lock().unwrap().remove(session);
        let session = session.to_owned();
        self.call(move |s| s.remove_session(&session)).await
    }

    fn ask(&self, purpose: Purpose) -> String {
        let (challenge, now) = (webauthn::encode(&random::<32>()), clock::now());
        let mut asked = self.asked.lock().unwrap();
        asked.retain(|_, (_, ends)| *ends > now);
        if asked.len() >= MOST_ASKED {
            let oldest = asked.iter().min_by_key(|(_, (_, ends))| *ends);
            if let Some(oldest) = oldest.map(|(c, _)| c.clone()) {
                asked.remove(&oldest);
            }
        }
        asked.insert(challenge.clone(), (purpose, now + PATIENCE));
        challenge
    }

    /// Whether this answers a question that is still open. Each can be answered once.
    fn answers(&self, client_data: &[u8], purpose: Purpose) -> Result<()> {
        let late = Refusal::No("This took too long. Try again.");
        let challenge = webauthn::challenge(client_data).map_err(flawed)?;
        let asked = self.asked.lock().unwrap().remove(&challenge);
        match asked {
            Some((p, ends)) if p == purpose && ends > clock::now() => Ok(()),
            _ => Err(late),
        }
    }

    /// The question to a passkey that signs someone in.
    pub fn ask_to_enter(&self, headers: &HeaderMap) -> Result<(String, Site)> {
        Ok((self.ask(Purpose::SignIn), site(headers)?))
    }

    pub async fn enter_with_passkey(&self, answer: Answer, headers: &HeaderMap) -> Result<Entered> {
        let unknown = "This passkey does not belong to an account here. It may have been removed.";
        let site = site(headers)?;
        self.answers(&answer.client_data, Purpose::SignIn)?;
        let id = answer.id.clone();
        let found = self
            .call(move |s| {
                let Some(passkey) = s.passkey(&id)? else {
                    return Ok(None);
                };
                Ok(s.user(passkey.user)?.map(|user| (passkey, user)))
            })
            .await?;
        let (passkey, user) = found.ok_or(Refusal::No(unknown))?;
        let handle = answer.handle.as_deref();
        if handle.is_some_and(|h| webauthn::encode(h) != user_handle(&user)) {
            return Err(Refusal::No(unknown));
        }
        let Answer {
            client_data,
            data,
            signature,
            ..
        } = answer;
        let count = webauthn::verify(&client_data, &data, &signature, &passkey.key, &site)
            .map_err(flawed)?;
        if count <= passkey.count && passkey.count > 0 {
            // Synced passkeys do not count at all. One that does may have been copied.
            tracing::warn!(user = user.id.0, "a passkey counted backwards");
        }
        let now = clock::now();
        self.call(move |s| s.passkey_used(&passkey.id, count, now))
            .await?;
        self.enter(user, headers, "passkey").await
    }

    /// The question to make a passkey for this person, with the ones they have.
    pub async fn ask_for_passkey(
        &self,
        of: UserId,
        headers: &HeaderMap,
    ) -> Result<(String, Site, User, Vec<Passkey>)> {
        let site = site(headers)?;
        let (user, have) = self
            .call(move |s| Ok((s.user(of)?, s.passkeys(of)?)))
            .await?;
        let user = user.ok_or(GONE)?;
        if have.len() >= MOST_PASSKEYS {
            return Err(Refusal::No("20 passkeys are enough. Remove one first."));
        }
        Ok((self.ask(Purpose::Add(of)), site, user, have))
    }

    pub async fn add_passkey(
        &self,
        of: UserId,
        client_data: &[u8],
        attestation: &[u8],
        headers: &HeaderMap,
    ) -> Result<Passkey> {
        let site = site(headers)?;
        self.answers(client_data, Purpose::Add(of))?;
        let made = webauthn::register(client_data, attestation, &site).map_err(flawed)?;
        let passkey = Passkey {
            id: webauthn::encode(&made.id),
            user: of,
            name: made
                .keeper
                .map_or_else(|| browser(headers), ToOwned::to_owned),
            host: site.host,
            key: made.key,
            count: made.count,
            made: clock::now(),
            used: None,
        };
        let copy = passkey.clone();
        if !self.call(move |s| s.add_passkey(&copy)).await? {
            return Err(Refusal::No("This passkey is already saved."));
        }
        tracing::info!(user = of.0, "passkey added");
        Ok(passkey)
    }

    /// Never takes away the last way in.
    pub async fn remove_passkey(&self, of: UserId, id: String) -> Result<()> {
        let done = self
            .call(move |s| {
                let others = s.passkeys(of)?.iter().any(|p| p.id != id);
                let direct = s.user(of)?.is_some_and(|u| u.direct && u.login.is_some());
                if !others && !direct {
                    return Ok(false);
                }
                s.remove_passkey(of, &id)?;
                Ok(true)
            })
            .await?;
        if done {
            Ok(())
        } else {
            Err(Refusal::No(
                "This is your only way in. Add another passkey first.",
            ))
        }
    }

    pub async fn rename(&self, of: UserId, name: &str) -> Result<()> {
        let name = tidy(name).ok_or(Refusal::No("A name needs at least one letter."))?;
        Ok(self.call(move |s| s.rename_user(of, &name)).await?)
    }

    pub async fn rename_passkey(&self, of: UserId, id: String, name: &str) -> Result<()> {
        let name = tidy(name).ok_or(Refusal::No("A name needs at least one letter."))?;
        self.call(move |s| s.rename_passkey(of, &id, &name)).await?;
        Ok(())
    }

    /// Whether the login at Tailscale is enough to get in.
    pub async fn set_direct(&self, of: UserId, on: bool) -> Result<()> {
        let done = self
            .call(move |s| {
                if !on && s.passkeys(of)?.is_empty() {
                    return Ok(false);
                }
                s.set_direct(of, on)?;
                Ok(true)
            })
            .await?;
        if done {
            Ok(())
        } else {
            Err(Refusal::No("Add a passkey first, or you could not get in."))
        }
    }

    async fn code(
        &self,
        kind: Kind,
        user: Option<UserId>,
        name: String,
        lasts: Option<i64>,
    ) -> rusqlite::Result<(String, Option<i64>)> {
        self.call(move |s| new_code(s, kind, user, name, lasts))
            .await
    }

    /// Lets this person in on one more device within ten minutes.
    pub async fn device_code(&self, of: UserId) -> rusqlite::Result<(String, Option<i64>)> {
        self.code(Kind::Device, Some(of), String::new(), Some(DEVICE_CODE))
            .await
    }

    /// For someone who lost every other way in. Replaces the one before.
    pub async fn recovery_code(&self, of: UserId) -> rusqlite::Result<String> {
        let made = self.code(Kind::Recovery, Some(of), String::new(), None);
        Ok(made.await?.0)
    }

    pub async fn invite(&self, name: &str) -> Result<(String, Option<i64>)> {
        let open = self.call(|s| s.codes(clock::now())).await?;
        if open.iter().filter(|c| c.kind == Kind::Invite).count() >= MOST_INVITES {
            return Err(Refusal::No("20 invitations are open. Take one back first."));
        }
        let name = tidy(name).unwrap_or_default();
        Ok(self.code(Kind::Invite, None, name, Some(INVITE)).await?)
    }

    fn may_try(&self) -> Result<()> {
        let (count, since) = *self.misses.lock().unwrap();
        if count >= TRIES && since + TRIES_IN > clock::now() {
            Err(Refusal::Wait)
        } else {
            Ok(())
        }
    }

    fn missed(&self) {
        let now = clock::now();
        let mut misses = self.misses.lock().unwrap();
        if misses.1 + TRIES_IN <= now {
            *misses = (0, now);
        }
        misses.0 += 1;
    }

    async fn find_code(&self, code: &str) -> Result<Code> {
        self.may_try()?;
        let hash = hash(&plain(code));
        let found = self.call(move |s| s.code(&hash, clock::now())).await?;
        found.ok_or_else(|| {
            self.missed();
            Refusal::No("This code is wrong or no longer works.")
        })
    }

    /// Lets someone in with a code. With an invitation, `name` makes an account. Without a name, the
    /// invitation stays and the answer says for whom it is.
    pub async fn enter_with_code(
        &self,
        code: &str,
        name: Option<&str>,
        headers: &HeaderMap,
    ) -> Result<std::result::Result<Entered, String>> {
        let code = self.find_code(code).await?;
        let used = "This code was already used.";
        let new = match code.kind {
            Kind::Invite => true,
            Kind::Owner => self.call(|s| s.unclaimed()).await?,
            Kind::Device | Kind::Recovery => false,
        };
        let name = match (new, name) {
            (true, None) => return Ok(Err(code.name)),
            (true, Some(name)) => {
                Some(tidy(name).ok_or(Refusal::No("A name needs at least one letter."))?)
            }
            (false, _) => None,
        };
        let login = self.auth.identify(headers).map(|i| i.login);
        let hash = code.hash.clone();
        let user = self
            .call(move |s| {
                if !s.use_code(&hash)? {
                    return Ok(None);
                }
                let now = clock::now();
                match (code.kind, name) {
                    (Kind::Invite, Some(name)) => {
                        s.add_user(&name, login.as_deref(), now).map(Some)
                    }
                    (Kind::Owner, Some(name)) => s.claim(&name, login.as_deref(), now),
                    (Kind::Owner, None) => s.user(UserId::OWNER),
                    _ => code.user.map_or(Ok(None), |id| s.user(id)),
                }
            })
            .await?;
        let way = match code.kind {
            Kind::Device => "device",
            Kind::Recovery => "recovery",
            Kind::Invite | Kind::Owner => "invitation",
        };
        let user = user.ok_or(Refusal::No(used))?;
        Ok(Ok(self.enter(user, headers, way).await?))
    }

    /// Removes a person with everything they have here. `stop` ends what runs for them, once they
    /// cannot start it again.
    pub async fn remove(&self, user: UserId, stop: impl FnOnce() + Send) -> Result<()> {
        if user == UserId::OWNER {
            return Err(Refusal::No("The owner cannot be removed."));
        }
        self.sessions
            .lock()
            .unwrap()
            .retain(|_, (of, _)| *of != user);
        stop();
        self.call(move |s| s.remove_user(user)).await?;
        tracing::info!(user = user.0, "account removed");
        Ok(())
    }
}

const GONE: Refusal = Refusal::No("This account no longer exists.");

/// What passkeys store as the id of the person, as text for the browser.
pub fn user_handle(user: &User) -> String {
    webauthn::encode(user.handle.as_bytes())
}

/// One sentence for the person. The details are for the log.
fn flawed(why: webauthn::Flaw) -> Refusal {
    tracing::warn!(why, "a passkey was refused");
    Refusal::No("This passkey could not be checked. Try again.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_survive_being_typed() {
        let code = make_code(20);
        assert_eq!(plain(&pretty(&code)), code);
        assert_eq!(pretty("ABCDEFGH"), "ABCD-EFGH");
        assert_eq!(plain(" ab0o-i1l2 "), "AB001112");
        assert_ne!(make_code(8), make_code(8));
    }

    #[test]
    fn browsers_have_names() {
        let name = |agent: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::USER_AGENT, agent.parse().unwrap());
            browser(&headers)
        };
        let iphone = "Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko)";
        assert_eq!(
            name(&format!(
                "{iphone} FxiOS/159.0 Mobile/15E148 Safari/605.1.15"
            )),
            "Firefox on iPhone"
        );
        assert_eq!(
            name(&format!("{iphone} Version/26.1 Mobile/15E148 Safari/604.1")),
            "Safari on iPhone"
        );
        assert_eq!(
            name(&format!("{iphone} Mobile/15E148")),
            "Wickit app on iPhone"
        );
        assert_eq!(
            name("Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0"),
            "Firefox on Linux"
        );
        assert_eq!(
            name(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36 Edg/150.0.0.0"
            ),
            "Edge on Windows"
        );
        assert_eq!(name("curl/8"), "A browser");
    }

    #[test]
    fn names_are_tidied() {
        assert_eq!(tidy("  Ada \n"), Some("Ada".into()));
        assert_eq!(tidy(" \u{7} "), None);
        assert_eq!(tidy(&"x".repeat(100)).unwrap().len(), 40);
    }

    #[test]
    fn our_cookie_is_found_among_others() {
        let mut headers = HeaderMap::new();
        headers.append(
            header::COOKIE,
            "a=1; __Host-wickit=abc; b=2".parse().unwrap(),
        );
        assert_eq!(cookie(&headers), Some("abc"));
        headers.clear();
        headers.append(header::COOKIE, "__Host-wickitty=abc".parse().unwrap());
        assert_eq!(cookie(&headers), None);
    }
}
