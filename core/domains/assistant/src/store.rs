//! The only SQL against `assistant_item` and `assistant_model`.

use crate::items::Item;
use rusqlite::{ErrorCode, OptionalExtension, Transaction, params};
use sm_ids::UnixMs;
use sm_infra::InfraError;

type Result<T> = std::result::Result<T, InfraError>;

/// A stored item that is not the JSON of an `Item` was not written by this code.
fn item(json: String) -> Result<Item> {
    serde_json::from_str(&json).map_err(|_| InfraError::Sqlite(ErrorCode::DatabaseCorrupt))
}

pub fn append(tx: &Transaction, generation: Option<i64>, now: UnixMs, value: &Item) -> Result<()> {
    let json = serde_json::to_string(value).expect("an item is JSON");
    tx.execute(
        "INSERT INTO assistant_item (generation, created_at, item) VALUES (?1, ?2, ?3)",
        params![generation, now, json],
    )?;
    Ok(())
}

/// The newest `limit` rows with an id below `before`, newest first: id, time, whether its
/// generation is not `generation`, and the item.
pub fn page(
    tx: &Transaction,
    generation: Option<i64>,
    before: Option<i64>,
    limit: u16,
) -> Result<Vec<(i64, UnixMs, bool, Item)>> {
    let mut statement = tx.prepare(
        "SELECT id, created_at, generation IS NOT ?1, item FROM assistant_item
         WHERE id < coalesce(?2, 9223372036854775807) ORDER BY id DESC LIMIT ?3",
    )?;
    let rows = statement.query_map(params![generation, before, limit], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get::<_, String>(3)?,
        ))
    })?;
    rows.map(|row| {
        let (id, at, stale, json) = row?;
        Ok((id, at, stale, item(json)?))
    })
    .collect()
}

/// What a request holds: the generation's items from its newest summary on, oldest first.
pub fn context(tx: &Transaction, generation: Option<i64>) -> Result<Vec<Item>> {
    let mut statement = tx.prepare(
        "SELECT item FROM assistant_item WHERE generation IS ?1 AND id >= coalesce(
           (SELECT max(id) FROM assistant_item
            WHERE generation IS ?1 AND json_extract(item, '$.type') = 'summary'), 0)
         ORDER BY id",
    )?;
    let rows = statement.query_map([generation], |row| row.get::<_, String>(0))?;
    rows.map(|json| item(json?)).collect()
}

/// The generation's newest item that is not a summary: where its last turn stands.
pub fn last_turn(tx: &Transaction, generation: Option<i64>) -> Result<Option<Item>> {
    tx.query_row(
        "SELECT item FROM assistant_item
         WHERE generation IS ?1 AND json_extract(item, '$.type') <> 'summary'
         ORDER BY id DESC LIMIT 1",
        [generation],
        |row| row.get::<_, String>(0),
    )
    .optional()?
    .map(item)
    .transpose()
}

/// The reader's model, as its base URL and name; `None` until one is chosen.
pub fn model(tx: &Transaction) -> Result<Option<(String, String)>> {
    Ok(tx
        .query_row(
            "SELECT base_url, model FROM assistant_model WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

pub fn set_model(tx: &Transaction, base_url: &str, model: &str) -> Result<()> {
    tx.execute(
        "INSERT INTO assistant_model (id, base_url, model) VALUES (1, ?1, ?2)
         ON CONFLICT (id) DO UPDATE SET base_url = excluded.base_url, model = excluded.model",
        params![base_url, model],
    )?;
    Ok(())
}
