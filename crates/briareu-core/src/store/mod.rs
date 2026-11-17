//! SQLite event log: schema, migrations, the single writer thread and read queries (spec 3 and
//! 4.1-4.2).
//!
//! [`Store::open`] owns the data directory (exclusive lock), migrates the database and starts the
//! writer. Producers send [`WriteMsg`]s through [`Store::sender`]; readers call [`Store::reader`]
//! and the plain functions in [`read`]; subscribers get one [`CommittedBatch`] per commit from
//! [`Store::subscribe`].

pub(crate) mod read;
pub(crate) mod rows;
#[cfg(test)]
mod tests;
pub(crate) mod writer;

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};
use rusqlite_migration::{M, Migrations};
use tokio::sync::{broadcast, mpsc, oneshot};

use self::rows::{
    ApplyRow, CheckRow, InboxRow, NoticeRow, OrchestrationRow, PlanVersionRow, QuestionRow,
    SummaryRow, TaskRow, WorkerRow,
};
use self::writer::{WriteMsg, WriterConfig};
use crate::log::LogEntry;

const DB_FILE: &str = "briareu.sqlite3";
const LOCK_FILE: &str = "briareu.lock";

/// The migration list, oldest first. `PRAGMA user_version` is the number applied.
const MIGRATIONS: &[M<'static>] = &[
    M::up(include_str!("migrations/0001_initial.sql")),
    // Rebuilds `tasks`, `workers` and `events`, which needs foreign keys off: they are switched
    // on after migrating (see `prepare_database`). The check proves the copy kept every link.
    M::up(include_str!("migrations/0002_leader.sql")).foreign_key_check(),
    // The leader's suggested answer to a question for the user.
    M::up(include_str!("migrations/0003_question_suggestion.sql")),
    // Applies of accepted work to the user's folder, the notices that stay in Needs you, and
    // the git-remotes opt-in. Nothing is rebuilt, and there is no down migration: the backup
    // taken before it (`.bak-v3`) is the way back.
    M::up(include_str!("migrations/0004_apply.sql")),
    // Rebuilds `notices` (SQLite cannot alter a CHECK) for the repository check's two kinds. No
    // down migration: the backup taken before it (`.bak-v4`) is the way back.
    M::up(include_str!("migrations/0005_repository_notices.sql")).foreign_key_check(),
    // The commit each worker's result ended on and whether it left uncommitted files, so a
    // worker's diff survives its worktree. Two added columns, no down migration: the backup
    // taken before it (`.bak-v5`) is the way back.
    M::up(include_str!("migrations/0006_worker_result.sql")),
    // The notes of the first commits Briareu made at the user's request, claimed by the first
    // orchestration created on the folder afterwards. One new table, no down migration: the
    // backup taken before it (`.bak-v6`) is the way back.
    M::up(include_str!("migrations/0007_first_commits.sql")),
    // How much of the user's own CLI configuration each orchestration's agents load, what a
    // worker reported loading, and the defaults for new orchestrations. Added columns and one
    // new table, no down migration: the backup taken before it (`.bak-v7`) is the way back.
    M::up(include_str!("migrations/0008_agent_configuration.sql")),
];

/// Tuning knobs of the store. The defaults are the ones of spec 4.1 and 4.2; tests shrink them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoreConfig {
    /// How long a batch collects messages, measured from its first message.
    pub(crate) batch_window: Duration,
    /// Most messages in one batch (one transaction, one broadcast).
    pub(crate) batch_cap: usize,
    /// Capacity of the bounded channel producers send into.
    pub(crate) channel_capacity: usize,
    /// Capacity of the broadcast channel, in batches.
    pub(crate) broadcast_capacity: usize,
}

impl Default for StoreConfig {
    fn default() -> Self {
        Self {
            batch_window: Duration::from_millis(16),
            batch_cap: 4000,
            channel_capacity: 8192,
            broadcast_capacity: 1024,
        }
    }
}

/// Why [`Store::open`] failed.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// Another process (or another store in this one) owns the data directory.
    #[error("another Briareu instance is using this data directory (lock file {})", .lock_path.display())]
    AlreadyRunning { lock_path: PathBuf },
    /// The database was written by a newer build.
    #[error(
        "the database schema is version {found} but this build supports up to {supported}; update Briareu"
    )]
    SchemaTooNew { found: u32, supported: u32 },
    /// A file or thread operation failed.
    #[error("{context}: {source}")]
    Io {
        context: &'static str,
        #[source]
        source: io::Error,
    },
    /// SQLite failed.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A migration failed to apply.
    #[error("migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),
}

fn io_error(context: &'static str) -> impl FnOnce(io::Error) -> OpenError {
    move |source| OpenError::Io { context, source }
}

/// What one commit changed: the new log entries and the re-read rows (spec 4.2).
#[derive(Debug, Clone)]
pub(crate) struct CommittedBatch {
    /// Id of the newest log entry after this commit.
    pub(crate) cursor: u64,
    pub(crate) entries: Vec<LogEntry>,
    pub(crate) workers: Vec<WorkerRow>,
    pub(crate) orchestrations: Vec<OrchestrationRow>,
    // The rows of the leader tables (phase 2a) the commit changed.
    pub(crate) tasks: Vec<TaskRow>,
    pub(crate) plans: Vec<PlanVersionRow>,
    pub(crate) questions: Vec<QuestionRow>,
    pub(crate) inbox: Vec<InboxRow>,
    pub(crate) checks: Vec<CheckRow>,
    pub(crate) summaries: Vec<SummaryRow>,
    // The rows of the apply feature the commit changed.
    pub(crate) applies: Vec<ApplyRow>,
    pub(crate) notices: Vec<NoticeRow>,
}

impl CommittedBatch {
    /// Nothing was written (every message of the batch was refused).
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
            && self.workers.is_empty()
            && self.orchestrations.is_empty()
            && self.tasks.is_empty()
            && self.plans.is_empty()
            && self.questions.is_empty()
            && self.inbox.is_empty()
            && self.checks.is_empty()
            && self.summaries.is_empty()
            && self.applies.is_empty()
            && self.notices.is_empty()
    }
}

/// Unix milliseconds now.
pub(crate) fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// An open data directory: its lock, its database and the writer thread.
///
/// Dropping the store (or calling [`Store::shutdown`]) writes what is still queued, joins the
/// writer and releases the lock.
#[derive(Debug)]
pub(crate) struct Store {
    tx: mpsc::Sender<WriteMsg>,
    events: broadcast::Sender<Arc<CommittedBatch>>,
    db_path: PathBuf,
    stop: Arc<AtomicBool>,
    writer: Option<JoinHandle<()>>,
    // Declared last: fields drop in order, so the lock is released after the writer is joined.
    _lock: File,
}

impl Store {
    /// Creates the data directory if needed, locks it, migrates the database and starts the
    /// writer thread.
    pub(crate) fn open(data_dir: &Path, config: StoreConfig) -> Result<Self, OpenError> {
        Self::open_with(data_dir, config, MIGRATIONS)
    }

    /// [`Store::open`] with an explicit migration list, so tests can simulate an older schema.
    fn open_with(
        data_dir: &Path,
        config: StoreConfig,
        migrations: &[M<'_>],
    ) -> Result<Self, OpenError> {
        create_data_dir(data_dir)?;

        let lock_path = data_dir.join(LOCK_FILE);
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(io_error("opening the lock file"))?;
        acquire_lock(&lock, lock_path)?;

        let db_path = data_dir.join(DB_FILE);
        let conn = prepare_database(&db_path, migrations)?;

        let (tx, rx) = mpsc::channel(config.channel_capacity);
        let (events, _) = broadcast::channel(config.broadcast_capacity);
        let stop = Arc::new(AtomicBool::new(false));
        let writer = writer::spawn(
            conn,
            rx,
            events.clone(),
            WriterConfig {
                batch_window: config.batch_window,
                batch_cap: config.batch_cap,
            },
            Arc::clone(&stop),
        )
        .map_err(io_error("starting the writer thread"))?;

        Ok(Self {
            tx,
            events,
            db_path,
            stop,
            writer: Some(writer),
            _lock: lock,
        })
    }

    /// A handle for sending messages to the writer. Use `send().await` (backpressure) in async
    /// code and `blocking_send` in sync code.
    pub(crate) fn sender(&self) -> mpsc::Sender<WriteMsg> {
        self.tx.clone()
    }

    /// A new receiver for the batches committed from now on. A receiver that falls more than the
    /// broadcast capacity behind gets `Lagged` and must catch up from the database.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Arc<CommittedBatch>> {
        self.events.subscribe()
    }

    /// Opens a new read-only connection with the reader pragmas (spec 3.5). Cheap enough to
    /// open per request; a pool can replace this without changing callers.
    pub(crate) fn reader(&self) -> rusqlite::Result<Connection> {
        open_reader(&self.db_path)
    }

    /// Path of the database file.
    pub(crate) fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Writes what is queued, stops the writer and releases the data directory. Blocks until the
    /// writer thread ended, so call it from `spawn_blocking` in async code.
    pub(crate) fn shutdown(self) {
        drop(self);
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // Wakes the writer if it is waiting on an empty channel. When the channel is full the
        // writer is busy and sees the stop flag after its current batch.
        let (ack, _) = oneshot::channel();
        let _ = self.tx.try_send(WriteMsg::Shutdown { ack });
        if let Some(writer) = self.writer.take()
            && writer.join().is_err()
        {
            tracing::error!("the writer thread panicked");
        }
    }
}

/// How long [`acquire_lock`] keeps trying before it reports `AlreadyRunning`.
const LOCK_PATIENCE: Duration = Duration::from_millis(250);

/// Takes the exclusive lock, trying again for a short while when somebody holds it.
///
/// A lock is released when the last descriptor of its open file is closed, and a process that
/// spawns children (the orchestrator spawns agents and git all the time, from many threads)
/// leaves a duplicate of every open descriptor in each child between `fork` and `exec`. A store
/// that was just dropped in this process can therefore keep its lock for a few milliseconds.
/// Waiting briefly turns that into a success; a real second instance still fails.
fn acquire_lock(lock: &File, lock_path: PathBuf) -> Result<(), OpenError> {
    let deadline = Instant::now() + LOCK_PATIENCE;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(OpenError::AlreadyRunning { lock_path });
            }
            Err(fs::TryLockError::Error(source)) => {
                return Err(OpenError::Io {
                    context: "locking the data directory",
                    source,
                });
            }
        }
    }
}

fn create_data_dir(path: &Path) -> Result<(), OpenError> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        // The database holds everything workers printed.
        builder.mode(0o700);
    }
    builder
        .create(path)
        .map_err(io_error("creating the data directory"))
}

/// Opens the database, refuses a too-new schema, backs up and migrates an older one and sets
/// the writer pragmas. Runs before the writer starts.
fn prepare_database(db_path: &Path, migrations: &[M<'_>]) -> Result<Connection, OpenError> {
    let supported = u32::try_from(migrations.len()).unwrap_or(u32::MAX);
    let mut conn = Connection::open(db_path)?;
    let found: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if found > supported {
        return Err(OpenError::SchemaTooNew { found, supported });
    }
    if found > 0 && found < supported {
        backup_before_migrating(&conn, db_path, found)?;
    }
    // Table rebuilds (migration 0002) drop and rename tables other tables point to, which the
    // SQLite procedure only allows with foreign keys off. The bundled SQLite switches them on by
    // default, so they are switched off explicitly here and on again below; a migration that
    // wants proof asks for `foreign_key_check`.
    conn.pragma_update(None, "foreign_keys", "OFF")?;
    Migrations::from_slice(migrations).to_latest(&mut conn)?;

    let mode: String =
        conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(OpenError::Io {
            context: "enabling WAL mode",
            source: io::Error::other(format!("SQLite kept journal_mode = {mode}")),
        });
    }
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

/// Copies the database to `<db>.bak-v<old>` with SQLite's online backup.
fn backup_before_migrating(conn: &Connection, db_path: &Path, old: u32) -> Result<(), OpenError> {
    let mut target = db_path.as_os_str().to_owned();
    target.push(format!(".bak-v{old}"));
    let target = PathBuf::from(target);
    let mut partial = target.clone().into_os_string();
    partial.push(".partial");
    let partial = PathBuf::from(partial);

    // A leftover from an interrupted earlier attempt.
    let _ = fs::remove_file(&partial);
    {
        let mut dest = Connection::open(&partial)?;
        let backup = Backup::new(conn, &mut dest)?;
        backup.run_to_completion(256, Duration::ZERO, None)?;
    }
    fs::rename(&partial, &target).map_err(io_error("finishing the pre-migration backup"))
}

/// A read-only connection with the reader pragmas (spec 3.5).
pub(crate) fn open_reader(db_path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "query_only", "ON")?;
    Ok(conn)
}
