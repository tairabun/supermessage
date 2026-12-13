//! The connection and status reporting shared by every call, the status poller, the file watcher,
//! and the batch limits.

use std::{
    fs,
    ops::RangeInclusive,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use sm_imessage_db::{ChatDb, DbError, Snapshot, model::RowId};
use sm_infra::{Bus, Worker, spawn_worker};

use crate::{Anchor, SourceError, SourceEvent, SourceStatus, domain};

pub(crate) const READ_LIMIT: RangeInclusive<u32> = 1..=1000;
pub(crate) const RANGE_LIMIT: RangeInclusive<u32> = 1..=5000;
pub(crate) const UNREAD_LIMIT: u32 = 1000;
const MAX_ROWS: usize = 1000;
/// The newest committed row plus up to 15 sampled older rows.
const MAX_ANCHORS: usize = 16;
const POLL: Duration = Duration::from_secs(2);
const WATCH: Duration = Duration::from_millis(250);

/// An argument outside its range is the caller's bug: an error, never a shorter read.
fn check(valid: bool) -> Result<(), SourceError> {
    valid.then_some(()).ok_or(SourceError::InvalidArgument)
}

pub(crate) fn check_limit(limit: u32, range: RangeInclusive<u32>) -> Result<(), SourceError> {
    check(range.contains(&limit))
}

pub(crate) fn check_rows(rowids: &[RowId]) -> Result<(), SourceError> {
    check(rowids.len() <= MAX_ROWS)
}

pub(crate) fn check_anchors(anchors: &[Anchor]) -> Result<(), SourceError> {
    check(anchors.len() <= MAX_ANCHORS)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl From<DbError> for SourceError {
    fn from(error: DbError) -> Self {
        let status = match error {
            DbError::Busy => return SourceError::Busy,
            DbError::PermissionDenied => SourceStatus::NeedsFullDiskAccess,
            DbError::NotFound => SourceStatus::MessagesNotSetUp,
            DbError::Unreadable(code) => SourceStatus::Unreadable { code },
        };
        SourceError::Unavailable(status)
    }
}

pub(crate) struct Inner {
    path: PathBuf,
    db: Mutex<Option<ChatDb>>,
    reported: Mutex<Option<SourceStatus>>,
    pub(crate) bus: Bus<SourceEvent>,
}

impl Inner {
    pub(crate) fn new(path: PathBuf) -> Inner {
        Inner {
            path,
            db: Mutex::new(None),
            reported: Mutex::new(None),
            bus: Bus::new(),
        }
    }

    /// Runs `f` in one read transaction after checking the required columns, on a connection
    /// reopened whenever `chat.db`'s inode changed. Reports the status the call observed.
    pub(crate) fn read<T>(
        &self,
        f: impl FnOnce(&Snapshot) -> Result<T, SourceError>,
    ) -> Result<T, SourceError> {
        let mut db = lock(&self.db);
        let result = (|| {
            let inode = sm_imessage_db::inode(&self.path)?;
            if db.as_ref().is_none_or(|db| db.inode() != inode) {
                *db = Some(ChatDb::open(&self.path)?);
            }
            let db = db.as_mut().expect("opened above");
            db.read(|snapshot| {
                let missing_columns = domain::missing_columns(&snapshot.columns()?);
                if !missing_columns.is_empty() {
                    return Err(SourceError::Unavailable(SourceStatus::UnsupportedSchema {
                        missing_columns,
                    }));
                }
                f(snapshot)
            })
        })();
        match &result {
            Err(SourceError::Busy | SourceError::InvalidArgument) => {}
            Err(SourceError::Unavailable(status)) => {
                *db = None;
                self.report(status.clone());
            }
            Ok(_) | Err(SourceError::Replaced) => self.report(SourceStatus::Ready),
        }
        result
    }

    pub(crate) fn status(&self) -> SourceStatus {
        match self.read(|_| Ok(())) {
            Err(SourceError::Unavailable(status)) => status,
            // Locked for a moment is still readable.
            Ok(())
            | Err(SourceError::Busy | SourceError::Replaced | SourceError::InvalidArgument) => {
                SourceStatus::Ready
            }
        }
    }

    /// Emits `StatusChanged` when `status` differs from the last one reported.
    fn report(&self, status: SourceStatus) {
        let mut reported = lock(&self.reported);
        if reported.as_ref() != Some(&status) {
            *reported = Some(status.clone());
            self.bus.emit(SourceEvent::StatusChanged(status));
        }
    }

    fn ready(&self) -> bool {
        lock(&self.reported).as_ref() == Some(&SourceStatus::Ready)
    }
}

/// What a write to `path` changes: its inode, length, and modification time; `None` while missing.
fn stamp(path: &Path) -> Option<(u64, u64, SystemTime)> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.ino(), metadata.len(), metadata.modified().ok()?))
}

/// The status poller and file watcher, on one thread: re-checks the status every 2 s while it is
/// not `Ready`, and stats `chat.db` and `chat.db-wal` every 250 ms, re-checking the status and
/// emitting `Changed` when either changed. It polls because FSEvents reports a write only when the
/// writer closes the file, and Messages keeps `chat.db` open.
pub(crate) fn spawn(inner: Arc<Inner>) -> Worker<()> {
    spawn_worker("sm-source", move |stop: Receiver<()>, token| {
        let mut wal = inner.path.clone().into_os_string();
        wal.push("-wal");
        let files = [inner.path.clone(), wal.into()];
        let stamps = || files.each_ref().map(|path| stamp(path));
        let mut seen = stamps();
        let mut next_poll = Instant::now();
        while !token.is_stopped() {
            if Instant::now() >= next_poll {
                if !inner.ready() {
                    inner.status();
                }
                next_poll = Instant::now() + POLL;
            }
            // Nothing is ever sent; this ends when `Worker::stop` disconnects the channel.
            if stop.recv_timeout(WATCH) != Err(RecvTimeoutError::Timeout) {
                break;
            }
            let now = stamps();
            if now != seen {
                seen = now;
                // A change can also be a deleted or replaced file; the read reports a new status.
                inner.status();
                inner.bus.emit(SourceEvent::Changed);
            }
        }
    })
}
