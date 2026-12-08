//! Jerry's database: one SQLite file (`%APPDATA%\Jerry\jerry.db`) for everything that persists.
//!
//! - WAL journal; the schema version is SQLite's `user_version`, moved forward by
//!   `rusqlite_migration`.
//! - Before a migration the file is copied to `jerry.db.v{N}.bak` (`N` = the version it had).
//! - A file that isn't a database or fails SQLite's quick check is moved aside to
//!   `jerry.db.corrupt` and Jerry starts with a fresh one.
//! - A file from a newer Jerry (a higher schema version) is left as it is and opening fails.
//!
//! Jerry never overwrites or deletes these files: a name that is taken gets `.2`, `.3`, ...

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use rusqlite_migration::{M, Migrations};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

use crate::error::{ErrorCode, JerryError};
use crate::session::{FolderView, Session};
use crate::settings::Settings;

mod favorites;
mod journal;
mod search_history;

pub use search_history::SEARCH_HISTORY;

/// The schema, one entry per version. Append only: a released migration never changes.
const MIGRATIONS: &[M<'static>] = &[
    M::up(include_str!("storage/migrations/0001-v0.1.sql")),
    M::up(include_str!("storage/migrations/0002-network-places.sql")),
    M::up(include_str!("storage/migrations/0003-transfer-journal.sql")),
    M::up(include_str!("storage/migrations/0004-search-history.sql")),
    M::up(include_str!("storage/migrations/0005-transfer-names.sql")),
];

/// The schema version this Jerry writes.
pub const SCHEMA_VERSION: usize = MIGRATIONS.len();

/// How long a statement waits for another connection's lock (a second Jerry) before failing.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// A shortcut the user changed (the `keybindings` table). The command registry and the default
/// shortcuts live in the UI (`src/commands/`); the core only keeps the changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct Keybinding {
    /// The command's id in the registry, for example `newFolder`.
    pub command: String,
    /// The shortcut with US key names (`Ctrl+Shift+N`), or none: the user removed the default.
    pub shortcut: Option<String>,
}

/// Recently opened folders kept in `recent_folders`; past it the ones opened longest ago go.
pub const RECENT_FOLDERS: usize = 500;

/// Folders whose views `folder_views` keeps; past it the ones used longest ago go.
pub const FOLDER_VIEWS: usize = 5_000;

/// A folder from `recent_folders`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFolder {
    /// The exact path, as core keeps it (`\\?\` long form).
    pub path: PathBuf,
    /// When it was last opened, in ms since the Unix epoch.
    pub last_opened: i64,
    /// How many times it was opened.
    pub open_count: u32,
}

/// The open database, with the settings read from it.
pub struct Storage {
    conn: Connection,
    settings: Settings,
}

impl Storage {
    /// Opens the database at `path`, creating its folder and the file if needed, and migrates it
    /// to [`SCHEMA_VERSION`]. Blocking IO: call it from a background job.
    pub fn open(path: &Path) -> Result<Self, JerryError> {
        Self::open_with(path, &Migrations::from_slice(MIGRATIONS))
    }

    /// A database in memory, for when the file can't be used: Jerry runs on the defaults and
    /// saves nothing.
    pub fn in_memory() -> Result<Self, JerryError> {
        let mut conn = Connection::open_in_memory()?;
        Migrations::from_slice(MIGRATIONS).to_latest(&mut conn)?;
        Self::with_connection(conn)
    }

    /// The settings, defaults filled in.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// Sets the setting `key` to `value` and saves it. Returns whether the settings changed.
    ///
    /// Fails with `Internal` for an unknown key or a value that doesn't fit it. A value equal to
    /// the default removes the key's row, so a later Jerry with a new default applies it.
    pub fn set_setting(&mut self, key: &str, value: Value) -> Result<bool, JerryError> {
        let next = self.settings.with(key, value)?;
        if next == self.settings {
            return Ok(false);
        }
        let value = next.get(key).ok_or_else(JerryError::internal)?;
        if Settings::default().get(key).as_ref() == Some(&value) {
            self.conn
                .execute("DELETE FROM settings WHERE key = ?1", [key])?;
        } else {
            self.conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, value.to_string()],
            )?;
        }
        self.settings = next;
        Ok(true)
    }

    /// The shortcuts the user changed, by command id. Every other command keeps its default.
    pub fn keybindings(&self) -> Result<Vec<Keybinding>, JerryError> {
        let rows = self
            .conn
            .prepare("SELECT command, shortcut FROM keybindings ORDER BY command")?
            .query_map([], |row| {
                Ok(Keybinding {
                    command: row.get(0)?,
                    shortcut: row.get(1)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Notes that `folder` (the exact path, as core keeps it) was opened at `at` (ms since the
    /// Unix epoch): its last open time and its count. Past [`RECENT_FOLDERS`] folders, the ones
    /// opened longest ago go.
    pub fn visit_folder(&mut self, folder: &Path, at: i64) -> Result<(), JerryError> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO recent_folders (path, last_opened, open_count) VALUES (?1, ?2, 1)
             ON CONFLICT (path) DO UPDATE
             SET last_opened = excluded.last_opened, open_count = open_count + 1",
            params![path_blob(folder), at],
        )?;
        tx.execute(
            "DELETE FROM recent_folders WHERE path IN (
                 SELECT path FROM recent_folders ORDER BY last_opened DESC LIMIT -1 OFFSET ?1
             )",
            [RECENT_FOLDERS as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The recently opened folders, the latest first, at most `limit`.
    pub fn recent_folders(&self, limit: usize) -> Result<Vec<RecentFolder>, JerryError> {
        let rows = self
            .conn
            .prepare(
                "SELECT path, last_opened, open_count FROM recent_folders
                 ORDER BY last_opened DESC LIMIT ?1",
            )?
            .query_map([limit as i64], |row| {
                Ok(RecentFolder {
                    path: blob_path(&row.get::<_, Vec<u8>>(0)?),
                    last_opened: row.get(1)?,
                    open_count: row.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// The view `folder` (the exact path) was last left in, if Jerry remembers one. Only reads,
    /// so opening a folder never waits for another Jerry's write: when it was used goes in later
    /// ([`Storage::touch_folder_views`]). A row that can't be read counts as none; the next save
    /// replaces it.
    pub fn folder_view(&self, folder: &Path) -> Result<Option<FolderView>, JerryError> {
        let row: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT view, sort, columns FROM folder_views WHERE path = ?1",
                [path_blob(folder)],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((view, sort, columns)) = row else {
            return Ok(None);
        };
        let parsed = (|| {
            let view = FolderView {
                view: serde_json::from_value(Value::String(view)).ok()?,
                sort: serde_json::from_str(&sort).ok()?,
                columns: serde_json::from_str(&columns).ok()?,
            };
            view.columns.is_sane().then_some(view)
        })();
        if parsed.is_none() {
            tracing::warn!("ignoring a folder view that can't be read");
        }
        Ok(parsed)
    }

    /// Notes that the views of `folders` (exact paths) were used at `at` (ms since the Unix
    /// epoch), so they are the last to go. Folders without a remembered view are skipped.
    pub fn touch_folder_views(&mut self, folders: &[PathBuf], at: i64) -> Result<(), JerryError> {
        let tx = self.conn.transaction()?;
        {
            let mut touch = tx.prepare("UPDATE folder_views SET last_used = ?2 WHERE path = ?1")?;
            for folder in folders {
                touch.execute(params![path_blob(folder), at])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Remembers `view` for `folder` (the exact path), used at `at`. Past [`FOLDER_VIEWS`]
    /// folders, the ones used longest ago go.
    pub fn save_folder_view(
        &mut self,
        folder: &Path,
        view: &FolderView,
        at: i64,
    ) -> Result<(), JerryError> {
        self.save_folder_view_keeping(folder, view, at, FOLDER_VIEWS)
    }

    fn save_folder_view_keeping(
        &mut self,
        folder: &Path,
        view: &FolderView,
        at: i64,
        keep: usize,
    ) -> Result<(), JerryError> {
        let json = |value: Result<Value, serde_json::Error>| {
            value.map_err(|error| {
                tracing::warn!(%error, "a folder view didn't serialize");
                JerryError::internal()
            })
        };
        let kind = match json(serde_json::to_value(view.view))? {
            Value::String(kind) => kind,
            _ => return Err(JerryError::internal()),
        };
        let sort = json(serde_json::to_value(view.sort))?.to_string();
        let columns = json(serde_json::to_value(&view.columns))?.to_string();
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO folder_views (path, view, sort, columns, last_used)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (path) DO UPDATE SET view = excluded.view, sort = excluded.sort,
                 columns = excluded.columns, last_used = excluded.last_used",
            params![path_blob(folder), kind, sort, columns, at],
        )?;
        tx.execute(
            "DELETE FROM folder_views WHERE path IN (
                 SELECT path FROM folder_views ORDER BY last_used DESC LIMIT -1 OFFSET ?1
             )",
            [keep as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The saved session, made safe to restore; `None` if there is none, or it can't be read or
    /// is in another format (logged).
    pub fn session(&self) -> Result<Option<Session>, JerryError> {
        let state: Option<String> = self
            .conn
            .query_row("SELECT state FROM session WHERE id = 1", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(state.as_deref().and_then(Session::from_json))
    }

    /// Saves `session` in place of the one before, at `at` (ms since the Unix epoch).
    pub fn save_session(&mut self, session: &Session, at: i64) -> Result<(), JerryError> {
        let state = serde_json::to_string(session).map_err(|error| {
            tracing::warn!(%error, "the session didn't serialize");
            JerryError::internal()
        })?;
        self.conn.execute(
            "INSERT INTO session (id, state, saved) VALUES (1, ?1, ?2)
             ON CONFLICT (id) DO UPDATE SET state = excluded.state, saved = excluded.saved",
            params![state, at],
        )?;
        Ok(())
    }

    /// The network locations the user added to the sidebar, in sidebar order: exact paths, as
    /// [`add_network_place`](Self::add_network_place) got them.
    pub fn network_places(&self) -> Result<Vec<PathBuf>, JerryError> {
        let rows = self
            .conn
            .prepare("SELECT path FROM network_places ORDER BY position")?
            .query_map([], |row| Ok(blob_path(&row.get::<_, Vec<u8>>(0)?)))?
            .collect::<Result<_, _>>()?;
        Ok(rows)
    }

    /// Adds a network location (an exact path, as [`network_place`](crate::drives::network_place)
    /// makes it) at the end. False if it was there already: it keeps its place.
    pub fn add_network_place(&mut self, path: &Path) -> Result<bool, JerryError> {
        let added = self.conn.execute(
            "INSERT INTO network_places (path, position)
             VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM network_places))
             ON CONFLICT (path) DO NOTHING",
            params![path_blob(path)],
        )?;
        Ok(added > 0)
    }

    /// Removes a network location from the sidebar. False if it wasn't there.
    pub fn remove_network_place(&mut self, path: &Path) -> Result<bool, JerryError> {
        let removed = self.conn.execute(
            "DELETE FROM network_places WHERE path = ?1",
            params![path_blob(path)],
        )?;
        Ok(removed > 0)
    }

    pub(crate) fn open_with(path: &Path, migrations: &Migrations<'_>) -> Result<Self, JerryError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|error| JerryError::from(error).at(dir))?;
        }
        let mut existed = path.metadata().is_ok_and(|metadata| metadata.len() > 0);
        let mut conn = connect(path)?;
        if let Some(problem) = damage(&conn)? {
            drop(conn);
            let moved = move_aside(path)?;
            tracing::error!(
                %problem,
                moved = %moved.display(),
                "jerry.db is damaged; moved it aside, starting with a fresh one"
            );
            existed = false;
            conn = connect(path)?;
        }

        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            tracing::warn!(mode, "jerry.db isn't in WAL mode");
        }
        // A commit doesn't wait for the disk: the transfer journal writes once per file. A Jerry
        // that dies loses nothing it committed; a power cut can lose the last commits, never the
        // file.
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", true)?;

        let version = user_version(&conn)?;
        let pending = migrations.pending_migrations(&conn)?;
        if pending < 0 {
            tracing::error!(
                version,
                "jerry.db is from a newer Jerry; leaving it as it is"
            );
            return Err(JerryError::internal().at(path));
        }
        if existed && pending > 0 {
            let backup = back_up(&conn, path, version)?;
            tracing::info!(version, backup = %backup.display(), "copied jerry.db before migrating");
        }
        migrations.to_latest(&mut conn)?;
        tracing::info!(
            path = %path.display(),
            version = user_version(&conn)?,
            "storage open"
        );
        Self::with_connection(conn)
    }

    fn with_connection(conn: Connection) -> Result<Self, JerryError> {
        let rows = conn
            .prepare("SELECT key, value FROM settings")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        let settings = Settings::from_rows(rows);
        Ok(Self { conn, settings })
    }
}

/// A path as the tables keep it: its exact UTF-16 code units, little-endian, so a name that isn't
/// valid Unicode survives too.
fn path_blob(path: &Path) -> Vec<u8> {
    path.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn blob_path(blob: &[u8]) -> PathBuf {
    let (pairs, _) = blob.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|&pair| u16::from_le_bytes(pair)).collect();
    PathBuf::from(OsString::from_wide(&units))
}

fn connect(path: &Path) -> Result<Connection, JerryError> {
    let conn = Connection::open(path).map_err(|error| JerryError::from(error).at(path))?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// What is wrong with the file, if it isn't a database or fails SQLite's quick check. Other
/// errors (a lock, say) aren't damage and fail the open.
fn damage(conn: &Connection) -> Result<Option<String>, JerryError> {
    match conn.query_row("PRAGMA quick_check(1)", [], |row| row.get::<_, String>(0)) {
        Ok(result) if result == "ok" => Ok(None),
        Ok(problem) => Ok(Some(problem)),
        Err(error)
            if matches!(
                error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt)
            ) =>
        {
            Ok(Some(error.to_string()))
        }
        Err(error) => Err(error.into()),
    }
}

fn user_version(conn: &Connection) -> Result<usize, JerryError> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    usize::try_from(version).map_err(|_| JerryError::internal())
}

/// Copies the database to `jerry.db.v{version}.bak` (consistent, WAL included).
fn back_up(conn: &Connection, path: &Path, version: usize) -> Result<PathBuf, JerryError> {
    let backup = free_path(&with_suffix(path, &format!(".v{version}.bak")));
    let target = backup
        .to_str()
        .ok_or_else(|| JerryError::internal().at(&backup))?;
    conn.execute("VACUUM INTO ?1", [target])
        .map_err(|error| JerryError::from(error).at(&backup))?;
    Ok(backup)
}

/// Moves a damaged database and its WAL files to `jerry.db.corrupt` (`-wal`, `-shm`).
fn move_aside(path: &Path) -> Result<PathBuf, JerryError> {
    let moved = free_path(&with_suffix(path, ".corrupt"));
    for suffix in ["", "-wal", "-shm"] {
        let from = with_suffix(path, suffix);
        if suffix.is_empty() || from.exists() {
            std::fs::rename(&from, with_suffix(&moved, suffix))
                .map_err(|error| JerryError::from(error).at(&from))?;
        }
    }
    Ok(moved)
}

/// `path`, or `path.2`, `path.3`, ...: the first one that is free along with its `-wal` and
/// `-shm` names. `std::fs::rename` replaces an existing file, so taken names are never used.
fn free_path(path: &Path) -> PathBuf {
    let taken = |path: &Path| {
        ["", "-wal", "-shm"]
            .iter()
            .any(|s| with_suffix(path, s).exists())
    };
    let mut candidate = path.to_path_buf();
    let mut n = 2;
    while taken(&candidate) {
        candidate = with_suffix(path, &format!(".{n}"));
        n += 1;
    }
    candidate
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

impl From<rusqlite::Error> for JerryError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode as Sqlite;
        let code = match error.sqlite_error_code() {
            Some(Sqlite::DatabaseBusy | Sqlite::DatabaseLocked) => ErrorCode::InUse { app: None },
            Some(Sqlite::DiskFull) => ErrorCode::NoSpace {
                needed: None,
                available: None,
            },
            Some(Sqlite::PermissionDenied | Sqlite::ReadOnly) => ErrorCode::AccessDenied,
            _ => ErrorCode::Internal,
        };
        tracing::warn!(%error, "database error");
        Self::new(code)
    }
}

impl From<rusqlite_migration::Error> for JerryError {
    fn from(error: rusqlite_migration::Error) -> Self {
        match error {
            rusqlite_migration::Error::RusqliteError { err, query } => {
                tracing::warn!(query, "migration failed");
                err.into()
            }
            other => {
                tracing::warn!(error = %other, "migration failed");
                Self::internal()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::settings::View;
    use crate::sort::SortColumn;

    const EXTRA_TABLE: M<'static> = M::up("CREATE TABLE extra (x INTEGER) STRICT;");

    fn tables(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .expect("prepare")
            .query_map([], |row| row.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    #[test]
    fn migrating_copies_the_file_first() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("jerry.db");
        let mut v1 = Storage::open_with(&path, &Migrations::from_slice(&MIGRATIONS[..1]))
            .expect("opens at v1");
        v1.set_setting("theme", json!("dark")).expect("saves");
        drop(v1);

        let v2 = [MIGRATIONS[0].clone(), EXTRA_TABLE];
        let migrated = Storage::open_with(&path, &Migrations::from_slice(&v2)).expect("migrates");
        assert_eq!(migrated.settings().theme, crate::settings::Theme::Dark);
        assert_eq!(user_version(&migrated.conn).expect("version"), 2);
        assert!(tables(&migrated.conn).contains(&"extra".to_owned()));

        let backup = Connection::open(dir.path().join("jerry.db.v1.bak")).expect("backup");
        assert_eq!(user_version(&backup).expect("version"), 1);
        assert!(!tables(&backup).contains(&"extra".to_owned()));
        let theme: String = backup
            .query_row(
                "SELECT value FROM settings WHERE key = 'theme'",
                [],
                |row| row.get(0),
            )
            .expect("the setting is in the copy");
        assert_eq!(theme, r#""dark""#);
    }

    #[test]
    fn a_failed_migration_leaves_the_file_as_it_was() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("jerry.db");
        drop(Storage::open_with(&path, &Migrations::from_slice(&MIGRATIONS[..1])).expect("v1"));

        let broken = [MIGRATIONS[0].clone(), EXTRA_TABLE, M::up("NOT SQL;")];
        let failed = Storage::open_with(&path, &Migrations::from_slice(&broken));
        assert!(failed.is_err());

        let conn = Connection::open(&path).expect("reopens");
        assert_eq!(user_version(&conn).expect("version"), 1);
        assert!(!tables(&conn).contains(&"extra".to_owned()), "rolled back");
        assert!(dir.path().join("jerry.db.v1.bak").exists());
    }

    #[test]
    fn commits_dont_wait_for_the_disk() {
        let dir = tempfile::tempdir().expect("temp dir");
        let storage = Storage::open(&dir.path().join("jerry.db")).expect("opens");
        let synchronous: i64 = storage
            .conn
            .pragma_query_value(None, "synchronous", |row| row.get(0))
            .expect("reads");
        assert_eq!(synchronous, 1, "NORMAL");
    }

    #[test]
    fn a_new_file_needs_no_copy() {
        let dir = tempfile::tempdir().expect("temp dir");
        drop(Storage::open(&dir.path().join("jerry.db")).expect("opens"));
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("dir")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert!(
            names
                .iter()
                .all(|name| !name.to_string_lossy().contains(".bak")),
            "{names:?}"
        );
    }

    #[test]
    fn keybindings_are_the_changed_shortcuts() {
        let storage = Storage::in_memory().expect("opens");
        assert_eq!(storage.keybindings(), Ok(vec![]));

        storage
            .conn
            .execute_batch(
                "INSERT INTO keybindings (command, shortcut) VALUES
                     ('selectAll', NULL), ('newFolder', 'Ctrl+Alt+F'), ('ბრძანება', 'Ctrl+K');",
            )
            .expect("inserts");
        let keybinding = |command: &str, shortcut: Option<&str>| Keybinding {
            command: command.to_owned(),
            shortcut: shortcut.map(str::to_owned),
        };
        assert_eq!(
            storage.keybindings(),
            Ok(vec![
                keybinding("newFolder", Some("Ctrl+Alt+F")),
                keybinding("selectAll", None),
                keybinding("ბრძანება", Some("Ctrl+K")),
            ])
        );
    }

    fn view(column: SortColumn, descending: bool) -> FolderView {
        let mut view = FolderView::new(View::Details);
        view.sort.column = column;
        view.sort.descending = descending;
        view
    }

    #[test]
    fn folder_views_are_remembered_by_exact_path() {
        let mut storage = Storage::in_memory().expect("opens");
        let drawings = Path::new(r"\\?\D:\პროექტები\ნახაზები");
        assert_eq!(storage.folder_view(drawings), Ok(None));

        let mut by_date = view(SortColumn::Modified, true);
        by_date.columns.widths.insert(SortColumn::Modified, 150);
        by_date
            .columns
            .hidden
            .retain(|&column| column != SortColumn::Created);
        storage
            .save_folder_view(drawings, &by_date, 2)
            .expect("saves");
        assert_eq!(storage.folder_view(drawings), Ok(Some(by_date.clone())));
        // Case matters to the key: the path is exact.
        assert_eq!(
            storage.folder_view(Path::new(r"\\?\d:\პროექტები\ნახაზები")),
            Ok(None)
        );

        let by_size = view(SortColumn::Size, false);
        storage
            .save_folder_view(drawings, &by_size, 5)
            .expect("replaces");
        assert_eq!(storage.folder_view(drawings), Ok(Some(by_size)));
    }

    #[test]
    fn folder_views_keep_the_most_recently_used() {
        let mut storage = Storage::in_memory().expect("opens");
        let folder = |n: u32| PathBuf::from(format!(r"\\?\C:\f{n}"));
        for n in 0..3 {
            storage
                .save_folder_view_keeping(&folder(n), &view(SortColumn::Size, false), n.into(), 3)
                .expect("saves");
        }
        // Using f0 makes f1 the oldest, so it goes when f3 comes. A folder without a view is
        // skipped.
        storage
            .touch_folder_views(&[folder(0), folder(9)], 10)
            .expect("touches");
        storage
            .save_folder_view_keeping(&folder(3), &view(SortColumn::Type, false), 11, 3)
            .expect("saves");
        let kept: Vec<bool> = (0..4)
            .map(|n| storage.folder_view(&folder(n)).expect("reads").is_some())
            .collect();
        assert_eq!(kept, [true, false, true, true]);
    }

    #[test]
    fn a_folder_view_that_cant_be_read_counts_as_none() {
        let mut storage = Storage::in_memory().expect("opens");
        let folder = Path::new(r"\\?\C:\x");
        storage
            .conn
            .execute(
                "INSERT INTO folder_views (path, view, sort, columns, last_used)
                 VALUES (?1, 'details', '{}', '[]', 0)",
                [path_blob(folder)],
            )
            .expect("inserts");
        assert_eq!(storage.folder_view(folder), Ok(None));
        storage
            .save_folder_view(folder, &view(SortColumn::Size, false), 2)
            .expect("the next save replaces it");
        assert!(storage.folder_view(folder).expect("reads").is_some());
    }

    #[test]
    fn the_session_is_one_row() {
        let mut storage = Storage::in_memory().expect("opens");
        assert_eq!(storage.session(), Ok(None));
        let first = Session::at(Path::new(r"\\?\C:\Users\თენგო"), View::Details);
        storage.save_session(&first, 1).expect("saves");
        let second = Session::at(Path::new(r"\\?\D:\ნახაზები"), View::Details);
        storage.save_session(&second, 2).expect("replaces");
        assert_eq!(storage.session(), Ok(Some(second)));

        storage
            .conn
            .execute("UPDATE session SET state = 'garbage'", [])
            .expect("damages");
        assert_eq!(storage.session(), Ok(None), "a damaged session starts anew");
    }

    #[test]
    fn network_places_keep_their_order() {
        let mut storage = Storage::in_memory().expect("opens");
        assert_eq!(storage.network_places(), Ok(vec![]));
        let nas = PathBuf::from(r"\\?\UNC\INSTA-NAS01\Projects");
        let georgian = PathBuf::from(r"\\?\UNC\nas\პროექტები");
        assert_eq!(storage.add_network_place(&nas), Ok(true));
        assert_eq!(storage.add_network_place(&georgian), Ok(true));
        assert_eq!(storage.add_network_place(&nas), Ok(false), "already there");
        assert_eq!(
            storage.network_places(),
            Ok(vec![nas.clone(), georgian.clone()])
        );
        assert_eq!(storage.remove_network_place(&nas), Ok(true));
        assert_eq!(storage.remove_network_place(&nas), Ok(false));
        assert_eq!(
            storage.add_network_place(&nas),
            Ok(true),
            "back, at the end"
        );
        assert_eq!(storage.network_places(), Ok(vec![georgian, nas]));
    }

    #[test]
    fn free_path_skips_taken_names() {
        let dir = tempfile::tempdir().expect("temp dir");
        let base = dir.path().join("jerry.db.corrupt");
        assert_eq!(free_path(&base), base);
        std::fs::write(&base, "").expect("write");
        assert_eq!(free_path(&base), dir.path().join("jerry.db.corrupt.2"));
        std::fs::write(dir.path().join("jerry.db.corrupt.2-wal"), "").expect("write");
        assert_eq!(free_path(&base), dir.path().join("jerry.db.corrupt.3"));
    }
}
