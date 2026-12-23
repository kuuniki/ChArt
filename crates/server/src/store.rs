//! SQLite storage. One connection, only ever touched from blocking threads.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use serde_json::value::RawValue;
use wickit_core::{Bar, Timeframe};

use crate::accounts::{self, UserId};

/// What `PRAGMA user_version` says about a database of this program.
const VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS series(
    id INTEGER PRIMARY KEY,
    symbol TEXT NOT NULL,
    tf TEXT NOT NULL,
    origin INTEGER,
    UNIQUE(symbol, tf)
);
CREATE TABLE IF NOT EXISTS bars(
    series_id INTEGER NOT NULL,
    t INTEGER NOT NULL,
    o REAL NOT NULL, h REAL NOT NULL, l REAL NOT NULL, c REAL NOT NULL, v REAL NOT NULL,
    PRIMARY KEY(series_id, t)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS ranges(
    series_id INTEGER NOT NULL,
    start INTEGER NOT NULL,
    stop INTEGER NOT NULL,
    PRIMARY KEY(series_id, start)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS state(
    user INTEGER NOT NULL, key TEXT NOT NULL, rev INTEGER NOT NULL, json TEXT NOT NULL,
    PRIMARY KEY(user, key)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
";

/// Before there were accounts, everything belonged to one person: now the owner.
const TO_ACCOUNTS: &str = "
INSERT INTO state SELECT 1, key, rev, json FROM old_state;
INSERT INTO alerts SELECT 1, id, json, state, made FROM old_alerts;
INSERT INTO firings SELECT 1, id, at, json FROM old_firings;
INSERT INTO devices(id, user, name, site, json, made, sent, problem)
    SELECT id, 1, name, site, json, made, sent, problem FROM old_devices;
INSERT INTO scripts SELECT 1, id, name, short, author, link, licence, origin, version, source,
    libraries, made, gone FROM old_scripts;
INSERT INTO users(id, name, handle, login, direct, made)
    SELECT 1, value, lower(hex(randomblob(16))), nullif(value, 'local'), 1, unixepoch()
    FROM meta WHERE key = 'owner';
DELETE FROM meta WHERE key = 'owner';
";
const OLD_TABLES: [&str; 5] = ["state", "alerts", "firings", "devices", "scripts"];

pub type Result<T> = rusqlite::Result<T>;

/// Closed bars that are known to be complete for `start..stop`.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    pub symbol: String,
    pub tf: Timeframe,
    pub bars: Vec<Bar>,
    pub start: i64,
    pub stop: i64,
    /// Nothing exists before this time.
    pub origin: Option<i64>,
}

/// Part of one unbroken stretch of stored history.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// Ascending, the newest ones first in line when a limit cuts them off.
    pub bars: Vec<Bar>,
    /// Where the unbroken stretch begins.
    pub start: i64,
}

#[derive(Debug, Serialize)]
pub struct Versioned {
    pub rev: i64,
    pub value: Option<Box<RawValue>>,
}

pub enum Put {
    Saved(i64),
    Conflict(Versioned),
}

pub struct Store {
    db: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut db: Connection) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        db.pragma_update(None, "synchronous", "NORMAL")?;
        // Negative means KiB.
        db.pragma_update(None, "cache_size", -4096)?;
        db.pragma_update(None, "journal_size_limit", 8 * 1024 * 1024)?;
        set_up(&mut db)?;
        Ok(Self { db: Mutex::new(db) })
    }

    pub(crate) fn db(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap()
    }

    /// Runs `f` on a blocking thread.
    pub async fn call<T, F>(self: &Arc<Self>, f: F) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Store) -> Result<T> + Send + 'static,
    {
        let store = self.clone();
        match tokio::task::spawn_blocking(move || f(&store)).await {
            Ok(result) => result,
            Err(_) => Err(rusqlite::Error::InvalidQuery),
        }
    }

    pub fn save(&self, chunks: &[Chunk]) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for chunk in chunks {
            save_chunk(&tx, chunk)?;
        }
        tx.commit()
    }

    /// End of the newest complete stretch.
    pub fn newest_stop(&self, symbol: &str, tf: Timeframe) -> Result<Option<i64>> {
        self.db.lock().unwrap().query_row(
            "SELECT max(stop) FROM ranges JOIN series ON series.id = series_id WHERE symbol = ? AND tf = ?",
            params![symbol, tf.as_str()],
            |r| r.get(0),
        )
    }

    pub fn origin(&self, symbol: &str, tf: Timeframe) -> Result<Option<i64>> {
        Ok(self
            .db
            .lock()
            .unwrap()
            .query_row(
                "SELECT origin FROM series WHERE symbol = ? AND tf = ?",
                params![symbol, tf.as_str()],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Up to `limit` bars that end right at `before` without a gap, or `None` when the time just
    /// before `before` is not covered.
    pub fn read_back(
        &self,
        symbol: &str,
        tf: Timeframe,
        before: i64,
        limit: usize,
    ) -> Result<Option<Segment>> {
        let db = self.db.lock().unwrap();
        let found: Option<(i64, i64)> = db
            .query_row(
                "SELECT series_id, start FROM ranges JOIN series ON series.id = series_id
                 WHERE symbol = ? AND tf = ? AND start < ? AND stop >= ?",
                params![symbol, tf.as_str(), before, before],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((id, start)) = found else {
            return Ok(None);
        };
        let mut query = db.prepare_cached(
            "SELECT t, o, h, l, c, v FROM bars WHERE series_id = ? AND t >= ? AND t < ?
             ORDER BY t DESC LIMIT ?",
        )?;
        let mut bars = query
            .query_map(params![id, start, before, limit as i64], |r| {
                Ok(Bar::new(
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<Result<Vec<_>>>()?;
        bars.reverse();
        Ok(Some(Segment { bars, start }))
    }

    /// Drops all bars of a symbol. They are loaded again when needed.
    pub fn forget(&self, symbol: &str) -> Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for table in ["bars", "ranges"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE series_id IN (SELECT id FROM series WHERE symbol = ?)"),
                [symbol],
            )?;
        }
        tx.execute("DELETE FROM series WHERE symbol = ?", [symbol])?;
        tx.commit()
    }

    pub fn state(&self, of: UserId, key: &str) -> Result<Versioned> {
        read_state(&self.db.lock().unwrap(), of, key)
    }

    /// Every document of someone that has something in it.
    pub fn all_state(&self, of: UserId) -> Result<BTreeMap<String, Box<RawValue>>> {
        let db = self.db();
        let mut all = db.prepare("SELECT key, json FROM state WHERE user = ? AND json != '{}'")?;
        let rows = all.query_map([of], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut found = BTreeMap::new();
        for row in rows {
            let (key, json): (String, String) = row?;
            if let Ok(json) = RawValue::from_string(json) {
                found.insert(key, json);
            }
        }
        Ok(found)
    }

    /// Saves only when `rev` is the current revision.
    pub fn put_state(&self, of: UserId, key: &str, rev: i64, json: &str) -> Result<Put> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let current = read_state(&tx, of, key)?;
        if current.rev != rev {
            return Ok(Put::Conflict(current));
        }
        tx.execute(
            "INSERT INTO state(user, key, rev, json) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(user, key) DO UPDATE SET rev = ?3, json = ?4",
            params![of, key, rev + 1, json],
        )?;
        tx.commit()?;
        Ok(Put::Saved(rev + 1))
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        self.db
            .lock()
            .unwrap()
            .query_row("SELECT value FROM meta WHERE key = ?", [key], |r| r.get(0))
            .optional()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db.lock().unwrap().execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2",
            [key, value],
        )?;
        Ok(())
    }

    /// Folds the write-ahead log back into the main file.
    pub fn checkpoint(&self) -> Result<()> {
        self.db
            .lock()
            .unwrap()
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
    }
}

/// Makes the tables, or brings those of an older version up to date, all or nothing.
fn set_up(db: &mut Connection) -> Result<()> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > VERSION {
        tracing::warn!(version, "the database is from a newer Wickit");
    }
    let tx = db.transaction()?;
    let old = version == 0
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name = 'state')",
            [],
            |r| r.get(0),
        )?;
    if old {
        // The first versions had no alerts or scripts yet.
        tx.execute_batch(crate::alerts::db::BEFORE_ACCOUNTS)?;
        tx.execute_batch(crate::scripts::db::BEFORE_ACCOUNTS)?;
        tx.execute_batch("DROP INDEX IF EXISTS firings_at")?;
        for table in OLD_TABLES {
            tx.execute_batch(&format!("ALTER TABLE {table} RENAME TO old_{table}"))?;
        }
    }
    for schema in [
        SCHEMA,
        accounts::db::SCHEMA,
        crate::alerts::db::SCHEMA,
        crate::scripts::db::SCHEMA,
    ] {
        tx.execute_batch(schema)?;
    }
    if old {
        tx.execute_batch(TO_ACCOUNTS)?;
        for table in OLD_TABLES {
            tx.execute_batch(&format!("DROP TABLE old_{table}"))?;
        }
        tracing::info!("the database has accounts now");
    }
    if version < VERSION {
        tx.pragma_update(None, "user_version", VERSION)?;
    }
    tx.commit()
}

fn read_state(db: &Connection, of: UserId, key: &str) -> Result<Versioned> {
    let row: Option<(i64, String)> = db
        .query_row(
            "SELECT rev, json FROM state WHERE user = ? AND key = ?",
            params![of, key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(match row {
        Some((rev, json)) => Versioned {
            rev,
            value: RawValue::from_string(json).ok(),
        },
        None => Versioned {
            rev: 0,
            value: None,
        },
    })
}

fn save_chunk(tx: &Transaction<'_>, chunk: &Chunk) -> Result<()> {
    let tf = chunk.tf.as_str();
    tx.prepare_cached("INSERT OR IGNORE INTO series(symbol, tf) VALUES(?, ?)")?
        .execute(params![chunk.symbol, tf])?;
    let id: i64 = tx
        .prepare_cached("SELECT id FROM series WHERE symbol = ? AND tf = ?")?
        .query_row(params![chunk.symbol, tf], |r| r.get(0))?;
    if let Some(origin) = chunk.origin {
        tx.execute(
            "UPDATE series SET origin = ? WHERE id = ?",
            params![origin, id],
        )?;
    }
    if chunk.start >= chunk.stop {
        return Ok(());
    }
    {
        let mut insert = tx.prepare_cached(
            "INSERT INTO bars(series_id, t, o, h, l, c, v) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(series_id, t) DO UPDATE SET o = ?3, h = ?4, l = ?5, c = ?6, v = ?7",
        )?;
        for b in &chunk.bars {
            // A bar outside the range would be stored without being covered.
            if (chunk.start..chunk.stop).contains(&b.t) {
                insert.execute(params![id, b.t, b.o, b.h, b.l, b.c, b.v])?;
            }
        }
    }
    let (start, stop): (Option<i64>, Option<i64>) = tx.query_row(
        "SELECT min(start), max(stop) FROM ranges WHERE series_id = ? AND start <= ? AND stop >= ?",
        params![id, chunk.stop, chunk.start],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    tx.execute(
        "DELETE FROM ranges WHERE series_id = ? AND start <= ? AND stop >= ?",
        params![id, chunk.stop, chunk.start],
    )?;
    tx.execute(
        "INSERT INTO ranges(series_id, start, stop) VALUES(?, ?, ?)",
        params![
            id,
            start.map_or(chunk.start, |s| s.min(chunk.start)),
            stop.map_or(chunk.stop, |s| s.max(chunk.stop))
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TF: Timeframe = Timeframe::H1;
    const S: &str = "coinbase:BTC-USD";

    fn chunk(from: i64, to: i64) -> Chunk {
        Chunk {
            symbol: S.into(),
            tf: TF,
            bars: (from..to)
                .map(|i| Bar::from_trade(i * 3600, i as f64 + 1.0, 1.0))
                .collect(),
            start: from * 3600,
            stop: to * 3600,
            origin: None,
        }
    }

    fn hours(segment: Option<Segment>) -> Option<(i64, Vec<i64>)> {
        segment.map(|s| (s.start / 3600, s.bars.iter().map(|b| b.t / 3600).collect()))
    }

    #[test]
    fn a_gap_is_never_crossed() {
        let store = Store::in_memory().unwrap();
        store.save(&[chunk(0, 5), chunk(8, 12)]).unwrap();
        let read = |before: i64, n| hours(store.read_back(S, TF, before * 3600, n).unwrap());
        assert_eq!(read(12, 100), Some((8, vec![8, 9, 10, 11])));
        assert_eq!(read(12, 2), Some((8, vec![10, 11])));
        assert_eq!(read(8, 100), None, "hour 7 is missing");
        assert_eq!(read(6, 100), None, "hour 5 is missing");
        assert_eq!(read(5, 100), Some((0, vec![0, 1, 2, 3, 4])));
        assert_eq!(read(13, 100), None, "hour 12 is missing");
        store.save(&[chunk(5, 8)]).unwrap();
        assert_eq!(read(12, 100), Some((0, (0..12).collect())));
    }

    #[test]
    fn ranges_merge_when_touching_or_overlapping() {
        let store = Store::in_memory().unwrap();
        store
            .save(&[chunk(0, 5), chunk(5, 7), chunk(3, 9)])
            .unwrap();
        let count: i64 = store
            .db
            .lock()
            .unwrap()
            .query_row("SELECT count(*) FROM ranges", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(store.newest_stop(S, TF).unwrap(), Some(9 * 3600));
        assert_eq!(store.newest_stop(S, Timeframe::D1).unwrap(), None);
        assert_eq!(store.newest_stop("kraken:BTC/USD", TF).unwrap(), None);
    }

    #[test]
    fn an_interval_without_trades_is_covered_not_missing() {
        let store = Store::in_memory().unwrap();
        let mut c = chunk(0, 6);
        c.bars.retain(|b| b.t != 3 * 3600);
        store.save(&[c]).unwrap();
        let got = hours(store.read_back(S, TF, 6 * 3600, 10).unwrap());
        assert_eq!(got, Some((0, vec![0, 1, 2, 4, 5])));
    }

    #[test]
    fn later_saves_win_and_stray_bars_are_dropped() {
        let store = Store::in_memory().unwrap();
        store.save(&[chunk(0, 2)]).unwrap();
        let mut fixed = chunk(1, 2);
        fixed.bars[0].c = 99.0;
        fixed.bars.push(Bar::from_trade(50 * 3600, 1.0, 1.0));
        store.save(&[fixed]).unwrap();
        let bars = store.read_back(S, TF, 7200, 10).unwrap().unwrap().bars;
        assert_eq!((bars.len(), bars[1].c), (2, 99.0));
        assert_eq!(store.read_back(S, TF, 51 * 3600, 10).unwrap(), None);
    }

    #[test]
    fn origin_is_remembered() {
        let store = Store::in_memory().unwrap();
        assert_eq!(store.origin(S, TF).unwrap(), None);
        let mut c = chunk(4, 6);
        c.origin = Some(4 * 3600);
        store.save(&[c, chunk(6, 7)]).unwrap();
        assert_eq!(store.origin(S, TF).unwrap(), Some(4 * 3600));
    }

    #[test]
    fn state_needs_the_current_revision() {
        let store = Store::in_memory().unwrap();
        let empty = store.state(UserId::OWNER, "prefs").unwrap();
        assert!(empty.rev == 0 && empty.value.is_none());
        assert!(matches!(
            store
                .put_state(UserId::OWNER, "prefs", 0, r#"{"a":1}"#)
                .unwrap(),
            Put::Saved(1)
        ));
        match store.put_state(UserId::OWNER, "prefs", 0, "2").unwrap() {
            Put::Conflict(v) => {
                assert_eq!(v.rev, 1);
                assert_eq!(v.value.unwrap().get(), r#"{"a":1}"#);
            }
            Put::Saved(_) => panic!("stale write accepted"),
        }
        assert!(matches!(
            store.put_state(UserId::OWNER, "prefs", 1, "2").unwrap(),
            Put::Saved(2)
        ));
    }

    #[test]
    fn everyone_has_their_own_documents() {
        let store = Store::in_memory().unwrap();
        let put = |of| matches!(store.put_state(of, "prefs", 0, "1"), Ok(Put::Saved(1)));
        assert!(put(UserId::OWNER) && put(UserId(2)));
        assert!(store.state(UserId(3), "prefs").unwrap().value.is_none());
    }

    #[test]
    fn a_database_from_before_accounts_goes_to_its_owner() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE state(key TEXT PRIMARY KEY, rev INTEGER NOT NULL, json TEXT NOT NULL) WITHOUT ROWID;
             CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
             INSERT INTO meta VALUES('owner', 'me@example.com'), ('scripts_fetching', '0');
             INSERT INTO state VALUES('prefs', 7, '{\"a\":1}');",
        )
        .unwrap();
        old.execute_batch(crate::alerts::db::BEFORE_ACCOUNTS)
            .unwrap();
        old.execute_batch(crate::scripts::db::BEFORE_ACCOUNTS)
            .unwrap();
        old.execute_batch(
            "INSERT INTO alerts VALUES('a', '{}', '{}', 5);
             INSERT INTO firings VALUES('f', 6, '{}');
             INSERT INTO devices VALUES('d', 'Phone', 'https://x', '{}', 5, NULL, NULL);
             INSERT INTO deliveries VALUES('f', 'd', 6);
             INSERT INTO scripts VALUES('script:1', 'S', 'S', '', '', '', '', '', 'code', '{}', 5, NULL);",
        )
        .unwrap();
        drop(old);
        for _ in 0..2 {
            let store = Store::open(&path).unwrap();
            let owner = store.user(UserId::OWNER).unwrap().unwrap();
            assert_eq!(owner.login.as_deref(), Some("me@example.com"));
            assert!(owner.direct && owner.handle.len() == 32);
            assert_eq!(store.state(UserId::OWNER, "prefs").unwrap().rev, 7);
            assert_eq!(store.alerts(UserId::OWNER).unwrap().len(), 1);
            assert_eq!(store.firings(UserId::OWNER).unwrap().len(), 1);
            assert_eq!(store.devices(UserId::OWNER).unwrap()[0].name, "Phone");
            assert_eq!(store.due(10).unwrap().len(), 1);
            assert_eq!(store.scripts(UserId::OWNER).unwrap().len(), 1);
            assert!(store.alerts(UserId(2)).unwrap().is_empty());
            assert_eq!(
                store.meta("scripts_fetching").unwrap().as_deref(),
                Some("0")
            );
            assert_eq!(store.meta("owner").unwrap(), None);
        }
    }

    #[test]
    fn survives_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("w.db");
        Store::open(&path).unwrap().save(&[chunk(0, 3)]).unwrap();
        let store = Store::open(&path).unwrap();
        assert_eq!(store.newest_stop(S, TF).unwrap(), Some(3 * 3600));
    }
}
