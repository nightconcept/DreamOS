//! The SQLite backend of [`Store`]: `computers/<name>/dream.db`.
//!
//! - **Durability.** WAL mode with `synchronous=FULL`: a commit is on disk
//!   when [`Store::commit`] returns, and a process killed at any moment
//!   leaves the last commit whole (SQLite rolls back a half-written
//!   transaction on the next open). On macOS `fullfsync` is on too, so a
//!   commit also survives a power cut there. A [`Transition::lazy`] one (a
//!   line of a paste with more lines after it) commits with
//!   `synchronous=NORMAL`: it is whole after a crash of the process at
//!   once, and on disk with the paste's last line, whose sync writes the
//!   whole log, before any output of the paste is sent.
//! - **One writer.** Only the `dream` process that holds the computer's
//!   lock (`dream.lock`, see `session.rs`) opens the database, and it
//!   writes one transition at a time under the computer's mutex. Each
//!   transition is one `BEGIN IMMEDIATE` transaction, so commits keep one
//!   order.
//! - **Busy and locks.** No other writer exists, so `SQLITE_BUSY` comes only
//!   from an outside reader (such as the `sqlite3` tool) that holds a lock
//!   during a WAL checkpoint. The connection waits up to 5 s for it
//!   (`busy_timeout`); after that the commit fails, nothing of it is kept,
//!   and the session that sent it ends with the error.
//! - **Schema.** Versioned from the start: `schema_migrations` lists the
//!   migrations that ran. Version 1 is the journal (`inputs`, `commits`,
//!   `commit_paths`), a flat file table (`files`), the sessions
//!   (`sessions`, `history`) and `meta` (the last login). Decision 0001's
//!   tree nodes and revision records come later as new tables (`nodes`) and
//!   new columns of `commits` (a root hash and a parent), which a migration
//!   adds without changing any table of version 1: `commits` is already one
//!   record for each commit, in order.
//! - **Version 2** makes the history one shared history of all sessions
//!   (Nushell's default, decision 0006): `lines`, in the order they ran,
//!   replaces the per-session `history` (its rows are copied over, session
//!   by session). `sessions` gets `used_ms`, for retention, and `commits`
//!   an index on `input`.
//! - **Retention** ([`Store::prune`]): see "Retention" in
//!   `docs/repo/architecture.md`.

use rusqlite::{Connection, OptionalExtension, params};

use drsh::{Client, FsKind, Login, Time};

use super::{
    Accepted, Changed, FileChange, Recent, Retention, Saved, SavedSession, Store, StoreError,
    Transition, Window,
};
use crate::fault::{self, Point};

/// The migrations, in order. Each runs once, in its own transaction.
const MIGRATIONS: [(i64, &str); 3] = [(1, SCHEMA_1), (2, SCHEMA_2), (3, SCHEMA_3)];

const SCHEMA_1: &str = "
-- The ordered journal of inputs: each one is appended before it runs.
CREATE TABLE inputs (
    id     INTEGER PRIMARY KEY,   -- the order inputs were accepted in
    session TEXT,                 -- the session key; NULL for the boot
    kind   TEXT NOT NULL,         -- boot, start, keys or timer
    data   TEXT NOT NULL,
    at_ms  INTEGER NOT NULL,
    status TEXT NOT NULL          -- accepted, done or interrupted
);
-- One record for each committed line, in the one global order (F2-04).
CREATE TABLE commits (
    seq   INTEGER PRIMARY KEY,
    input INTEGER REFERENCES inputs(id),
    at_ms INTEGER NOT NULL
);
-- The paths each commit changed, for the concurrency check.
CREATE TABLE commit_paths (
    seq     INTEGER NOT NULL REFERENCES commits(seq),
    path    TEXT NOT NULL,
    shallow INTEGER NOT NULL,     -- 1: only the modified time changed
    PRIMARY KEY (seq, path, shallow)
) WITHOUT ROWID;
-- Dream's filesystem as it is now: one row for each entry.
CREATE TABLE files (
    path        TEXT PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('file', 'dir')),
    text        TEXT NOT NULL,
    modified_ms INTEGER NOT NULL,
    offset_min  INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE sessions (
    key        TEXT PRIMARY KEY,
    cwd        TEXT NOT NULL,
    created_ms INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE history (
    session TEXT NOT NULL REFERENCES sessions(key),
    n       INTEGER NOT NULL,
    line    TEXT NOT NULL,
    PRIMARY KEY (session, n)
) WITHOUT ROWID;
CREATE TABLE meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
";

const SCHEMA_2: &str = "
-- The shared history of all sessions, in the order the lines ran.
CREATE TABLE lines (
    id      INTEGER PRIMARY KEY,
    session TEXT NOT NULL,        -- the session that ran it
    line    TEXT NOT NULL
);
INSERT INTO lines (session, line) SELECT session, line FROM history ORDER BY session, n;
DROP TABLE history;
-- When a session last saved, for retention.
ALTER TABLE sessions ADD COLUMN used_ms INTEGER NOT NULL DEFAULT 0;
UPDATE sessions SET used_ms = created_ms;
CREATE INDEX commits_input ON commits(input);
";

const SCHEMA_3: &str = "
-- The audit log of kernel and shell swaps (F9-04), kept apart from the
-- journal's retention. Refused attempts with the same `merge` key are one
-- row that counts them (`times`).
CREATE TABLE swaps (
    id    INTEGER PRIMARY KEY,
    data  TEXT NOT NULL,
    at_ms INTEGER NOT NULL,
    merge TEXT UNIQUE,
    times INTEGER NOT NULL DEFAULT 1
);
INSERT INTO swaps (data, at_ms) SELECT data, at_ms FROM inputs WHERE kind = 'kernel' ORDER BY id;
DELETE FROM inputs WHERE kind = 'kernel';
-- What each change of a file replaced, oldest first: the entry as it was
-- before (`kind` NULL: there was none), so that a shadow replay can start
-- from the files as they were before the lines it replays.
CREATE TABLE undo (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    path        TEXT NOT NULL,
    kind        TEXT,
    text        TEXT NOT NULL DEFAULT '',
    modified_ms INTEGER NOT NULL DEFAULT 0,
    offset_min  INTEGER NOT NULL DEFAULT 0
);
-- The newest undo record when the line's transition began. NULL for a
-- line after the first of its transition, and for a line from before this
-- migration: no replay starts at one.
ALTER TABLE lines ADD COLUMN undo_from INTEGER;
";

/// One SQLite database for one computer.
pub struct Sqlite {
    db: Connection,
    in_tx: bool,
    lazy: bool,
}

fn err(what: &str) -> impl Fn(rusqlite::Error) -> StoreError + '_ {
    move |e| StoreError(format!("{what}: {e}"))
}

/// A count or id as SQLite's integer. They stay far below `i64::MAX`.
fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn kind_name(kind: FsKind) -> &'static str {
    match kind {
        FsKind::File => "file",
        FsKind::Dir => "dir",
    }
}

impl Sqlite {
    /// Open (or make) the database at `path`, and run the migrations it
    /// has not had.
    pub fn open(path: &std::path::Path) -> Result<Sqlite, StoreError> {
        let db = Connection::open(path).map_err(err("open"))?;
        db.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(err("busy_timeout"))?;
        let mode: String = db
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .map_err(err("journal_mode"))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(StoreError(format!(
                "the database cannot use WAL mode (it uses {mode})"
            )));
        }
        db.execute_batch(
            "PRAGMA synchronous = FULL; PRAGMA fullfsync = ON; PRAGMA foreign_keys = ON;",
        )
        .map_err(err("pragmas"))?;
        let mut store = Sqlite {
            db,
            in_tx: false,
            lazy: false,
        };
        store.migrate()?;
        Ok(store)
    }

    fn saved(&mut self) -> Result<Saved, StoreError> {
        let mut stmt = self
            .db
            .prepare("SELECT path, kind, text, modified_ms, offset_min FROM files")
            .map_err(err("load files"))?;
        let entries = stmt
            .query_map([], |r| {
                let kind: String = r.get(1)?;
                Ok(dream_kernel::host::Entry {
                    path: r.get(0)?,
                    kind: if kind == "dir" {
                        FsKind::Dir
                    } else {
                        FsKind::File
                    },
                    text: r.get(2)?,
                    modified: Time {
                        unix_ms: r.get(3)?,
                        offset_min: r.get(4)?,
                    },
                })
            })
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(err("load files"))?;
        drop(stmt);
        let seq: i64 = self
            .db
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM commits", [], |r| {
                r.get(0)
            })
            .map_err(err("load the journal"))?;
        let login: Option<String> = self
            .db
            .query_row("SELECT value FROM meta WHERE key = 'last_login'", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err("load the last login"))?;
        Ok(Saved {
            entries,
            seq: u64::try_from(seq).unwrap_or(0),
            last_login: login.as_deref().map(parse_login).transpose()?,
        })
    }

    fn commit_in_tx(&mut self, transition: &Transition) -> Result<(), StoreError> {
        self.start_tx()?;
        if let Err(e) = self.write(transition) {
            self.rollback();
            return Err(e);
        }
        fault::hit(Point::MidCommit);
        match self.db.execute_batch("COMMIT") {
            Ok(()) => {
                self.in_tx = false;
                Ok(())
            }
            Err(e) => {
                self.rollback();
                Err(StoreError(format!("commit: {e}")))
            }
        }
    }

    fn start_tx(&mut self) -> Result<(), StoreError> {
        if !self.in_tx {
            self.db
                .execute_batch("BEGIN IMMEDIATE")
                .map_err(err("begin"))?;
            self.in_tx = true;
        }
        Ok(())
    }

    fn restore_sync(&mut self) -> Result<(), StoreError> {
        if self.lazy && !self.in_tx {
            self.db
                .execute_batch("PRAGMA synchronous = FULL")
                .map_err(err("synchronous"))?;
            self.lazy = false;
        }
        Ok(())
    }

    fn migrate(&mut self) -> Result<(), StoreError> {
        self.db
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_migrations (
                    version    INTEGER PRIMARY KEY,
                    applied_ms INTEGER NOT NULL
                )",
            )
            .map_err(err("schema_migrations"))?;
        let have: i64 = self
            .db
            .query_row(
                "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
                [],
                |r| r.get(0),
            )
            .map_err(err("schema version"))?;
        let newest = MIGRATIONS.last().map_or(0, |m| m.0);
        if have > newest {
            return Err(StoreError(format!(
                "the database has schema version {have}, newer than this dream knows ({newest}); \
                 use a newer dream"
            )));
        }
        for (version, sql) in MIGRATIONS {
            if version <= have {
                continue;
            }
            let tx = self.db.transaction().map_err(err("migration"))?;
            tx.execute_batch(sql)
                .map_err(|e| StoreError(format!("migration {version}: {e}")))?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_ms) VALUES (?1, ?2)",
                params![version, crate::clock::unix_ms()],
            )
            .map_err(err("migration"))?;
            tx.commit().map_err(err("migration"))?;
        }
        Ok(())
    }

    fn window(&mut self, max: usize) -> Result<Window, StoreError> {
        let fail = err("read the journal for a shadow replay");
        let mut rows: Vec<(String, String, Option<i64>)> = self
            .db
            .prepare_cached("SELECT session, line, undo_from FROM lines ORDER BY id DESC LIMIT ?1")
            .and_then(|mut stmt| {
                stmt.query_map([int(u64::try_from(max).unwrap_or(u64::MAX))], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            })
            .map_err(&fail)?;
        rows.reverse();
        let pruned: i64 = self
            .db
            .query_row(
                "SELECT COALESCE((SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'undo_pruned'), 0)",
                [],
                |r| r.get(0),
            )
            .map_err(&fail)?;
        let start = rows
            .iter()
            .position(|(_, _, from)| from.is_some_and(|from| from >= pruned));
        let (base, lines) = match start {
            Some(start) => {
                let base = rows
                    .get(start)
                    .and_then(|(_, _, from)| *from)
                    .unwrap_or(pruned);
                let lines = rows
                    .into_iter()
                    .skip(start)
                    .map(|(session, line, _)| (session, line))
                    .collect();
                (base, lines)
            }
            None => (i64::MAX, Vec::new()),
        };
        let mut undo: Vec<(String, Option<String>, String, i64, i32)> = self
            .db
            .prepare_cached(
                "SELECT path, kind, text, modified_ms, offset_min FROM undo WHERE id > ?1 ORDER BY id DESC",
            )
            .and_then(|mut stmt| {
                stmt.query_map([base], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            })
            .map_err(&fail)?;
        let mut saved = self.saved()?;
        let mut files: std::collections::BTreeMap<String, dream_kernel::host::Entry> = saved
            .entries
            .drain(..)
            .map(|e| (e.path.clone(), e))
            .collect();
        for (path, kind, text, unix_ms, offset_min) in undo.drain(..) {
            match kind {
                None => {
                    files.remove(&path);
                }
                Some(kind) => {
                    let entry = dream_kernel::host::Entry {
                        path: path.clone(),
                        kind: if kind == "dir" {
                            FsKind::Dir
                        } else {
                            FsKind::File
                        },
                        text,
                        modified: Time {
                            unix_ms,
                            offset_min,
                        },
                    };
                    files.insert(path, entry);
                }
            }
        }
        saved.entries = files.into_values().collect();
        Ok(Window {
            before: saved,
            lines,
        })
    }

    fn undo_mark(&self) -> Result<i64, StoreError> {
        self.db
            .query_row(
                "SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name = 'undo'), 0)",
                [],
                |r| r.get(0),
            )
            .map_err(err("journal"))
    }

    fn keep_undo(&self, change: &FileChange) -> Result<(), StoreError> {
        let (path, below) = match change {
            FileChange::Remove(path) => (path.as_str(), true),
            FileChange::Put(entry) => (entry.path.as_str(), false),
            FileChange::Touch { path, .. } => (path.as_str(), false),
        };
        let fail = err("keep what a change replaced");
        if below && path == "/" {
            self.db
                .execute(
                    "INSERT INTO undo (path, kind, text, modified_ms, offset_min)
                     SELECT path, kind, text, modified_ms, offset_min FROM files",
                    [],
                )
                .map_err(fail)?;
            return Ok(());
        }
        if below {
            self.db
                .prepare_cached(
                    "INSERT INTO undo (path, kind, text, modified_ms, offset_min)
                     SELECT path, kind, text, modified_ms, offset_min FROM files
                     WHERE path = ?1 OR (path >= ?2 AND path < ?3)",
                )
                .and_then(|mut s| s.execute(params![path, format!("{path}/"), format!("{path}0")]))
                .map_err(fail)?;
            return Ok(());
        }
        let kept = self
            .db
            .prepare_cached(
                "INSERT INTO undo (path, kind, text, modified_ms, offset_min)
                 SELECT path, kind, text, modified_ms, offset_min FROM files WHERE path = ?1",
            )
            .and_then(|mut s| s.execute(params![path]))
            .map_err(&fail)?;
        if kept == 0 {
            self.db
                .prepare_cached("INSERT INTO undo (path, kind) VALUES (?1, NULL)")
                .and_then(|mut s| s.execute(params![path]))
                .map_err(fail)?;
        }
        Ok(())
    }

    fn write(&mut self, t: &Transition) -> Result<(), StoreError> {
        let at = t.at.map_or_else(crate::clock::unix_ms, |at| at.unix_ms);
        if let Some(input) = t.input {
            self.db
                .execute(
                    "UPDATE inputs SET status = 'done' WHERE id = ?1",
                    params![int(input)],
                )
                .map_err(err("journal"))?;
        }
        let input = t.input.map(int);
        let undo_from = self.undo_mark()?;
        for commit in &t.commits {
            self.db
                .execute(
                    "INSERT INTO commits (seq, input, at_ms) VALUES (?1, ?2, ?3)",
                    params![int(commit.seq), input, at],
                )
                .map_err(err("journal"))?;
            let mut insert = self
                .db
                .prepare_cached(
                    "INSERT OR IGNORE INTO commit_paths (seq, path, shallow) VALUES (?1, ?2, ?3)",
                )
                .map_err(err("journal"))?;
            for c in &commit.changed {
                insert
                    .execute(params![int(commit.seq), c.path, c.shallow])
                    .map_err(err("journal"))?;
            }
        }
        for change in &t.files {
            self.keep_undo(change)?;
            match change {
                FileChange::Remove(path) if path == "/" => {
                    self.db
                        .execute("DELETE FROM files", [])
                        .map_err(err("files"))?;
                }
                FileChange::Remove(path) => {
                    // The path, and every path below it: `<path>/` up to
                    // `<path>0` ('0' is the byte after '/').
                    self.db
                        .execute(
                            "DELETE FROM files WHERE path = ?1 OR (path >= ?2 AND path < ?3)",
                            params![path, format!("{path}/"), format!("{path}0")],
                        )
                        .map_err(err("files"))?;
                }
                FileChange::Put(entry) => {
                    self.db
                        .prepare_cached(
                            "INSERT OR REPLACE INTO files (path, kind, text, modified_ms, offset_min)
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                        )
                        .and_then(|mut s| {
                            s.execute(params![
                                entry.path,
                                kind_name(entry.kind),
                                entry.text,
                                entry.modified.unix_ms,
                                entry.modified.offset_min
                            ])
                        })
                        .map_err(err("files"))?;
                }
                FileChange::Touch { path, modified } => {
                    self.db
                        .execute(
                            "UPDATE files SET modified_ms = ?2, offset_min = ?3 WHERE path = ?1",
                            params![path, modified.unix_ms, modified.offset_min],
                        )
                        .map_err(err("files"))?;
                }
            }
        }
        if let Some(s) = &t.session {
            self.db
                .execute(
                    "INSERT INTO sessions (key, cwd, created_ms, used_ms) VALUES (?1, ?2, ?3, ?3)
                     ON CONFLICT (key) DO UPDATE SET cwd = excluded.cwd, used_ms = excluded.used_ms",
                    params![s.key, s.cwd, at],
                )
                .map_err(err("session"))?;
            let mut insert = self
                .db
                .prepare_cached("INSERT INTO lines (session, line, undo_from) VALUES (?1, ?2, ?3)")
                .map_err(err("history"))?;
            for (n, line) in s.lines.iter().enumerate() {
                let undo_from = (n == 0).then_some(undo_from);
                insert
                    .execute(params![s.key, line, undo_from])
                    .map_err(err("history"))?;
            }
        }
        if let Some(login) = &t.login {
            let json = serde_json::json!({
                "unix_ms": login.at.unix_ms,
                "offset_min": login.at.offset_min,
                "client": login.client.name(),
            });
            self.db
                .execute(
                    "INSERT OR REPLACE INTO meta (key, value) VALUES ('last_login', ?1)",
                    params![json.to_string()],
                )
                .map_err(err("last login"))?;
        }
        Ok(())
    }
}

fn parse_login(text: &str) -> Result<Login, StoreError> {
    let bad = || StoreError(format!("the last login is not a login record: {text}"));
    let json: serde_json::Value = serde_json::from_str(text).map_err(|_| bad())?;
    let unix_ms = json["unix_ms"].as_i64().ok_or_else(bad)?;
    let offset_min = json["offset_min"]
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .ok_or_else(bad)?;
    let client = json["client"]
        .as_str()
        .and_then(Client::from_name)
        .ok_or_else(bad)?;
    Ok(Login {
        at: Time {
            unix_ms,
            offset_min,
        },
        client,
    })
}

impl Store for Sqlite {
    fn load(&mut self) -> Result<Saved, StoreError> {
        // Inputs that were accepted but never completed by a commit: the
        // process died while they ran.
        self.db
            .execute(
                "UPDATE inputs SET status = 'interrupted' WHERE status = 'accepted'",
                [],
            )
            .map_err(err("recover the journal"))?;
        self.saved()
    }

    fn session(&mut self, key: &str) -> Result<Option<SavedSession>, StoreError> {
        let cwd: Option<String> = self
            .db
            .query_row("SELECT cwd FROM sessions WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .map_err(err("load the session"))?;
        Ok(cwd.map(|cwd| SavedSession { cwd }))
    }

    fn history(&mut self, max_lines: usize, max_bytes: usize) -> Result<Vec<String>, StoreError> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT line FROM lines ORDER BY id DESC LIMIT ?1")
            .map_err(err("load the history"))?;
        let limit = int(u64::try_from(max_lines).unwrap_or(u64::MAX));
        let rows = stmt
            .query_map([limit], |r| r.get::<_, String>(0))
            .map_err(err("load the history"))?;
        let mut lines = Vec::new();
        let mut bytes = 0usize;
        for line in rows {
            let line = line.map_err(err("load the history"))?;
            bytes = bytes.saturating_add(line.len());
            if bytes > max_bytes {
                break;
            }
            lines.push(line);
        }
        lines.reverse();
        Ok(lines)
    }

    fn prune_failed(&mut self, error: &StoreError) {
        eprintln!("dream: cannot prune the store: {error}");
    }

    fn prune(&mut self, keep: &Retention) -> Result<(), StoreError> {
        if self.in_tx {
            return Err(StoreError("prune: a transaction is open".to_owned()));
        }
        let tx = self.db.transaction().map_err(err("prune"))?;
        let max_seq: i64 = tx
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM commits", [], |r| {
                r.get(0)
            })
            .map_err(err("prune"))?;
        let cut = max_seq.saturating_sub(int(keep.commits));
        tx.execute("DELETE FROM commit_paths WHERE seq <= ?1", [cut])
            .map_err(err("prune the journal"))?;
        tx.execute("DELETE FROM commits WHERE seq <= ?1", [cut])
            .map_err(err("prune the journal"))?;
        let max_input: i64 = tx
            .query_row("SELECT COALESCE(MAX(id), 0) FROM inputs", [], |r| r.get(0))
            .map_err(err("prune"))?;
        // An interrupted input is a crash reference: never dropped.
        tx.execute(
            "DELETE FROM inputs WHERE id <= ?1 AND status = 'done'
             AND NOT EXISTS (SELECT 1 FROM commits WHERE commits.input = inputs.id)",
            [max_input.saturating_sub(int(keep.inputs))],
        )
        .map_err(err("prune the journal"))?;
        let max_line: i64 = tx
            .query_row("SELECT COALESCE(MAX(id), 0) FROM lines", [], |r| r.get(0))
            .map_err(err("prune"))?;
        let lines = int(u64::try_from(keep.lines).unwrap_or(u64::MAX));
        tx.execute(
            "DELETE FROM lines WHERE id <= ?1",
            [max_line.saturating_sub(lines)],
        )
        .map_err(err("prune the history"))?;
        // The newest lines whose bytes, summed from the newest, fit.
        let bytes = int(u64::try_from(keep.line_bytes).unwrap_or(u64::MAX));
        tx.execute(
            "DELETE FROM lines WHERE id < (
                 SELECT MIN(id) FROM (
                     SELECT id, SUM(length(CAST(line AS BLOB))) OVER (ORDER BY id DESC) AS total
                     FROM lines
                 ) WHERE total <= ?1
             )",
            [bytes],
        )
        .map_err(err("prune the history"))?;
        let cut: i64 = tx
            .query_row(
                "SELECT COALESCE(
                     (SELECT MIN(undo_from) FROM (SELECT undo_from FROM lines ORDER BY id DESC LIMIT ?1)),
                     (SELECT seq FROM sqlite_sequence WHERE name = 'undo'),
                     0)",
                [int(u64::try_from(super::REPLAY_LINES).unwrap_or(u64::MAX))],
                |r| r.get(0),
            )
            .map_err(err("prune the undo records"))?;
        tx.execute("DELETE FROM undo WHERE id <= ?1", [cut])
            .map_err(err("prune the undo records"))?;
        tx.execute(
            "INSERT INTO meta (key, value) VALUES ('undo_pruned', ?1)
             ON CONFLICT (key) DO UPDATE SET value = MAX(CAST(value AS INTEGER), CAST(excluded.value AS INTEGER))",
            [cut.to_string()],
        )
        .map_err(err("prune the undo records"))?;
        let sessions = int(u64::try_from(keep.sessions).unwrap_or(u64::MAX));
        tx.execute(
            "DELETE FROM sessions WHERE key NOT IN
                 (SELECT key FROM sessions ORDER BY used_ms DESC, created_ms DESC LIMIT ?1)",
            [sessions],
        )
        .map_err(err("prune the sessions"))?;
        tx.commit().map_err(err("prune"))
    }

    fn accept(&mut self, input: &Accepted<'_>) -> Result<u64, StoreError> {
        // Outside a transition's transaction this is its own durable commit.
        self.db
            .execute(
                "INSERT INTO inputs (session, kind, data, at_ms, status)
                 VALUES (?1, ?2, ?3, ?4, 'accepted')",
                params![input.session, input.kind, input.data, input.at.unix_ms],
            )
            .map_err(err("journal the input"))?;
        u64::try_from(self.db.last_insert_rowid())
            .map_err(|_| StoreError("journal the input: a negative id".to_owned()))
    }

    fn begin(&mut self) -> Result<(), StoreError> {
        self.restore_sync()?;
        self.start_tx()
    }

    fn changed_since(&mut self, seq: u64, max: usize) -> Result<Recent, StoreError> {
        let mut stmt = self
            .db
            .prepare_cached(
                "SELECT path, shallow FROM commit_paths WHERE seq > ?1 ORDER BY seq LIMIT ?2",
            )
            .map_err(err("read the journal"))?;
        let limit = int(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1));
        let mut changed = stmt
            .query_map(params![int(seq), limit], |r| {
                Ok(Changed {
                    path: r.get(0)?,
                    shallow: r.get(1)?,
                })
            })
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(err("read the journal"))?;
        let more = changed.len() > max;
        changed.truncate(max);
        Ok(Recent { changed, more })
    }

    fn commit(&mut self, transition: &Transition) -> Result<(), StoreError> {
        if transition.lazy && !self.in_tx {
            self.db
                .execute_batch("PRAGMA synchronous = NORMAL")
                .map_err(err("synchronous"))?;
            self.lazy = true;
        } else {
            self.restore_sync()?;
        }
        let result = self.commit_in_tx(transition);
        let _full_again_at_the_next_begin = self.restore_sync();
        result
    }

    fn rollback(&mut self) {
        if self.in_tx {
            // A failed rollback leaves SQLite to roll the transaction back
            // itself (it does on any error that ends one).
            let _ = self.db.execute_batch("ROLLBACK");
            self.in_tx = false;
        }
    }
}

impl super::Journal for Sqlite {
    fn snapshot(&mut self) -> Result<Saved, StoreError> {
        self.saved()
    }

    fn replay_window(&mut self, max: usize) -> Result<Window, StoreError> {
        self.db
            .execute_batch("BEGIN")
            .map_err(err("read the journal for a shadow replay"))?;
        let window = self.window(max);
        let _read_only_so_the_end_cannot_lose_a_write = self.db.execute_batch("COMMIT");
        window
    }

    fn audit(&mut self, data: &str, at_ms: i64, merge: Option<&str>) -> Result<(), StoreError> {
        let fail = err("audit");
        let tx = self.db.transaction().map_err(&fail)?;
        let times: i64 = match merge {
            Some(key) => tx
                .query_row(
                    "DELETE FROM swaps WHERE merge = ?1 RETURNING times",
                    [key],
                    |r| r.get(0),
                )
                .optional()
                .map_err(&fail)?
                .unwrap_or(0),
            None => 0,
        };
        tx.execute(
            "INSERT INTO swaps (data, at_ms, merge, times) VALUES (?1, ?2, ?3, ?4)",
            params![data, at_ms, merge, times.saturating_add(1)],
        )
        .map_err(&fail)?;
        tx.commit().map_err(fail)
    }

    fn audits(&mut self, max: usize) -> Result<Vec<(String, u64)>, StoreError> {
        let mut stmt = self
            .db
            .prepare_cached("SELECT data, times FROM swaps ORDER BY id DESC LIMIT ?1")
            .map_err(err("read the audit log"))?;
        let limit = int(u64::try_from(max).unwrap_or(u64::MAX));
        let mut rows = stmt
            .query_map([limit], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    u64::try_from(r.get::<_, i64>(1)?).unwrap_or(1),
                ))
            })
            .and_then(Iterator::collect::<Result<Vec<_>, _>>)
            .map_err(err("read the audit log"))?;
        rows.reverse();
        Ok(rows)
    }

    fn park(&mut self, data: &str) -> Result<(), StoreError> {
        let fail = err("park the sessions");
        let tx = self.db.transaction().map_err(&fail)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES ('parked', ?1)",
            [data],
        )
        .map_err(&fail)?;
        tx.execute(
            "INSERT OR REPLACE INTO meta (key, value)
             SELECT 'parked_input', CAST(COALESCE(MAX(id), 0) AS TEXT) FROM inputs",
            [],
        )
        .map_err(&fail)?;
        tx.commit().map_err(fail)
    }

    fn parked(&mut self) -> Result<Option<String>, StoreError> {
        self.db
            .query_row(
                "SELECT p.value FROM meta p, meta i
                 WHERE p.key = 'parked' AND i.key = 'parked_input'
                   AND CAST(i.value AS INTEGER) = (SELECT COALESCE(MAX(id), 0) FROM inputs)",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(err("read the parked sessions"))
    }

    fn unpark(&mut self) -> Result<(), StoreError> {
        self.db
            .execute(
                "DELETE FROM meta WHERE key IN ('parked', 'parked_input')",
                [],
            )
            .map(|_| ())
            .map_err(err("drop the parked sessions"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synchronous(store: &Sqlite) -> i64 {
        store
            .db
            .query_row("PRAGMA synchronous", [], |r| r.get(0))
            .unwrap_or(-1)
    }

    #[test]
    fn a_lazy_commit_leaves_the_next_commit_in_a_begun_transaction_synced() {
        let dir = std::env::temp_dir().join(format!("dream-sqlite-lazy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a temp dir");
        let mut store = Sqlite::open(&dir.join("dream.db")).expect("a store");
        assert_eq!(synchronous(&store), 2);
        let lazy = Transition {
            lazy: true,
            ..Transition::default()
        };
        store.commit(&lazy).expect("a lazy commit");
        assert_eq!(synchronous(&store), 2, "FULL again after a lazy commit");
        store.begin().expect("a begun transaction");
        store
            .commit(&Transition::default())
            .expect("a commit in that transaction");
        assert_eq!(synchronous(&store), 2, "the commit in a transaction syncs");
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
