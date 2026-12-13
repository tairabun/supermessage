//! The only SQL against `setting`.

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{ErrorCode, Transaction};
use sm_infra::InfraError;

use crate::{SettingUpdate, Settings};

/// Each stored row over the defaults. A value that no longer fits its setting's type is corruption.
pub fn load(tx: &Transaction) -> Result<Settings, InfraError> {
    let corrupt = |_| InfraError::Sqlite(ErrorCode::DatabaseCorrupt);
    let mut settings = serde_json::to_value(Settings::default()).expect("settings serialize");
    let mut statement = tx.prepare("SELECT key, value_json FROM setting")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (key, value) = row?;
        settings[key.as_str()] = serde_json::from_str(&value).map_err(corrupt)?;
    }
    serde_json::from_value(settings).map_err(corrupt)
}

pub fn upsert(tx: &Transaction, update: &SettingUpdate) -> Result<(), InfraError> {
    let row = serde_json::to_value(update).expect("setting updates serialize");
    let (key, value) = row
        .as_object()
        .and_then(|row| row.iter().next())
        .expect("a setting update serializes as {\"<key>\": <value>}");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    tx.execute(
        "INSERT INTO setting (key, value_json, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
        (key, value.to_string(), now),
    )?;
    Ok(())
}
