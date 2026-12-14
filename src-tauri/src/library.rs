//! Local, non-rebuildable state. Keep it separate from the embedding cache.
use crate::notes::NoteMeta;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

pub struct Library {
    path: PathBuf,
    connection: OnceLock<Mutex<Connection>>,
    init: Mutex<()>,
}

#[derive(Serialize)]
pub struct Version {
    pub number: i64,
    pub saved: i64,
    pub title: String,
    pub source: String,
    pub revision: String,
    pub preview: String,
}

#[derive(Serialize)]
pub struct Snapshot {
    pub title: String,
    pub source: String,
    pub body: String,
}

fn error(e: rusqlite::Error) -> String {
    format!("Cannot access the local note library: {e}")
}

impl Library {
    pub fn new(support: &Path) -> Self {
        Self {
            path: support.join("library.db"),
            connection: OnceLock::new(),
            init: Mutex::new(()),
        }
    }

    fn open(&self) -> Result<MutexGuard<'_, Connection>, String> {
        if self.connection.get().is_none() {
            // Serialize WAL/schema initialization, but allow retry after a failed open.
            let _guard = self.init.lock().map_err(|_| "Local library lock failed")?;
            if self.connection.get().is_none() {
                let _ = self.connection.set(Mutex::new(self.connect()?));
            }
        }
        self.connection
            .get()
            .unwrap()
            .lock()
            .map_err(|_| "Local library lock failed".into())
    }

    fn connect(&self) -> Result<Connection, String> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .mode(0o600)
                .open(&self.path)
                .map_err(|e| e.to_string())?;
        }
        let db = Connection::open(&self.path).map_err(error)?;
        db.busy_timeout(std::time::Duration::from_millis(300))
            .map_err(error)?;
        db.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE IF NOT EXISTS versions (
                number INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL, revision TEXT NOT NULL,
                saved INTEGER NOT NULL, title TEXT NOT NULL, source TEXT NOT NULL, body TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS by_note ON versions (id,number DESC);
            CREATE TABLE IF NOT EXISTS pins (id TEXT PRIMARY KEY);
            CREATE TABLE IF NOT EXISTS sessions (label TEXT PRIMARY KEY, payload TEXT NOT NULL);")
            .map_err(error)?;
        Ok(db)
    }

    // Run under the note-store lock, before replacing a file or when the
    // watcher sees a new disk revision. Repeated observations are cheap.
    pub fn remember(&self, meta: &NoteMeta, body: &str) -> Result<(), String> {
        self.remember_batch([(meta, body)])
    }

    pub fn latest(&self) -> Result<HashMap<String, String>, String> {
        let db = self.open()?;
        let mut stmt = db
            .prepare(
                "SELECT id, revision FROM versions WHERE number IN
            (SELECT MAX(number) FROM versions GROUP BY id)",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(error)?;
        rows.collect::<Result<_, _>>().map_err(error)
    }

    pub fn remember_batch<'a>(
        &self,
        docs: impl IntoIterator<Item = (&'a NoteMeta, &'a str)>,
    ) -> Result<(), String> {
        let mut db = self.open()?;
        let tx = db
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(error)?;
        for (meta, body) in docs {
            Self::insert(&tx, meta, body)?;
        }
        tx.commit().map_err(error)
    }

    fn insert(tx: &rusqlite::Transaction<'_>, meta: &NoteMeta, body: &str) -> Result<(), String> {
        let last: Option<String> = tx
            .query_row(
                "SELECT revision FROM versions WHERE id=? ORDER BY number DESC LIMIT 1",
                [&meta.id],
                |r| r.get(0),
            )
            .optional()
            .map_err(error)?;
        if last.as_ref() == Some(&meta.revision) {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO versions(id,revision,saved,title,source,body) VALUES(?,?,?,?,?,?)",
            params![
                meta.id,
                meta.revision,
                meta.modified,
                meta.title,
                meta.title_source,
                body
            ],
        )
        .map_err(error)?;
        tx.execute(
            "DELETE FROM versions WHERE id=?1 AND number NOT IN
            (SELECT number FROM versions WHERE id=?1 ORDER BY number DESC LIMIT 50)",
            [&meta.id],
        )
        .map_err(error)?;
        Ok(())
    }

    pub fn versions(&self, id: &str) -> Result<Vec<Version>, String> {
        let db = self.open()?;
        let mut stmt = db
            .prepare(
                "SELECT number,saved,title,source,revision,substr(body,1,140)
            FROM versions WHERE id=? ORDER BY number DESC",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([id], |r| {
                Ok(Version {
                    number: r.get(0)?,
                    saved: r.get(1)?,
                    title: r.get(2)?,
                    source: r.get(3)?,
                    revision: r.get(4)?,
                    preview: r.get(5)?,
                })
            })
            .map_err(error)?;
        rows.collect::<Result<_, _>>().map_err(error)
    }

    pub fn snapshot(&self, id: &str, number: i64) -> Result<Snapshot, String> {
        self.open()?
            .query_row(
                "SELECT title,source,body FROM versions WHERE id=? AND number=?",
                params![id, number],
                |r| {
                    Ok(Snapshot {
                        title: r.get(0)?,
                        source: r.get(1)?,
                        body: r.get(2)?,
                    })
                },
            )
            .map_err(error)
    }

    pub fn pin(&self, id: &str, pinned: bool) -> Result<(), String> {
        self.open()?
            .execute(
                if pinned {
                    "INSERT OR IGNORE INTO pins VALUES(?)"
                } else {
                    "DELETE FROM pins WHERE id=?"
                },
                [id],
            )
            .map_err(error)?;
        Ok(())
    }

    pub fn pins(&self) -> Result<Vec<String>, String> {
        self.strings("SELECT id FROM pins ORDER BY rowid DESC")
    }

    fn strings(&self, query: &str) -> Result<Vec<String>, String> {
        let db = self.open()?;
        let mut stmt = db.prepare(query).map_err(error)?;
        let rows = stmt.query_map([], |r| r.get(0)).map_err(error)?;
        rows.collect::<Result<_, _>>().map_err(error)
    }

    // Check the last recovery snapshot before removing another window’s file.
    // A library outage still leaves the on-disk revision and UI guards in force.
    pub fn pending_elsewhere(&self, id: &str, current: &str) -> bool {
        self.windows().unwrap_or_default().iter().filter(|w| w.as_str() != current).any(|w| {
            self.session(w).ok().flatten()
                .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
                .is_some_and(|session| session["tabs"].as_array().is_some_and(|tabs| {
                    tabs.iter().any(|tab| tab["id"] == id && tab["body"].is_string())
                }))
        })
    }

    pub fn windows(&self) -> Result<Vec<String>, String> {
        self.strings("SELECT label FROM sessions WHERE label LIKE 'w-%' ORDER BY rowid")
    }

    pub fn session(&self, label: &str) -> Result<Option<String>, String> {
        self.open()?
            .query_row("SELECT payload FROM sessions WHERE label=?", [label], |r| {
                r.get(0)
            })
            .optional()
            .map_err(error)
    }

    pub fn checkpoint(
        &self,
        label: &str,
        payload: Option<String>,
        preserve: Option<&str>,
    ) -> Result<(), String> {
        let mut conn = self.open()?;
        let db = conn.transaction().map_err(error)?;
        if let Some(reason) = preserve {
            // A transient read error gets a fresh window on the next launch.
            // Keep malformed payloads available for repair outside the startup list.
            let prefix = match reason {
                "retry" => "w",
                "damaged" => "damaged",
                _ => return Err("Invalid recovery mode".into()),
            };
            let archived = format!("{prefix}-{}", uuid::Uuid::new_v4());
            db.execute(
                "UPDATE sessions SET label=? WHERE label=?",
                params![archived, label],
            )
            .map_err(error)?;
        }
        if let Some(payload) = payload {
            db.execute("INSERT INTO sessions VALUES(?,?) ON CONFLICT(label) DO UPDATE SET payload=excluded.payload",
                params![label,payload]).map_err(error)?;
        } else {
            db.execute("DELETE FROM sessions WHERE label=?", [label])
                .map_err(error)?;
        }
        db.commit().map_err(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notes::Store;
    #[test]
    fn recover_windows_and_pins_independently() {
        let root = tempfile::tempdir().unwrap();
        let db = Library::new(root.path());
        db.checkpoint("w-one", Some("draft".into()), None).unwrap();
        db.checkpoint("w-two", Some("draft two".into()), None)
            .unwrap();
        db.pin("a", true).unwrap();
        db.pin("b", true).unwrap();
        db.pin("a", true).unwrap();
        let db = Library::new(root.path());
        assert_eq!(db.pins().unwrap(), ["b", "a"]);
        db.pin("a", false).unwrap();
        assert_eq!(db.pins().unwrap(), ["b"]);
        db.checkpoint("w-one", None, None).unwrap();
        assert_eq!(db.windows().unwrap(), ["w-two"]);
        assert_eq!(db.session("w-two").unwrap().unwrap(), "draft two");
    }

    #[test]
    fn history_survives_external_edits_and_a_restore_can_be_undone() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().join("notes"), root.path().join("support"));
        let doc = store.create(Some("First".into()), "before", "txt").unwrap();
        let id = &doc.meta.id;
        let baseline = store.observe(&Default::default()).unwrap();
        std::fs::write(&doc.meta.path, "external").unwrap();
        store.observe(&baseline).unwrap();
        let external = store.read(id).unwrap();
        let latest = store
            .save(id, "local", Some("New".into()), &external.meta.revision)
            .unwrap();
        let versions = store.library.versions(id).unwrap();
        assert_eq!(versions.len(), 2);
        assert_eq!(versions[0].preview, "external");
        assert!(store
            .restore(id, versions[1].number, &external.meta.revision)
            .is_err());
        let restored = store
            .restore(id, versions[1].number, &latest.revision)
            .unwrap();
        assert_eq!(restored.body, "before");
        assert_eq!(restored.meta.title, "First");
        let previous = &store.library.versions(id).unwrap()[0];
        assert_eq!(previous.preview, "local");
        assert_eq!(previous.title, "New");
        assert!(store
            .library
            .snapshot("different", previous.number)
            .is_err());
    }

    #[test]
    fn automatic_title_and_manual_override_can_both_be_recovered() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().join("notes"), root.path().join("support"));
        for kind in ["md", "txt"] {
            let doc = store.create(None, "First line", kind).unwrap();
            let id = &doc.meta.id;
            let auto = store
                .set_auto_title(id, "Suggested", &doc.meta.revision)
                .unwrap();
            let manual = store
                .save(id, "Updated", Some("Mine".into()), &auto.revision)
                .unwrap();
            let list = store.library.versions(id).unwrap();
            assert_eq!(list[0].source, "auto");
            assert_eq!(list[1].source, "derived");
            let old = store.restore(id, list[0].number, &manual.revision).unwrap();
            assert_eq!(old.meta.title_source, "auto");
            assert_eq!(old.meta.title, "Suggested");
            assert_eq!(old.body, "First line");
            let saved = &store.library.versions(id).unwrap()[0];
            assert_eq!(saved.title, "Mine");
            assert_eq!(saved.source, "manual");
            let first = store
                .restore(id, list[1].number, &old.meta.revision)
                .unwrap();
            assert_eq!(first.meta.title_source, "derived");
        }
    }

    #[test]
    fn limit_and_dedup_are_per_note() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().join("notes"), root.path().join("support"));
        let mut doc = store.create(None, "body", "md").unwrap();
        for n in 0..55 {
            doc.meta.revision = n.to_string();
            store.library.remember(&doc.meta, "body").unwrap();
        }
        store.library.remember(&doc.meta, "body").unwrap();
        let list = store.library.versions(&doc.meta.id).unwrap();
        assert_eq!(list.len(), 50);
        assert_eq!(list[49].revision, "5");
    }

    #[test]
    fn checkpoint_quarantines_corrupt_sessions_but_retries_unread_sessions() {
        let root = tempfile::tempdir().unwrap();
        let db = Library::new(root.path());
        db.checkpoint("w-capture", Some("{".into()), None).unwrap();
        db.checkpoint("w-capture", Some("unsaved".into()), Some("damaged"))
            .unwrap();
        assert_eq!(db.windows().unwrap(), ["w-capture"]);
        assert_eq!(
            db.strings("SELECT payload FROM sessions WHERE label LIKE 'damaged-%'")
                .unwrap(),
            ["{"]
        );
        db.checkpoint("w-capture", None, Some("retry")).unwrap();
        let retry = db.windows().unwrap();
        assert_eq!(retry.len(), 1);
        assert!(uuid::Uuid::parse_str(retry[0].strip_prefix("w-").unwrap()).is_ok());
        assert_eq!(db.session(&retry[0]).unwrap().as_deref(), Some("unsaved"));
    }

    #[test]
    fn concurrent_open_and_checkpoint_are_serialized() {
        let root = tempfile::tempdir().unwrap();
        let db = Library::new(root.path());
        std::thread::scope(|scope| {
            for i in 0..8 {
                let db = &db;
                scope.spawn(move || {
                    db.checkpoint(&format!("w-{i}"), Some("payload".into()), None)
                        .unwrap()
                });
            }
        });
        assert_eq!(db.windows().unwrap().len(), 8);
    }
}
