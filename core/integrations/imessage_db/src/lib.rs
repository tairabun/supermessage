//! The only reader of Apple's `chat.db` and the only crate that depends on `imessage-database`:
//! every query against Apple's tables lives here, and decoder types never leave this crate.

mod convert;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
pub mod model;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

use imessage_database::{
    error::table::TableError,
    tables::{chat_handle::ChatToHandle, messages::Message},
    util::dirs::expand_home,
};
use rusqlite::{Connection, ErrorCode, OpenFlags, OptionalExtension, Row, params};

use model::{
    Availability, Batch, ChatRow, DecodeErrorCode, DecodeFailure, DecodedAttachment, DecodedRow,
    Handle, Inventory, InventoryEntry, Membership, RowId,
};

/// Read-only, and never creates the file: Supermessage never writes Apple's database.
pub const OPEN_FLAGS: OpenFlags =
    OpenFlags::SQLITE_OPEN_READ_ONLY.union(OpenFlags::SQLITE_OPEN_NO_MUTEX);
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
/// `chat.style` of a group chat; a one-to-one chat is 45.
const GROUP_STYLE: i64 = 43;
/// `attachment.transfer_state` once the file is on disk.
const TRANSFER_FINISHED: i64 = 5;

const MESSAGE_REF: &str =
    "SELECT ROWID, CASE WHEN typeof(guid) = 'text' THEN guid END FROM message";
/// Every `message` column plus the derived columns the decoder requires.
const MESSAGE: &str = "SELECT m.ROWID AS rowid, m.*,
    (SELECT COUNT(*) FROM message_attachment_join a WHERE a.message_id = m.ROWID) AS num_attachments,
    0 AS num_replies
    FROM message m WHERE m.ROWID = ?1";

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DbError {
    #[error("permission denied")]
    PermissionDenied,
    #[error("not found")]
    NotFound,
    /// Still locked after the 5 s busy timeout.
    #[error("busy")]
    Busy,
    /// Any other failure, as a content-free code such as `sqlite.DatabaseCorrupt`.
    #[error("unreadable: {0}")]
    Unreadable(String),
}

impl From<io::Error> for DbError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::PermissionDenied => DbError::PermissionDenied,
            io::ErrorKind::NotFound => DbError::NotFound,
            kind => DbError::Unreadable(format!("io.{kind:?}")),
        }
    }
}

impl From<rusqlite::Error> for DbError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => DbError::Busy,
            Some(code) => DbError::Unreadable(format!("sqlite.{code:?}")),
            None => DbError::Unreadable("sqlite.other".into()),
        }
    }
}

impl From<TableError> for DbError {
    fn from(error: TableError) -> Self {
        match error {
            TableError::QueryError(error) => error.into(),
            TableError::CannotRead(error) => error.into(),
            TableError::CannotConnect(_) => DbError::Unreadable("sqlite.CannotOpen".into()),
        }
    }
}

/// Why one message row did not decode: a property of the row, or a failure of the whole read.
enum RowError {
    Decode(DecodeErrorCode),
    Db(DbError),
}

impl From<DecodeErrorCode> for RowError {
    fn from(code: DecodeErrorCode) -> Self {
        RowError::Decode(code)
    }
}

/// SQLite failures fail the read; a missing row or a value of the wrong type fails only the row.
impl From<rusqlite::Error> for RowError {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error_code() {
            Some(_) => RowError::Db(error.into()),
            None => RowError::Decode(DecodeErrorCode::MissingColumnValue),
        }
    }
}

impl From<TableError> for RowError {
    fn from(error: TableError) -> Self {
        match error {
            TableError::QueryError(error) => error.into(),
            error => RowError::Db(error.into()),
        }
    }
}

/// The inode of the file at `path`; a different inode means a different file.
pub fn inode(path: &Path) -> Result<u64, DbError> {
    Ok(fs::metadata(path)?.ino())
}

/// `true` when `path` is a regular file this process may open. Never reads its content.
pub fn readable(path: &Path) -> bool {
    File::open(path)
        .and_then(|file| file.metadata())
        .is_ok_and(|metadata| metadata.is_file())
}

/// A read-only connection to one `chat.db` file.
pub struct ChatDb {
    connection: Connection,
    inode: u64,
}

impl ChatDb {
    /// Opens `path` with [`OPEN_FLAGS`]. Opening the file first tells a permission error (no Full
    /// Disk Access) apart from SQLite's generic can't-open.
    pub fn open(path: &Path) -> Result<ChatDb, DbError> {
        let inode = inode(path)?;
        File::open(path)?;
        let connection = Connection::open_with_flags(path, OPEN_FLAGS)?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        Ok(ChatDb { connection, inode })
    }

    /// The inode of the file this connection opened.
    pub fn inode(&self) -> u64 {
        self.inode
    }

    /// Runs `f` in one read transaction, so every statement in it sees one snapshot. The first read
    /// takes that snapshot, so a file locked longer than the busy timeout fails after it once.
    pub fn read<T, E: From<DbError>>(
        &mut self,
        f: impl FnOnce(&Snapshot) -> Result<T, E>,
    ) -> Result<T, E> {
        let transaction = self.connection.transaction().map_err(DbError::from)?;
        transaction
            .query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()))
            .map_err(DbError::from)?;
        f(&Snapshot(&transaction))
    }
}

/// Which message rows to list.
#[derive(Clone, Copy, Debug)]
pub enum Select {
    /// `rowid > after`, ascending.
    After(RowId),
    /// `rowid < before`, descending.
    Before(RowId),
    /// `from <= rowid <= to`, ascending.
    Range(RowId, RowId),
}

/// A message row's number and its GUID, `None` when the GUID is not text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageRef {
    pub rowid: RowId,
    pub guid: Option<String>,
}

fn message_ref(row: &Row) -> rusqlite::Result<MessageRef> {
    Ok(MessageRef {
        rowid: row.get(0)?,
        guid: row.get(1)?,
    })
}

/// One read transaction on `chat.db`.
pub struct Snapshot<'a>(&'a Connection);

impl Snapshot<'_> {
    /// Every `table.column` name in the file, sorted.
    pub fn columns(&self) -> Result<Vec<String>, DbError> {
        let mut statement = self.0.prepare_cached(
            "SELECT t.name || '.' || c.name FROM sqlite_schema t JOIN pragma_table_info(t.name) c
             WHERE t.type = 'table' ORDER BY 1",
        )?;
        let columns = statement
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(columns)
    }

    /// The highest message row number the file has ever assigned (`sqlite_sequence`), 0 before the
    /// first.
    pub fn message_counter(&self) -> Result<RowId, DbError> {
        let counter = self
            .0
            .query_row(
                "SELECT seq FROM sqlite_sequence WHERE name = 'message'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(counter.unwrap_or(0))
    }

    /// The lowest and highest message row numbers present.
    pub fn bounds(&self) -> Result<Option<(RowId, RowId)>, DbError> {
        let (min, max) =
            self.0
                .query_row("SELECT MIN(ROWID), MAX(ROWID) FROM message", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
        Ok(Option::zip(min, max))
    }

    /// Up to `limit` message rows matching `select`, in its order.
    pub fn messages(&self, select: Select, limit: u32) -> Result<Vec<MessageRef>, DbError> {
        let (filter, a, b) = match select {
            Select::After(after) => ("ROWID > ?1 ORDER BY ROWID", after, 0),
            Select::Before(before) => ("ROWID < ?1 ORDER BY ROWID DESC", before, 0),
            Select::Range(from, to) => ("ROWID BETWEEN ?1 AND ?2 ORDER BY ROWID", from, to),
        };
        let mut statement = self
            .0
            .prepare_cached(&format!("{MESSAGE_REF} WHERE {filter} LIMIT ?3"))?;
        let refs = statement
            .query_map(params![a, b, limit], message_ref)?
            .collect::<Result<_, _>>()?;
        Ok(refs)
    }

    /// GUIDs of the newest `limit` messages Messages counts as unread: received, finished, not read,
    /// and neither a system message nor a group event. The same filter as Messages' own index.
    pub fn unread(&self, limit: u32) -> Result<Vec<String>, DbError> {
        let mut statement = self.0.prepare_cached(
            "SELECT guid FROM message WHERE is_read = 0 AND is_from_me = 0 AND item_type = 0
               AND is_finished = 1 AND is_system_message = 0 AND typeof(guid) = 'text'
             ORDER BY date DESC LIMIT ?1",
        )?;
        let guids = statement
            .query_map([limit], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(guids)
    }

    /// The listed rows that exist, ascending.
    pub fn rows(&self, rowids: &[RowId]) -> Result<Vec<MessageRef>, DbError> {
        let mut statement = self
            .0
            .prepare_cached(&format!("{MESSAGE_REF} WHERE ROWID = ?1"))?;
        let rowids: BTreeSet<_> = rowids.iter().collect();
        let refs = rowids
            .into_iter()
            .filter_map(|rowid| {
                statement
                    .query_row([rowid], message_ref)
                    .optional()
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        Ok(refs)
    }

    /// Decodes `refs` in order, with every chat the decoded rows belong to.
    pub fn batch(&self, refs: &[MessageRef]) -> Result<Batch, DbError> {
        let (rows, failures) = self.decode(refs)?;
        let guids = rows
            .iter()
            .flat_map(|row| match &row.membership {
                Membership::Chats(guids) | Membership::RecentlyDeleted(guids) => guids.as_slice(),
                Membership::Orphaned => &[],
            })
            .map(String::as_str)
            .collect();
        let chats = self.chats(Some(&guids))?;
        Ok(Batch {
            rows,
            failures,
            chats,
        })
    }

    /// Decodes `refs` in order and keeps each row's number, GUID, and hash.
    pub fn inventory(&self, refs: &[MessageRef]) -> Result<Inventory, DbError> {
        let (rows, failures) = self.decode(refs)?;
        let entries = rows
            .into_iter()
            .map(|row| InventoryEntry {
                rowid: row.rowid,
                guid: row.guid,
                hash: row.hash,
            })
            .collect();
        Ok(Inventory { entries, failures })
    }

    fn decode(
        &self,
        refs: &[MessageRef],
    ) -> Result<(Vec<DecodedRow>, Vec<DecodeFailure>), DbError> {
        let (mut rows, mut failures) = (Vec::new(), Vec::new());
        for MessageRef { rowid, guid } in refs {
            let decoded = self
                .0
                .prepare_cached(MESSAGE)
                .map_err(RowError::from)
                .and_then(|mut statement| Ok(Message::row(&mut statement, [rowid])?))
                .and_then(|message| convert::row(self, message));
            match decoded {
                Ok(row) => rows.push(row),
                Err(RowError::Decode(code)) => failures.push(DecodeFailure {
                    rowid: *rowid,
                    guid: guid.clone(),
                    code,
                }),
                Err(RowError::Db(error)) => return Err(error),
            }
        }
        Ok((rows, failures))
    }

    /// Every chat with its members, or only those whose GUID is in `guids`, ordered by GUID.
    pub fn chats(&self, guids: Option<&BTreeSet<&str>>) -> Result<Vec<ChatRow>, DbError> {
        let lookup = ChatToHandle::get_chat_lookup_map(self.0)?;
        let mut statement = self.0.prepare_cached(
            "SELECT ROWID, guid, service_name, chat_identifier, display_name, style
             FROM chat ORDER BY guid",
        )?;
        let chats = statement
            .query_map([], |row| {
                let chat = ChatRow {
                    guid: row.get(1)?,
                    service: convert::service(row.get::<_, Option<String>>(2)?.as_deref()),
                    identifier: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    display_name: row
                        .get::<_, Option<String>>(4)?
                        .filter(|name| !name.is_empty()),
                    is_group: row.get::<_, Option<i64>>(5)? == Some(GROUP_STYLE),
                    members: Vec::new(),
                    lookup_group: None,
                    hash: [0; 32],
                };
                Ok((row.get::<_, i64>(0)?, chat))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let guid_by_rowid: HashMap<i64, &str> = chats
            .iter()
            .map(|(rowid, chat)| (*rowid, chat.guid.as_str()))
            .collect();
        chats
            .iter()
            .filter(|(_, chat)| guids.is_none_or(|guids| guids.contains(chat.guid.as_str())))
            .map(|(rowid, chat)| {
                let mut chat = ChatRow {
                    members: self.members(*rowid)?,
                    // Apple links chats by shared `chat_lookup.identifier`; the crate resolves each
                    // linked chat to one canonical chat, whose GUID names the group.
                    lookup_group: i32::try_from(*rowid)
                        .ok()
                        .and_then(|rowid| lookup.get(&rowid))
                        .and_then(|canonical| guid_by_rowid.get(&i64::from(*canonical)))
                        .map(|guid| guid.to_string()),
                    ..chat.clone()
                };
                chat.hash = convert::chat_hash(&chat);
                Ok(chat)
            })
            .collect()
    }

    /// `true` when `chat.db` lists an attachment at `path` (absolute or `~`-relative) whose
    /// transfer has not finished.
    pub fn attachment_pending(&self, path: &Path) -> Result<bool, DbError> {
        let home_relative = std::env::home_dir()
            .and_then(|home| Some(format!("~/{}", path.strip_prefix(home).ok()?.display())));
        Ok(self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM attachment WHERE filename IN (?1, ?2) AND transfer_state != ?3)",
            params![path.to_string_lossy(), home_relative, TRANSFER_FINISHED],
            |row| row.get(0),
        )?)
    }

    fn members(&self, chat: i64) -> rusqlite::Result<Vec<Handle>> {
        let mut statement = self.0.prepare_cached(
            "SELECT h.id, h.service FROM chat_handle_join j JOIN handle h ON h.ROWID = j.handle_id
             WHERE j.chat_id = ?1 ORDER BY h.id, h.service",
        )?;
        statement.query_map([chat], handle)?.collect()
    }

    fn handle(&self, rowid: i64) -> rusqlite::Result<Handle> {
        self.0
            .prepare_cached("SELECT id, service FROM handle WHERE ROWID = ?1")?
            .query_row([rowid], handle)
    }

    /// Chat GUIDs from `chat_message_join`, else from `chat_recoverable_message_join`.
    fn membership(&self, rowid: RowId) -> rusqlite::Result<Membership> {
        let chats = |join: &str| -> rusqlite::Result<Vec<String>> {
            self.0
                .prepare_cached(&format!(
                    "SELECT c.guid FROM {join} j JOIN chat c ON c.ROWID = j.chat_id
                     WHERE j.message_id = ?1 ORDER BY c.guid"
                ))?
                .query_map([rowid], |row| row.get(0))?
                .collect()
        };
        let visible = chats("chat_message_join")?;
        if !visible.is_empty() {
            return Ok(Membership::Chats(visible));
        }
        let deleted = chats("chat_recoverable_message_join")?;
        Ok(match deleted.is_empty() {
            true => Membership::Orphaned,
            false => Membership::RecentlyDeleted(deleted),
        })
    }

    /// Whether the message's `column` holds a value; for telling an absent input from one the
    /// decoder could not parse.
    fn has_value(&self, rowid: RowId, column: &'static str) -> rusqlite::Result<bool> {
        self.0
            .prepare_cached(&format!(
                "SELECT {column} IS NOT NULL FROM message WHERE ROWID = ?1"
            ))?
            .query_row([rowid], |row| row.get(0))
    }

    /// The message's attachments in insertion order; [`convert`] assigns each its `part`.
    fn attachments(&self, rowid: RowId) -> rusqlite::Result<Vec<DecodedAttachment>> {
        let mut statement = self.0.prepare_cached(
            "SELECT a.guid, a.transfer_name, a.mime_type, a.uti, a.total_bytes, a.filename,
                    a.transfer_state
             FROM message_attachment_join j JOIN attachment a ON a.ROWID = j.attachment_id
             WHERE j.message_id = ?1 ORDER BY a.ROWID",
        )?;
        statement
            .query_map([rowid], |row| {
                let path = row
                    .get::<_, Option<String>>(5)?
                    .map(|name| PathBuf::from(expand_home(&name).as_ref()));
                let transfer_state: Option<i64> = row.get(6)?;
                Ok(DecodedAttachment {
                    guid: row.get(0)?,
                    part: 0,
                    name: row.get(1)?,
                    mime_type: row.get(2)?,
                    uti: row.get(3)?,
                    total_bytes: row
                        .get::<_, Option<i64>>(4)?
                        .and_then(|bytes| u64::try_from(bytes).ok()),
                    availability: match &path {
                        Some(path) if readable(path) => Availability::Available,
                        Some(_)
                            if transfer_state.is_some_and(|state| state != TRANSFER_FINISHED) =>
                        {
                            Availability::NotDownloaded
                        }
                        _ => Availability::Missing,
                    },
                    path,
                })
            })?
            .collect()
    }
}

fn handle(row: &Row) -> rusqlite::Result<Handle> {
    Ok(Handle {
        address: row.get(0)?,
        service: convert::service(row.get::<_, Option<String>>(1)?.as_deref()),
    })
}
