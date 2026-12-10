//! Durable storage for the clipboard history, owned by one writer thread.
//!
//! The in-memory store is the source of truth while Blazer runs; this module
//! loads it at startup and mirrors every change afterwards. Writes arrive as
//! [`Op`]s on a channel and are applied in batches, one transaction each, so
//! capturing a copy never waits for the disk. Large data lives in
//! content-addressed files next to the database. Everything is created
//! owner-only (0600 files, 0700 directory): the history can hold secrets.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use rusqlite::{Connection, OptionalExtension, params};

use super::{Rep, RepData};

const SCHEMA_VERSION: i64 = 1;
const FILE_MODE: u32 = 0o600;
const DIR_MODE: u32 = 0o700;

#[derive(Debug, thiserror::Error)]
pub enum PersistError {
    #[error("clipboard database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("clipboard storage {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// One stored clip, as persisted.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: u64,
    pub hash: [u8; 32],
    pub source_app: Option<String>,
    pub source_name: Option<String>,
    pub first_copied: u64,
    pub last_copied: u64,
    pub copies: u64,
    pub pinned_at: Option<u64>,
    /// Total size of the copied data.
    pub bytes: u64,
    pub reps: Vec<Rep>,
}

pub enum Op {
    Insert(Box<Row>),
    Touch {
        id: u64,
        last_copied: u64,
        copies: u64,
        source_app: Option<String>,
        source_name: Option<String>,
    },
    Pin {
        id: u64,
        pinned_at: Option<u64>,
    },
    /// Delete clips, then the blob files no clip references any more.
    Delete {
        ids: Vec<u64>,
        blobs: Vec<String>,
    },
    /// Reply once every earlier op is applied.
    Flush(Sender<()>),
}

/// Blobs captured but not yet written, readable by anyone who needs the
/// file before the writer gets to it.
pub type Pending = Arc<Mutex<HashMap<String, Arc<[u8]>>>>;

/// Blobs whose last clip was deleted, awaiting the writer. Copying the same
/// data again takes its hash back out before reusing the file, so the
/// writer deletes only files no clip has claimed since.
pub type Doomed = Arc<Mutex<HashSet<String>>>;

/// Location of a clip's data files, and of the spool directory the shell
/// writes large pasteboard data into.
#[derive(Debug, Clone)]
pub struct Blobs {
    dir: PathBuf,
    spool: PathBuf,
}

impl Blobs {
    pub fn path(&self, hash: &str) -> PathBuf {
        self.dir.join(hash)
    }

    pub fn spool(&self) -> &Path {
        &self.spool
    }

    /// Whether `file` sits directly in the spool directory. Only such files
    /// are taken over (moved or deleted); anything else is refused.
    pub fn owns(&self, file: &Path) -> bool {
        let parent = file.parent().and_then(|p| fs::canonicalize(p).ok());
        parent.is_some_and(|p| fs::canonicalize(&self.spool).is_ok_and(|s| s == p))
            && file.file_name().is_some()
    }

    /// Move a spooled `file` in as blob `hash` (owner-only); if the blob
    /// already exists the file is just dropped.
    pub fn adopt(&self, hash: &str, file: &Path) -> Result<(), PersistError> {
        let target = self.path(hash);
        let io = |source| PersistError::Io {
            path: target.clone(),
            source,
        };
        if target.exists() {
            return fs::remove_file(file).map_err(io);
        }
        fs::set_permissions(file, fs::Permissions::from_mode(FILE_MODE)).map_err(io)?;
        if fs::rename(file, &target).is_err() {
            // Different volume: copy, then drop the original.
            let bytes = fs::read(file).map_err(io)?;
            self.write(hash, &bytes)?;
            fs::remove_file(file).map_err(io)?;
        }
        Ok(())
    }

    /// Write `bytes` as blob `hash` unless it exists: owner-only, atomically.
    /// Safe to call concurrently for the same blob (the writer thread and a
    /// paste that needs the file first): each call uses its own temp file.
    pub fn write(&self, hash: &str, bytes: &[u8]) -> Result<(), PersistError> {
        static TEMP: AtomicU64 = AtomicU64::new(0);
        let path = self.path(hash);
        if path.exists() {
            return Ok(());
        }
        let tmp = self.dir.join(format!(
            ".{hash}.{}.tmp",
            TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        let io = |source| PersistError::Io {
            path: path.clone(),
            source,
        };
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(FILE_MODE)
            .open(&tmp)
            .map_err(io)?;
        file.write_all(bytes).map_err(io)?;
        fs::rename(&tmp, &path).map_err(io)
    }

    fn remove(&self, hash: &str) {
        if let Err(e) = fs::remove_file(self.path(hash)) {
            log::warn!("clipboard blob {hash} not removed: {e}");
        }
    }
}

/// Prepare `dir` and open the database in it; `None` keeps history in
/// memory only (tests, or a location that can't be written).
pub fn open(dir: Option<&Path>) -> Result<(Connection, Option<Blobs>), PersistError> {
    let Some(dir) = dir else {
        let connection = Connection::open_in_memory()?;
        migrate(&connection)?;
        return Ok((connection, None));
    };
    let io = |path: &Path| {
        let path = path.to_owned();
        move |source| PersistError::Io { path, source }
    };
    fs::create_dir_all(dir).map_err(io(dir))?;
    fs::set_permissions(dir, fs::Permissions::from_mode(DIR_MODE)).map_err(io(dir))?;
    let database = dir.join("history.sqlite");
    // Create the file owner-only before SQLite opens it; SQLite gives its
    // journal and WAL files the database file's permissions.
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(FILE_MODE)
        .open(&database)
        .map_err(io(&database))?;
    fs::set_permissions(&database, fs::Permissions::from_mode(FILE_MODE)).map_err(io(&database))?;
    let connection = Connection::open(&database)?;
    migrate(&connection)?;
    // Spooled files left by a crash belong to no clip: start empty.
    let spool = dir.join("spool");
    if spool.exists() {
        fs::remove_dir_all(&spool).map_err(io(&spool))?;
    }
    fs::create_dir_all(&spool).map_err(io(&spool))?;
    fs::set_permissions(&spool, fs::Permissions::from_mode(DIR_MODE)).map_err(io(&spool))?;
    Ok((
        connection,
        Some(Blobs {
            dir: dir.to_owned(),
            spool,
        }),
    ))
}

fn migrate(connection: &Connection) -> Result<(), PersistError> {
    connection.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA secure_delete = ON;",
    )?;
    let version: i64 = connection.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < SCHEMA_VERSION {
        connection.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS clips (
                 id INTEGER PRIMARY KEY,
                 hash BLOB NOT NULL UNIQUE,
                 source_app TEXT,
                 source_name TEXT,
                 first_copied INTEGER NOT NULL,
                 last_copied INTEGER NOT NULL,
                 copies INTEGER NOT NULL,
                 pinned_at INTEGER,
                 bytes INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS representations (
                 clip_id INTEGER NOT NULL REFERENCES clips(id) ON DELETE CASCADE,
                 position INTEGER NOT NULL,
                 uti TEXT NOT NULL,
                 text TEXT,
                 blob TEXT,
                 PRIMARY KEY (clip_id, position)
             ) WITHOUT ROWID;
             PRAGMA user_version = {SCHEMA_VERSION};"
        ))?;
    }
    Ok(())
}

/// Every stored clip, representations included.
pub fn load(connection: &Connection) -> Result<Vec<Row>, PersistError> {
    let mut reps: HashMap<u64, Vec<Rep>> = HashMap::new();
    let mut statement = connection.prepare(
        "SELECT clip_id, uti, text, blob FROM representations ORDER BY clip_id, position",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let data = match (
            row.get::<_, Option<String>>(2)?,
            row.get::<_, Option<String>>(3)?,
        ) {
            (Some(text), _) => RepData::Text(text),
            (None, Some(blob)) => RepData::Blob(blob),
            (None, None) => continue,
        };
        reps.entry(row.get(0)?).or_default().push(Rep {
            uti: row.get(1)?,
            data,
        });
    }
    let mut statement = connection.prepare(
        "SELECT id, hash, source_app, source_name, first_copied, last_copied, copies, pinned_at, bytes
         FROM clips",
    )?;
    let clips = statement
        .query_map([], |r| {
            let id: u64 = r.get(0)?;
            let hash: Vec<u8> = r.get(1)?;
            Ok(Row {
                id,
                hash: hash.try_into().unwrap_or([0; 32]),
                source_app: r.get(2)?,
                source_name: r.get(3)?,
                first_copied: r.get(4)?,
                last_copied: r.get(5)?,
                copies: r.get(6)?,
                pinned_at: r.get(7)?,
                bytes: r.get(8)?,
                reps: Vec::new(),
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(clips
        .into_iter()
        .map(|mut row| {
            row.reps = reps.remove(&row.id).unwrap_or_default();
            row
        })
        .collect())
}

/// The writer thread: applies ops in batches until the sender is dropped.
pub struct Writer {
    sender: Option<Sender<Op>>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    pub fn start(
        connection: Connection,
        blobs: Option<Blobs>,
        pending: Pending,
        doomed: Doomed,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("blazer-clipboard-writer".into())
            .spawn(move || run(&connection, blobs.as_ref(), &pending, &doomed, &receiver))
            .inspect_err(|e| log::error!("clipboard history will not be saved: {e}"))
            .ok();
        Self {
            sender: Some(sender),
            thread,
        }
    }

    pub fn send(&self, op: Op) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(op);
        }
    }

    /// Wait until every op sent so far is on disk.
    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        self.send(Op::Flush(done));
        let _ = wait.recv();
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        drop(self.sender.take()); // ends the loop once the queue is drained
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    connection: &Connection,
    blobs: Option<&Blobs>,
    pending: &Pending,
    doomed: &Doomed,
    receiver: &Receiver<Op>,
) {
    while let Ok(first) = receiver.recv() {
        let batch: Vec<Op> = std::iter::once(first).chain(receiver.try_iter()).collect();
        if let Err(e) = apply(connection, blobs, pending, doomed, batch) {
            log::error!("clipboard history not saved: {e}");
        }
    }
}

fn apply(
    connection: &Connection,
    blobs: Option<&Blobs>,
    pending: &Pending,
    doomed: &Doomed,
    batch: Vec<Op>,
) -> Result<(), PersistError> {
    // Blob files first: a row must never point at a missing file.
    for op in &batch {
        if let Op::Insert(row) = op {
            write_blobs(row, blobs, pending)?;
        }
    }
    let transaction = connection.unchecked_transaction()?;
    let mut replies = Vec::new();
    let mut orphans = Vec::new();
    for op in batch {
        match op {
            Op::Insert(row) => insert(&transaction, &row)?,
            Op::Touch {
                id,
                last_copied,
                copies,
                source_app,
                source_name,
            } => {
                transaction.execute(
                    "UPDATE clips SET last_copied = ?2, copies = ?3,
                         source_app = COALESCE(?4, source_app),
                         source_name = COALESCE(?5, source_name)
                     WHERE id = ?1",
                    params![id, last_copied, copies, source_app, source_name],
                )?;
            }
            Op::Pin { id, pinned_at } => {
                transaction.execute(
                    "UPDATE clips SET pinned_at = ?2 WHERE id = ?1",
                    params![id, pinned_at],
                )?;
            }
            Op::Delete { ids, blobs } => {
                let mut delete = transaction.prepare_cached("DELETE FROM clips WHERE id = ?1")?;
                for id in ids {
                    delete.execute([id])?;
                }
                orphans.extend(blobs);
            }
            Op::Flush(reply) => replies.push(reply),
        }
    }
    transaction.commit()?;
    if let Some(blobs) = blobs {
        // Under the lock, so a copy can't claim a file as it goes.
        let mut doomed = doomed.lock().unwrap_or_else(PoisonError::into_inner);
        for hash in &orphans {
            if doomed.remove(hash) {
                blobs.remove(hash);
            }
        }
    }
    for reply in replies {
        let _ = reply.send(());
    }
    Ok(())
}

fn write_blobs(row: &Row, blobs: Option<&Blobs>, pending: &Pending) -> Result<(), PersistError> {
    for rep in &row.reps {
        let RepData::Blob(hash) = &rep.data else {
            continue;
        };
        let bytes = pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(hash)
            .cloned();
        if let (Some(blobs), Some(bytes)) = (blobs, bytes) {
            blobs.write(hash, &bytes)?;
        }
        if blobs.is_some() {
            pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(hash);
        }
    }
    Ok(())
}

fn insert(connection: &Connection, row: &Row) -> Result<(), PersistError> {
    let exists = connection
        .query_row("SELECT 1 FROM clips WHERE id = ?1", [row.id], |_| Ok(()))
        .optional()?
        .is_some();
    if exists {
        return Ok(());
    }
    connection.execute(
        "INSERT INTO clips (id, hash, source_app, source_name, first_copied, last_copied, copies, pinned_at, bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            row.id,
            row.hash.as_slice(),
            row.source_app,
            row.source_name,
            row.first_copied,
            row.last_copied,
            row.copies,
            row.pinned_at,
            row.bytes
        ],
    )?;
    let mut statement = connection.prepare_cached(
        "INSERT INTO representations (clip_id, position, uti, text, blob) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (position, rep) in row.reps.iter().enumerate() {
        let (text, blob) = match &rep.data {
            RepData::Text(text) => (Some(text.as_str()), None),
            RepData::Blob(hash) => (None, Some(hash.as_str())),
        };
        statement.execute(params![row.id, position, rep.uti, text, blob])?;
    }
    Ok(())
}
