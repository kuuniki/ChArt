//! Scripts as they were brought in, with the libraries that they need.

use rusqlite::{OptionalExtension, Row, params};

use crate::store::{Result, Store};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS scripts(
    id TEXT PRIMARY KEY, name TEXT NOT NULL, short TEXT NOT NULL, author TEXT NOT NULL,
    link TEXT NOT NULL, licence TEXT NOT NULL, origin TEXT NOT NULL, version TEXT NOT NULL,
    source TEXT NOT NULL, libraries TEXT NOT NULL, made INTEGER NOT NULL, gone INTEGER
) WITHOUT ROWID;
";

/// How long a removed script can be put back, in seconds.
const KEPT: i64 = 30 * 86_400;

/// What the list shows of a script.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct About {
    pub id: String,
    pub name: String,
    pub short: String,
    pub author: String,
    pub link: String,
    pub licence: String,
    /// What the site it came from calls it. Empty for pasted code.
    #[serde(skip)]
    pub origin: String,
    pub version: String,
    /// When this code was saved.
    pub made: i64,
}

pub struct Saved {
    pub about: About,
    pub source: String,
    /// JSON: sources by their path.
    pub libraries: String,
}

const ABOUT: &str = "id, name, short, author, link, licence, origin, version, made";

fn about(r: &Row<'_>) -> Result<About> {
    Ok(About {
        id: r.get(0)?,
        name: r.get(1)?,
        short: r.get(2)?,
        author: r.get(3)?,
        link: r.get(4)?,
        licence: r.get(5)?,
        origin: r.get(6)?,
        version: r.get(7)?,
        made: r.get(8)?,
    })
}

impl Store {
    pub fn scripts(&self) -> Result<Vec<About>> {
        let db = self.db();
        let mut all = db.prepare(&format!(
            "SELECT {ABOUT} FROM scripts WHERE gone IS NULL ORDER BY name COLLATE NOCASE, id"
        ))?;
        all.query_map([], about)?.collect()
    }

    pub fn script(&self, id: &str) -> Result<Option<Saved>> {
        self.db()
            .query_row(
                &format!(
                    "SELECT {ABOUT}, source, libraries FROM scripts WHERE id = ? AND gone IS NULL"
                ),
                [id],
                |r| {
                    Ok(Saved {
                        about: about(r)?,
                        source: r.get(9)?,
                        libraries: r.get(10)?,
                    })
                },
            )
            .optional()
    }

    /// Adds a script or replaces the one with the same id.
    pub fn save_script(&self, s: &Saved) -> Result<()> {
        let a = &s.about;
        self.db().execute(
            "INSERT INTO scripts(id, name, short, author, link, licence, origin, version, source, libraries, made)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(id) DO UPDATE SET name = ?2, short = ?3, author = ?4, link = ?5, licence = ?6,
             origin = ?7, version = ?8, source = ?9, libraries = ?10, made = ?11, gone = NULL",
            params![
                a.id, a.name, a.short, a.author, a.link, a.licence, a.origin, a.version, s.source,
                s.libraries, a.made
            ],
        )?;
        Ok(())
    }

    /// Charts and alerts that use it stop. It can be put back for a while.
    pub fn remove_script(&self, id: &str, now: i64) -> Result<bool> {
        let db = self.db();
        db.execute("DELETE FROM scripts WHERE gone < ?", [now - KEPT])?;
        let hidden = "UPDATE scripts SET gone = ?2 WHERE id = ?1 AND gone IS NULL";
        Ok(db.execute(hidden, params![id, now])? > 0)
    }

    pub fn restore_script(&self, id: &str) -> Result<bool> {
        let shown = "UPDATE scripts SET gone = NULL WHERE id = ? AND gone IS NOT NULL";
        Ok(self.db().execute(shown, [id])? > 0)
    }
}
