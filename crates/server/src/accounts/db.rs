//! People, their passkeys, the browsers they are signed in on, and one-time codes.

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;

use super::UserId;
use crate::store::{Result, Store};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS users(
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, handle TEXT NOT NULL UNIQUE,
    login TEXT UNIQUE, direct INTEGER NOT NULL, made INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS passkeys(
    id TEXT PRIMARY KEY, user INTEGER NOT NULL, name TEXT NOT NULL, host TEXT NOT NULL,
    key BLOB NOT NULL, count INTEGER NOT NULL, made INTEGER NOT NULL, used INTEGER
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS sessions(
    hash TEXT PRIMARY KEY, user INTEGER NOT NULL, name TEXT NOT NULL, way TEXT NOT NULL,
    made INTEGER NOT NULL, seen INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS codes(
    hash TEXT PRIMARY KEY, kind TEXT NOT NULL, user INTEGER, name TEXT NOT NULL,
    made INTEGER NOT NULL, ends INTEGER
) WITHOUT ROWID;
";

/// Every table with something of one person in it. All have a column `user`.
const PERSONAL: [&str; 8] = [
    "passkeys", "sessions", "codes", "state", "alerts", "firings", "devices", "scripts",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub name: String,
    /// What passkeys call this person. Random, so that it says nothing.
    pub handle: String,
    /// The login at Tailscale that belongs to this person.
    pub login: Option<String>,
    /// Whether that login alone is enough.
    pub direct: bool,
    pub made: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Passkey {
    pub id: String,
    pub name: String,
    /// The host it works for.
    pub host: String,
    #[serde(skip)]
    pub user: UserId,
    #[serde(skip)]
    pub key: Vec<u8>,
    #[serde(skip)]
    pub count: u32,
    pub made: i64,
    pub used: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// Of the secret that only the browser has.
    pub hash: String,
    pub user: UserId,
    /// The browser, in words.
    pub name: String,
    /// How it was let in.
    pub way: String,
    pub made: i64,
    pub seen: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Signs one more device in.
    Device,
    /// Makes a new account.
    Invite,
    /// Makes the first account, or lets its owner back in.
    Owner,
    /// Kept by the person for when everything else is lost.
    Recovery,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Device, Self::Invite, Self::Owner, Self::Recovery];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Device => "device",
            Self::Invite => "invite",
            Self::Owner => "owner",
            Self::Recovery => "recovery",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    pub hash: String,
    pub kind: Kind,
    pub user: Option<UserId>,
    /// For whom an invitation is.
    pub name: String,
    pub made: i64,
    pub ends: Option<i64>,
}

fn user(r: &Row<'_>) -> Result<User> {
    Ok(User {
        id: UserId(r.get(0)?),
        name: r.get(1)?,
        handle: r.get(2)?,
        login: r.get(3)?,
        direct: r.get(4)?,
        made: r.get(5)?,
    })
}

const USER: &str = "SELECT id, name, handle, login, direct, made FROM users";

fn passkey(r: &Row<'_>) -> Result<Passkey> {
    Ok(Passkey {
        id: r.get(0)?,
        user: UserId(r.get(1)?),
        name: r.get(2)?,
        host: r.get(3)?,
        key: r.get(4)?,
        count: r.get(5)?,
        made: r.get(6)?,
        used: r.get(7)?,
    })
}

const PASSKEY: &str = "SELECT id, user, name, host, key, count, made, used FROM passkeys";

fn session(r: &Row<'_>) -> Result<Session> {
    Ok(Session {
        hash: r.get(0)?,
        user: UserId(r.get(1)?),
        name: r.get(2)?,
        way: r.get(3)?,
        made: r.get(4)?,
        seen: r.get(5)?,
    })
}

fn code(r: &Row<'_>) -> Result<Code> {
    let kind: String = r.get(1)?;
    let kind = Kind::ALL.into_iter().find(|k| k.as_str() == kind);
    Ok(Code {
        hash: r.get(0)?,
        kind: kind.ok_or(rusqlite::Error::InvalidQuery)?,
        user: r.get::<_, Option<i64>>(2)?.map(UserId),
        name: r.get(3)?,
        made: r.get(4)?,
        ends: r.get(5)?,
    })
}

const CODE: &str = "SELECT hash, kind, user, name, made, ends FROM codes";

fn all<T>(db: &Connection, sql: &str, f: fn(&Row<'_>) -> Result<T>) -> Result<Vec<T>> {
    db.prepare(sql)?.query_map([], f)?.collect()
}

fn add_user(
    db: &Connection,
    id: Option<UserId>,
    name: &str,
    login: Option<&str>,
    now: i64,
) -> Result<User> {
    db.execute(
        "INSERT INTO users(id, name, handle, login, direct, made)
         VALUES(?1, ?2, lower(hex(randomblob(16))), ?3, 1, ?4)",
        params![id, name, login, now],
    )?;
    let id = db.last_insert_rowid();
    db.query_row(&format!("{USER} WHERE id = ?"), [id], user)
}

impl Store {
    pub fn users(&self) -> Result<Vec<User>> {
        all(&self.db(), &format!("{USER} ORDER BY id"), user)
    }

    pub fn user(&self, id: UserId) -> Result<Option<User>> {
        let db = self.db();
        db.query_row(&format!("{USER} WHERE id = ?"), [id], user)
            .optional()
    }

    pub fn user_by_login(&self, login: &str) -> Result<Option<User>> {
        let db = self.db();
        db.query_row(&format!("{USER} WHERE login = ?"), [login], user)
            .optional()
    }

    /// Nobody can get in as the owner yet, so whoever comes first may be it.
    pub fn unclaimed(&self) -> Result<bool> {
        unclaimed(&self.db())
    }

    /// Makes this login the owner unless there is one.
    pub fn claim(&self, name: &str, login: Option<&str>, now: i64) -> Result<Option<User>> {
        let mut db = self.db();
        let tx = db.transaction()?;
        if !unclaimed(&tx)? {
            return Ok(None);
        }
        let known = tx.execute(
            "UPDATE users SET name = ?2, login = ?3, direct = 1 WHERE id = ?1",
            params![UserId::OWNER, name, login],
        )?;
        let owner = if known == 0 {
            add_user(&tx, Some(UserId::OWNER), name, login, now)?
        } else {
            let sql = format!("{USER} WHERE id = ?");
            tx.query_row(&sql, [UserId::OWNER], user)?
        };
        tx.commit()?;
        Ok(Some(owner))
    }

    /// A login that already belongs to someone is left out.
    pub fn add_user(&self, name: &str, login: Option<&str>, now: i64) -> Result<User> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let taken: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM users WHERE login = ?)",
            [login],
            |r| r.get(0),
        )?;
        let made = add_user(&tx, None, name, login.filter(|_| !taken), now)?;
        tx.commit()?;
        Ok(made)
    }

    pub fn rename_user(&self, id: UserId, name: &str) -> Result<()> {
        let sql = "UPDATE users SET name = ?2 WHERE id = ?1";
        self.db().execute(sql, params![id, name]).map(|_| ())
    }

    pub fn set_direct(&self, id: UserId, on: bool) -> Result<()> {
        let sql = "UPDATE users SET direct = ?2 WHERE id = ?1";
        self.db().execute(sql, params![id, on]).map(|_| ())
    }

    /// Removes a person and everything of theirs.
    pub fn remove_user(&self, id: UserId) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM deliveries WHERE device IN (SELECT id FROM devices WHERE user = ?)",
            [id],
        )?;
        for table in PERSONAL {
            tx.execute(&format!("DELETE FROM {table} WHERE user = ?"), [id])?;
        }
        tx.execute("DELETE FROM users WHERE id = ?", [id])?;
        tx.commit()
    }

    pub fn passkeys(&self, of: UserId) -> Result<Vec<Passkey>> {
        let db = self.db();
        let mut all = db.prepare(&format!("{PASSKEY} WHERE user = ? ORDER BY made, id"))?;
        all.query_map([of], passkey)?.collect()
    }

    pub fn passkey(&self, id: &str) -> Result<Option<Passkey>> {
        let db = self.db();
        db.query_row(&format!("{PASSKEY} WHERE id = ?"), [id], passkey)
            .optional()
    }

    /// False when this passkey is already known.
    pub fn add_passkey(&self, p: &Passkey) -> Result<bool> {
        let added = self.db().execute(
            "INSERT OR IGNORE INTO passkeys(id, user, name, host, key, count, made, used)
             VALUES(?, ?, ?, ?, ?, ?, ?, ?)",
            params![p.id, p.user, p.name, p.host, p.key, p.count, p.made, p.used],
        )?;
        Ok(added > 0)
    }

    pub fn passkey_used(&self, id: &str, count: u32, now: i64) -> Result<()> {
        let sql = "UPDATE passkeys SET count = ?2, used = ?3 WHERE id = ?1";
        self.db().execute(sql, params![id, count, now]).map(|_| ())
    }

    pub fn rename_passkey(&self, of: UserId, id: &str, name: &str) -> Result<bool> {
        let sql = "UPDATE passkeys SET name = ?3 WHERE id = ?2 AND user = ?1";
        Ok(self.db().execute(sql, params![of, id, name])? > 0)
    }

    pub fn remove_passkey(&self, of: UserId, id: &str) -> Result<bool> {
        let sql = "DELETE FROM passkeys WHERE id = ?2 AND user = ?1";
        Ok(self.db().execute(sql, params![of, id])? > 0)
    }

    pub fn sessions(&self) -> Result<Vec<Session>> {
        let sql = "SELECT hash, user, name, way, made, seen FROM sessions ORDER BY seen DESC";
        all(&self.db(), sql, session)
    }

    /// Notifications of the session before it in the same browser go on.
    pub fn add_session(&self, s: &Session, before: Option<&str>) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO sessions(hash, user, name, way, made, seen) VALUES(?, ?, ?, ?, ?, ?)",
            params![s.hash, s.user, s.name, s.way, s.made, s.seen],
        )?;
        tx.execute(
            "UPDATE devices SET session = ?1 WHERE session = ?2 AND user = ?3",
            params![s.hash, before, s.user],
        )?;
        tx.commit()
    }

    pub fn session_seen(&self, hash: &str, now: i64) -> Result<()> {
        let sql = "UPDATE sessions SET seen = ?2 WHERE hash = ?1";
        self.db().execute(sql, params![hash, now]).map(|_| ())
    }

    /// A browser that is signed out hears about no more alerts either.
    pub fn remove_session(&self, hash: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM deliveries WHERE device IN (SELECT id FROM devices WHERE session = ?)",
            [hash],
        )?;
        tx.execute("DELETE FROM devices WHERE session = ?", [hash])?;
        tx.execute("DELETE FROM sessions WHERE hash = ?", [hash])?;
        tx.commit()
    }

    /// Browsers that have not been here for a long time. Their notifications go on.
    pub fn forget_sessions(&self, before: i64) -> Result<()> {
        let sql = "DELETE FROM sessions WHERE seen < ?";
        self.db().execute(sql, [before]).map(|_| ())
    }

    pub fn add_code(&self, c: &Code) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM codes WHERE ends < ?", [c.made])?;
        if c.kind != Kind::Invite {
            // Only the newest of these counts.
            tx.execute(
                "DELETE FROM codes WHERE kind = ? AND user IS ?",
                params![c.kind.as_str(), c.user],
            )?;
        }
        tx.execute(
            "INSERT INTO codes(hash, kind, user, name, made, ends) VALUES(?, ?, ?, ?, ?, ?)",
            params![c.hash, c.kind.as_str(), c.user, c.name, c.made, c.ends],
        )?;
        tx.commit()
    }

    /// Codes that still work.
    pub fn codes(&self, now: i64) -> Result<Vec<Code>> {
        let db = self.db();
        let sql = format!("{CODE} WHERE ends IS NULL OR ends >= ? ORDER BY made, name");
        db.prepare(&sql)?.query_map([now], code)?.collect()
    }

    pub fn code(&self, hash: &str, now: i64) -> Result<Option<Code>> {
        let sql = format!("{CODE} WHERE hash = ?1 AND (ends IS NULL OR ends >= ?2)");
        let db = self.db();
        db.query_row(&sql, params![hash, now], code).optional()
    }

    /// False when it was already gone: a code works once.
    pub fn use_code(&self, hash: &str) -> Result<bool> {
        let sql = "DELETE FROM codes WHERE hash = ?";
        Ok(self.db().execute(sql, [hash])? > 0)
    }
}

fn unclaimed(db: &Connection) -> Result<bool> {
    let taken: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM users u WHERE id = ?1
         AND (login IS NOT NULL OR EXISTS(SELECT 1 FROM passkeys WHERE user = u.id)))",
        [UserId::OWNER],
        |r| r.get(0),
    )?;
    Ok(!taken)
}
