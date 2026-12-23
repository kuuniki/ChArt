//! Alerts, what they fired, the devices to tell and what still has to be sent.

use rusqlite::{OptionalExtension, Row, params};

use crate::{
    accounts::UserId,
    store::{Result, Store},
};

/// A device belongs to one person, so it also says whose firing is delivered to it.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS alerts(
    user INTEGER NOT NULL, id TEXT NOT NULL, json TEXT NOT NULL, state TEXT NOT NULL,
    made INTEGER NOT NULL, PRIMARY KEY(user, id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS firings(
    user INTEGER NOT NULL, id TEXT NOT NULL, at INTEGER NOT NULL, json TEXT NOT NULL,
    PRIMARY KEY(user, id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS firings_at ON firings(user, at);
CREATE TABLE IF NOT EXISTS devices(
    id TEXT PRIMARY KEY, user INTEGER NOT NULL, session TEXT, name TEXT NOT NULL,
    site TEXT NOT NULL, json TEXT NOT NULL, made INTEGER NOT NULL, sent INTEGER, problem TEXT
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS deliveries(
    firing TEXT NOT NULL, device TEXT NOT NULL, due INTEGER NOT NULL,
    PRIMARY KEY(firing, device)
) WITHOUT ROWID;
";

/// The same in version 0 of the database.
pub const BEFORE_ACCOUNTS: &str = "
CREATE TABLE IF NOT EXISTS alerts(
    id TEXT PRIMARY KEY, json TEXT NOT NULL, state TEXT NOT NULL, made INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS firings(id TEXT PRIMARY KEY, at INTEGER NOT NULL, json TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS devices(
    id TEXT PRIMARY KEY, name TEXT NOT NULL, site TEXT NOT NULL, json TEXT NOT NULL,
    made INTEGER NOT NULL, sent INTEGER, problem TEXT
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS deliveries(
    firing TEXT NOT NULL, device TEXT NOT NULL, due INTEGER NOT NULL,
    PRIMARY KEY(firing, device)
) WITHOUT ROWID;
";

/// Firings kept for the list in the app.
const KEEP: i64 = 200;

pub struct SavedAlert {
    pub id: String,
    pub json: String,
    pub state: String,
}

pub struct SavedFiring {
    pub id: String,
    pub at: i64,
    pub json: String,
}

/// A browser that receives notifications.
#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// The address under which this device opens the app.
    pub site: String,
    /// Its push subscription. Secret: whoever has it can reach the device.
    pub json: String,
    pub made: i64,
    pub sent: Option<i64>,
    pub problem: Option<String>,
}

pub struct Delivery {
    pub user: UserId,
    pub firing: String,
    pub at: i64,
    pub json: String,
    pub device: Device,
}

const DEVICE: &str = "SELECT id, name, site, json, made, sent, problem FROM devices";

fn device(r: &Row<'_>, from: usize) -> Result<Device> {
    Ok(Device {
        id: r.get(from)?,
        name: r.get(from + 1)?,
        site: r.get(from + 2)?,
        json: r.get(from + 3)?,
        made: r.get(from + 4)?,
        sent: r.get(from + 5)?,
        problem: r.get(from + 6)?,
    })
}

impl Store {
    pub fn alerts(&self, of: UserId) -> Result<Vec<SavedAlert>> {
        let db = self.db();
        let mut all =
            db.prepare("SELECT id, json, state FROM alerts WHERE user = ? ORDER BY made, id")?;
        let rows = all.query_map([of], |r| {
            Ok(SavedAlert {
                id: r.get(0)?,
                json: r.get(1)?,
                state: r.get(2)?,
            })
        })?;
        rows.collect()
    }

    /// Everything that one step of the rules changed, all or nothing: a firing that was saved will
    /// be sent, and one that was not saved will be found again after a restart.
    pub fn save_alerts(
        &self,
        of: UserId,
        alerts: &[SavedAlert],
        fired: &[SavedFiring],
        now: i64,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for a in alerts {
            tx.execute(
                "INSERT INTO alerts(user, id, json, state, made) VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(user, id) DO UPDATE SET json = ?3, state = ?4",
                params![of, a.id, a.json, a.state, now],
            )?;
        }
        for f in fired {
            let new = tx.execute(
                "INSERT OR IGNORE INTO firings(user, id, at, json) VALUES(?, ?, ?, ?)",
                params![of, f.id, f.at, f.json],
            )?;
            if new > 0 {
                tx.execute(
                    "INSERT OR IGNORE INTO deliveries(firing, device, due)
                     SELECT ?1, id, ?2 FROM devices WHERE user = ?3",
                    params![f.id, now, of],
                )?;
            }
        }
        if !fired.is_empty() {
            tx.execute(
                "DELETE FROM firings WHERE user = ?1 AND id NOT IN
                 (SELECT id FROM firings WHERE user = ?1 ORDER BY at DESC, id DESC LIMIT ?2)",
                params![of, KEEP],
            )?;
        }
        tx.commit()
    }

    pub fn remove_alert(&self, of: UserId, id: &str) -> Result<()> {
        let sql = "DELETE FROM alerts WHERE user = ? AND id = ?";
        self.db().execute(sql, params![of, id]).map(|_| ())
    }

    /// The newest firings as JSON, newest first.
    pub fn firings(&self, of: UserId) -> Result<Vec<String>> {
        let db = self.db();
        let mut all =
            db.prepare("SELECT json FROM firings WHERE user = ? ORDER BY at DESC, id DESC")?;
        all.query_map([of], |r| r.get(0))?.collect()
    }

    pub fn clear_firings(&self, of: UserId) -> Result<()> {
        // What still has to be sent stays until it is.
        self.db().execute(
            "DELETE FROM firings WHERE user = ?1 AND id NOT IN (SELECT firing FROM deliveries q
             JOIN devices d ON d.id = q.device WHERE d.user = ?1)",
            [of],
        )?;
        Ok(())
    }

    pub fn devices(&self, of: UserId) -> Result<Vec<Device>> {
        let db = self.db();
        let mut all = db.prepare(&format!("{DEVICE} WHERE user = ? ORDER BY made, id"))?;
        all.query_map([of], |r| device(r, 0))?.collect()
    }

    pub fn other_devices(&self, of: UserId, session: &str) -> Result<Vec<Device>> {
        let db = self.db();
        let sql = format!("{DEVICE} WHERE user = ? AND session IS NOT ?");
        let mut all = db.prepare(&sql)?;
        all.query_map(params![of, session], |r| device(r, 0))?
            .collect()
    }

    pub fn device(&self, of: UserId, id: &str) -> Result<Option<Device>> {
        let sql = format!("{DEVICE} WHERE user = ? AND id = ?");
        let db = self.db();
        db.query_row(&sql, params![of, id], |r| device(r, 0))
            .optional()
    }

    /// Adds a device or refreshes what is known about it. A browser that someone else used before
    /// belongs to `of` from now on. It is signed up as long as its `session` lasts.
    pub fn save_device(&self, of: UserId, session: Option<&str>, d: &Device) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "DELETE FROM deliveries WHERE device IN (SELECT id FROM devices WHERE id = ? AND user <> ?)",
            params![d.id, of],
        )?;
        tx.execute(
            "INSERT INTO devices(id, user, session, name, site, json, made) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET user = ?2, session = ?3, name = ?4, site = ?5, json = ?6,
             problem = NULL",
            params![d.id, of, session, d.name, d.site, d.json, d.made],
        )?;
        tx.commit()
    }

    pub fn remove_device(&self, id: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM deliveries WHERE device = ?", [id])?;
        tx.execute("DELETE FROM devices WHERE id = ?", [id])?;
        tx.commit()
    }

    pub fn note_device(&self, id: &str, sent: Option<i64>, problem: Option<&str>) -> Result<()> {
        self.db().execute(
            "UPDATE devices SET sent = coalesce(?2, sent), problem = ?3 WHERE id = ?1",
            params![id, sent, problem],
        )?;
        Ok(())
    }

    /// Notifications that should be sent by now.
    pub fn due(&self, now: i64) -> Result<Vec<Delivery>> {
        let db = self.db();
        let mut all = db.prepare(
            "SELECT f.id, f.at, f.json, d.id, d.name, d.site, d.json, d.made, d.sent, d.problem, d.user
             FROM deliveries q JOIN devices d ON d.id = q.device
             JOIN firings f ON f.id = q.firing AND f.user = d.user
             WHERE q.due <= ? ORDER BY f.at",
        )?;
        let rows = all.query_map([now], |r| {
            Ok(Delivery {
                user: UserId(r.get(10)?),
                firing: r.get(0)?,
                at: r.get(1)?,
                json: r.get(2)?,
                device: device(r, 3)?,
            })
        })?;
        rows.collect()
    }

    /// When the next notification has to be tried again.
    pub fn next_due(&self) -> Result<Option<i64>> {
        self.db()
            .query_row("SELECT min(due) FROM deliveries", [], |r| r.get(0))
    }

    pub fn delivered(&self, firing: &str, device: &str) -> Result<()> {
        self.db().execute(
            "DELETE FROM deliveries WHERE firing = ? AND device = ?",
            [firing, device],
        )?;
        Ok(())
    }

    pub fn postpone(&self, firing: &str, device: &str, due: i64) -> Result<()> {
        self.db().execute(
            "UPDATE deliveries SET due = ?3 WHERE firing = ?1 AND device = ?2",
            params![firing, device, due],
        )?;
        Ok(())
    }
}
