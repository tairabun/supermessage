//! The only SQL against `thumbnail`.

use std::collections::HashMap;

use rusqlite::{OptionalExtension, Transaction, params};
use sm_ids::UnixMs;
use sm_infra::InfraError;

use crate::ThumbSize;

type Result<T> = std::result::Result<T, InfraError>;

pub fn file_name(tx: &Transaction, guid: &str, size: ThumbSize) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT file_name FROM thumbnail WHERE attachment_guid = ?1 AND size = ?2",
            params![guid, size.name()],
            |row| row.get(0),
        )
        .optional()?)
}

pub fn insert(
    tx: &Transaction,
    guid: &str,
    size: ThumbSize,
    file_name: &str,
    bytes: i64,
    now: UnixMs,
) -> Result<()> {
    tx.execute(
        "INSERT INTO thumbnail (attachment_guid, size, file_name, bytes, created_at, last_used_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        params![guid, size.name(), file_name, bytes, now],
    )?;
    Ok(())
}

/// Deletes least-recently-used rows until the total `bytes` is at most `cap`; returns their file
/// names.
pub fn evict(tx: &Transaction, cap: i64) -> Result<Vec<String>> {
    let total: i64 = tx.query_row("SELECT coalesce(sum(bytes), 0) FROM thumbnail", [], |row| {
        row.get(0)
    })?;
    let mut excess = total - cap;
    let mut evicted = Vec::new();
    let mut statement =
        tx.prepare("SELECT file_name, bytes FROM thumbnail ORDER BY last_used_at, file_name")?;
    let mut rows = statement.query([])?;
    while excess > 0
        && let Some(row) = rows.next()?
    {
        evicted.push(row.get::<_, String>(0)?);
        excess -= row.get::<_, i64>(1)?;
    }
    drop(rows);
    let mut delete = tx.prepare("DELETE FROM thumbnail WHERE file_name = ?1")?;
    for name in &evicted {
        delete.execute([name])?;
    }
    Ok(evicted)
}

/// Moves each thumbnail's `last_used_at` forward to its buffered use.
pub fn touch(tx: &Transaction, used: &HashMap<(String, ThumbSize), UnixMs>) -> Result<()> {
    let mut statement = tx.prepare(
        "UPDATE thumbnail SET last_used_at = max(last_used_at, ?3)
         WHERE attachment_guid = ?1 AND size = ?2",
    )?;
    for ((guid, size), at) in used {
        statement.execute(params![guid, size.name(), at])?;
    }
    Ok(())
}
