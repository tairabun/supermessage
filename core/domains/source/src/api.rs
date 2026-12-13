use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Serialize;
use sm_imessage_db::{
    MessageRef, Select, Snapshot,
    model::{Availability, Batch, ChatRow, Inventory, RowId},
};
use sm_infra::Worker;

use crate::{
    domain,
    service::{
        self, Inner, RANGE_LIMIT, READ_LIMIT, UNREAD_LIMIT, check_anchors, check_limit, check_rows,
    },
};

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub enum SourceStatus {
    Ready,
    /// Opening fails with a permission error.
    NeedsFullDiskAccess,
    /// No `chat.db`.
    MessagesNotSetUp,
    /// A required column is absent.
    UnsupportedSchema {
        missing_columns: Vec<String>,
    },
    /// Any other open or read failure; a content-free code.
    Unreadable {
        code: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    /// `source.unavailable`; retryable when the status changes.
    #[error("unavailable")]
    Unavailable(SourceStatus),
    /// `source.busy`; `SQLITE_BUSY` after 5 s; retryable.
    #[error("busy")]
    Busy,
    /// `source.replaced`; the anchors fail `continuity`; the caller re-imports.
    #[error("replaced")]
    Replaced,
    /// `source.invalid_argument`; a limit, row list, or anchor list outside its range; not retryable.
    #[error("invalid argument")]
    InvalidArgument,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub rowid: RowId,
    pub guid: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Continuity {
    Same,
    Replaced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub min_rowid: RowId,
    pub max_rowid: RowId,
}

/// Hex SHA-256 of the sorted `table.column` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaFingerprint(pub String);

/// Every `chat.db` message row with `from <= rowid <= covered_to` is in `rows`/`entries` or in
/// `failures`.
#[derive(Clone, Debug, PartialEq)]
pub struct RangeRead<T> {
    pub items: T,
    pub covered_to: RowId,
    pub done: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SourceEvent {
    StatusChanged(SourceStatus),
    Changed,
}

/// The only reader of `chat.db`. Clones share one connection, poller, and event bus; the poller and
/// file watcher stop when the last clone is dropped.
#[derive(Clone)]
pub struct Source {
    inner: Arc<Inner>,
    _poller: Arc<Worker<()>>,
}

impl Source {
    /// Records `path` and starts the status poller; no I/O on the caller's thread.
    pub fn open(path: PathBuf) -> Source {
        let inner = Arc::new(Inner::new(path));
        Source {
            _poller: Arc::new(service::spawn(inner.clone())),
            inner,
        }
    }

    pub fn status(&self) -> SourceStatus {
        self.inner.status()
    }

    pub fn schema_fingerprint(&self) -> Result<SchemaFingerprint, SourceError> {
        self.inner
            .read(|snapshot| Ok(domain::fingerprint(&snapshot.columns()?)))
    }

    pub fn continuity(&self, anchors: &[Anchor]) -> Result<Continuity, SourceError> {
        check_anchors(anchors)?;
        self.inner.read(|snapshot| continuity(snapshot, anchors))
    }

    pub fn bounds(&self) -> Result<Option<Bounds>, SourceError> {
        self.inner.read(|snapshot| {
            Ok(snapshot.bounds()?.map(|(min_rowid, max_rowid)| Bounds {
                min_rowid,
                max_rowid,
            }))
        })
    }

    pub fn read_new(
        &self,
        anchors: &[Anchor],
        after: RowId,
        limit: u32,
    ) -> Result<RangeRead<Batch>, SourceError> {
        check_limit(limit, READ_LIMIT)?;
        self.anchored(anchors, |snapshot| {
            let (refs, covered_to, done) = forward(snapshot, after, limit)?;
            Ok(RangeRead {
                items: snapshot.batch(&refs)?,
                covered_to,
                done,
            })
        })
    }

    pub fn read_history(
        &self,
        anchors: &[Anchor],
        before: RowId,
        limit: u32,
    ) -> Result<RangeRead<Batch>, SourceError> {
        check_limit(limit, READ_LIMIT)?;
        self.anchored(anchors, |snapshot| {
            let refs = snapshot.messages(Select::Before(before), limit)?;
            let covered_to = refs.last().map_or(before, |last| last.rowid);
            Ok(RangeRead {
                items: snapshot.batch(&refs)?,
                done: snapshot.messages(Select::Before(covered_to), 1)?.is_empty(),
                covered_to,
            })
        })
    }

    pub fn read_range(
        &self,
        anchors: &[Anchor],
        from: RowId,
        to: RowId,
        limit: u32,
    ) -> Result<RangeRead<Batch>, SourceError> {
        check_limit(limit, RANGE_LIMIT)?;
        self.anchored(anchors, |snapshot| {
            let refs = snapshot.messages(Select::Range(from, to), limit)?;
            // A short read covered the whole range.
            let covered_to = match refs.last() {
                Some(last) if refs.len() == limit as usize => last.rowid,
                _ => to,
            };
            Ok(RangeRead {
                items: snapshot.batch(&refs)?,
                covered_to,
                done: covered_to == to,
            })
        })
    }

    pub fn read_rows(&self, anchors: &[Anchor], rowids: &[RowId]) -> Result<Batch, SourceError> {
        check_rows(rowids)?;
        self.anchored(anchors, |snapshot| {
            Ok(snapshot.batch(&snapshot.rows(rowids)?)?)
        })
    }

    pub fn inventory(
        &self,
        anchors: &[Anchor],
        from: RowId,
        limit: u32,
    ) -> Result<RangeRead<Inventory>, SourceError> {
        check_limit(limit, RANGE_LIMIT)?;
        self.anchored(anchors, |snapshot| {
            let (refs, covered_to, done) = forward(snapshot, from.saturating_sub(1), limit)?;
            Ok(RangeRead {
                items: snapshot.inventory(&refs)?,
                covered_to,
                done,
            })
        })
    }

    pub fn chats(&self, anchors: &[Anchor]) -> Result<Vec<ChatRow>, SourceError> {
        self.anchored(anchors, |snapshot| Ok(snapshot.chats(None)?))
    }

    /// GUIDs of the newest unread received messages, at most 1000.
    pub fn unread(&self, anchors: &[Anchor]) -> Result<Vec<String>, SourceError> {
        self.anchored(anchors, |snapshot| Ok(snapshot.unread(UNREAD_LIMIT)?))
    }

    pub fn attachment_availability(&self, path: &Path) -> Availability {
        if sm_imessage_db::readable(path) {
            return Availability::Available;
        }
        match self
            .inner
            .read(|snapshot| Ok(snapshot.attachment_pending(path)?))
        {
            Ok(true) => Availability::NotDownloaded,
            _ => Availability::Missing,
        }
    }

    pub fn events(&self) -> crossbeam_channel::Receiver<SourceEvent> {
        self.inner.bus.subscribe()
    }

    /// One read transaction that first fails with `Replaced` unless `anchors` are `Same`.
    fn anchored<T>(
        &self,
        anchors: &[Anchor],
        f: impl FnOnce(&Snapshot) -> Result<T, SourceError>,
    ) -> Result<T, SourceError> {
        check_anchors(anchors)?;
        self.inner
            .read(|snapshot| match continuity(snapshot, anchors)? {
                Continuity::Same => f(snapshot),
                Continuity::Replaced => Err(SourceError::Replaced),
            })
    }
}

fn continuity(snapshot: &Snapshot, anchors: &[Anchor]) -> Result<Continuity, SourceError> {
    let rowids: Vec<RowId> = anchors.iter().map(|anchor| anchor.rowid).collect();
    let found = snapshot.rows(&rowids)?;
    Ok(domain::continuity(
        anchors,
        snapshot.message_counter()?,
        &found,
    ))
}

/// Up to `limit` rows above `after`, ascending; `covered_to` is the last one read, and `done` when
/// no row is above it.
fn forward(
    snapshot: &Snapshot,
    after: RowId,
    limit: u32,
) -> Result<(Vec<MessageRef>, RowId, bool), SourceError> {
    let refs = snapshot.messages(Select::After(after), limit)?;
    let covered_to = refs.last().map_or(after, |last| last.rowid);
    let done = snapshot.messages(Select::After(covered_to), 1)?.is_empty();
    Ok((refs, covered_to, done))
}
