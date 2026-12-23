//! Alerts, what they fired, the devices to tell and what still has to be sent.

use rusqlite::{OptionalExtension, Row, params};

use crate::store::{Result, Store};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS alerts(
    id TEXT PRIMARY KEY, json TEXT NOT NULL, state TEXT NOT NULL, made INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS firings(id TEXT PRIMARY KEY, at INTEGER NOT NULL, json TEXT NOT NULL) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS firings_at ON firings(at);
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
    pub firing: String,
    pub at: i64,
    pub json: String,
    pub device: Device,
}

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
    pub fn alerts(&self) -> Result<Vec<SavedAlert>> {
        let db = self.db();
        let mut all = db.prepare("SELECT id, json, state FROM alerts ORDER BY made, id")?;
        let rows = all.query_map([], |r| {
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
        alerts: &[SavedAlert],
        fired: &[SavedFiring],
        now: i64,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        for a in alerts {
            tx.execute(
                "INSERT INTO alerts(id, json, state, made) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET json = ?2, state = ?3",
                params![a.id, a.json, a.state, now],
            )?;
        }
        for f in fired {
            let new = tx.execute(
                "INSERT OR IGNORE INTO firings(id, at, json) VALUES(?1, ?2, ?3)",
                params![f.id, f.at, f.json],
            )?;
            if new > 0 {
                tx.execute(
                    "INSERT OR IGNORE INTO deliveries(firing, device, due) SELECT ?1, id, ?2 FROM devices",
                    params![f.id, now],
                )?;
            }
        }
        if !fired.is_empty() {
            tx.execute(
                "DELETE FROM firings WHERE id NOT IN (SELECT id FROM firings ORDER BY at DESC, id DESC LIMIT ?)",
                [KEEP],
            )?;
        }
        tx.commit()
    }

    pub fn remove_alert(&self, id: &str) -> Result<()> {
        self.db().execute("DELETE FROM alerts WHERE id = ?", [id])?;
        Ok(())
    }

    /// The newest firings as JSON, newest first.
    pub fn firings(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut all = db.prepare("SELECT json FROM firings ORDER BY at DESC, id DESC")?;
        all.query_map([], |r| r.get(0))?.collect()
    }

    pub fn clear_firings(&self) -> Result<()> {
        // What still has to be sent stays until it is.
        self.db().execute(
            "DELETE FROM firings WHERE id NOT IN (SELECT firing FROM deliveries)",
            [],
        )?;
        Ok(())
    }

    pub fn devices(&self) -> Result<Vec<Device>> {
        let db = self.db();
        let mut all = db.prepare(
            "SELECT id, name, site, json, made, sent, problem FROM devices ORDER BY made, id",
        )?;
        all.query_map([], |r| device(r, 0))?.collect()
    }

    pub fn device(&self, id: &str) -> Result<Option<Device>> {
        self.db()
            .query_row(
                "SELECT id, name, site, json, made, sent, problem FROM devices WHERE id = ?",
                [id],
                |r| device(r, 0),
            )
            .optional()
    }

    /// Adds a device or refreshes what is known about it.
    pub fn save_device(&self, d: &Device) -> Result<()> {
        self.db().execute(
            "INSERT INTO devices(id, name, site, json, made) VALUES(?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET name = ?2, site = ?3, json = ?4, problem = NULL",
            params![d.id, d.name, d.site, d.json, d.made],
        )?;
        Ok(())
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
            "SELECT f.id, f.at, f.json, d.id, d.name, d.site, d.json, d.made, d.sent, d.problem
             FROM deliveries q JOIN firings f ON f.id = q.firing JOIN devices d ON d.id = q.device
             WHERE q.due <= ? ORDER BY f.at",
        )?;
        let rows = all.query_map([now], |r| {
            Ok(Delivery {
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
