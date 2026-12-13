//! The only SQL against `draft` and `outgoing_operation`.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, Params, Row as SqlRow, Transaction, params};
use sm_ids::{ConversationKey, UnixMs};
use sm_infra::InfraError;
use sm_message_store::SendTarget;

use crate::{Draft, FailureCode, OperationId, OperationState, domain};

type Result<T> = std::result::Result<T, InfraError>;

pub fn draft(tx: &Transaction, conversation: &ConversationKey) -> Result<Option<Draft>> {
    Ok(tx
        .prepare_cached("SELECT body, updated_at FROM draft WHERE conversation_key = ?1")?
        .query_row([&conversation.0], |row| {
            Ok(Draft {
                conversation: conversation.clone(),
                body: row.get(0)?,
                updated_at: row.get(1)?,
            })
        })
        .optional()?)
}

pub fn save_draft(
    tx: &Transaction,
    conversation: &ConversationKey,
    body: &str,
    now: UnixMs,
) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO draft (conversation_key, body, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (conversation_key) DO UPDATE SET body = excluded.body, updated_at = excluded.updated_at",
    )?
    .execute(params![conversation.0, body, now])?;
    Ok(())
}

/// Deletes the draft, or with `only`, the draft only while its body is exactly `only`.
pub fn delete_draft(
    tx: &Transaction,
    conversation: &ConversationKey,
    only: Option<&str>,
) -> Result<()> {
    tx.prepare_cached(
        "DELETE FROM draft WHERE conversation_key = ?1 AND (?2 IS NULL OR body = ?2)",
    )?
    .execute(params![conversation.0, only])?;
    Ok(())
}

/// An `outgoing_operation` row.
pub struct Row {
    pub id: OperationId,
    pub conversation: ConversationKey,
    pub generation: i64,
    pub body: String,
    /// Sorted addresses at enqueue.
    pub recipients: Vec<String>,
    pub target_chat_guid: Option<String>,
    pub state: OperationState,
    pub failure: Option<FailureCode>,
    pub attempted_at: Option<UnixMs>,
    pub submitted_at: Option<UnixMs>,
    pub retry_of: Option<OperationId>,
    pub created_at: UnixMs,
    pub updated_at: UnixMs,
    /// The staged file sent instead of text.
    pub attachment: Option<String>,
}

const SELECT: &str = "SELECT id, conversation_key, generation_id, body, recipients_json,
    target_chat_guid, state, failure_code, attempted_at, submitted_at, retry_of, created_at,
    updated_at, attachment_path FROM outgoing_operation";

fn row(row: &SqlRow) -> rusqlite::Result<Row> {
    let recipients: String = row.get(4)?;
    let state: String = row.get(6)?;
    let failure: Option<String> = row.get(7)?;
    Ok(Row {
        id: OperationId(row.get(0)?),
        conversation: ConversationKey(row.get(1)?),
        generation: row.get(2)?,
        body: row.get(3)?,
        recipients: serde_json::from_str(&recipients).map_err(|error| invalid(4, error.into()))?,
        target_chat_guid: row.get(5)?,
        state: parse(&STATES, 6, &state)?,
        failure: failure.map(|code| parse(&FAILURES, 7, &code)).transpose()?,
        attempted_at: row.get(8)?,
        submitted_at: row.get(9)?,
        retry_of: row.get::<_, Option<String>>(10)?.map(OperationId),
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        attachment: row.get(13)?,
    })
}

fn rows(tx: &Transaction, filter: &str, params: impl Params) -> Result<Vec<Row>> {
    Ok(tx
        .prepare_cached(&format!("{SELECT} {filter}"))?
        .query_map(params, row)?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn operation(tx: &Transaction, id: &OperationId) -> Result<Option<Row>> {
    Ok(rows(tx, "WHERE id = ?1", [&id.0])?.pop())
}

/// Oldest first.
pub fn in_state(tx: &Transaction, state: OperationState) -> Result<Vec<Row>> {
    rows(
        tx,
        "WHERE state = ?1 ORDER BY created_at, rowid",
        [name(&STATES, state)],
    )
}

/// The conversation's operations that are not `observed` or `dismissed`, oldest first.
pub fn shown(tx: &Transaction, conversation: &ConversationKey) -> Result<Vec<Row>> {
    rows(
        tx,
        "WHERE conversation_key = ?1 AND state NOT IN ('observed', 'dismissed')
         ORDER BY created_at, rowid",
        [&conversation.0],
    )
}

/// Operations awaiting observation (`attempting` and submitted, or `unknown`), oldest attempt first.
pub fn awaiting_observation(tx: &Transaction) -> Result<Vec<Row>> {
    rows(
        tx,
        "WHERE (state = 'attempting' AND submitted_at IS NOT NULL) OR state = 'unknown'
         ORDER BY attempted_at, created_at, rowid",
        [],
    )
}

/// Whether another operation already retries `of`.
pub fn retried(tx: &Transaction, of: &OperationId) -> Result<bool> {
    Ok(tx
        .prepare_cached("SELECT 1 FROM outgoing_operation WHERE retry_of = ?1")?
        .exists([&of.0])?)
}

/// The staged file of every operation that is neither `observed` nor `dismissed`.
pub fn staged(tx: &Transaction) -> Result<Vec<String>> {
    Ok(tx
        .prepare_cached(
            "SELECT attachment_path FROM outgoing_operation
             WHERE attachment_path IS NOT NULL AND state NOT IN ('observed', 'dismissed')",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Of `guids`, those an observed operation already holds.
pub fn claimed<'a>(
    tx: &Transaction,
    guids: impl IntoIterator<Item = &'a str>,
) -> Result<HashSet<String>> {
    let mut statement =
        tx.prepare_cached("SELECT 1 FROM outgoing_operation WHERE observed_message_guid = ?1")?;
    let mut claimed = HashSet::new();
    for guid in guids {
        if statement.exists([guid])? {
            claimed.insert(guid.to_owned());
        }
    }
    Ok(claimed)
}

/// `message` is the body and, for a file, its staged path.
pub fn insert(
    tx: &Transaction,
    id: &OperationId,
    conversation: &ConversationKey,
    (body, attachment): (&str, Option<&str>),
    target: &SendTarget,
    retry_of: Option<&OperationId>,
    now: UnixMs,
) -> Result<()> {
    let recipients = serde_json::to_string(&target.recipients).expect("strings serialize");
    tx.prepare_cached(
        "INSERT INTO outgoing_operation
             (id, conversation_key, generation_id, body, recipients_json, state, retry_of, created_at, updated_at, attachment_path)
         VALUES (?1, ?2, ?3, ?4, ?5, 'queued', ?6, ?7, ?7, ?8)",
    )?
    .execute(params![
        id.0,
        conversation.0,
        target.generation,
        body,
        recipients,
        retry_of.map(|of| &of.0),
        now,
        attachment
    ])?;
    Ok(())
}

/// Applies `transition` when the diagram allows it from the current state; returns the operation's
/// conversation when it did.
pub fn transition(
    tx: &Transaction,
    id: &OperationId,
    transition: &domain::Transition,
    now: UnixMs,
) -> Result<Option<ConversationKey>> {
    let Some(current) = operation(tx, id)? else {
        return Ok(None);
    };
    let to = transition.to();
    if !domain::allowed(current.state, to) {
        return Ok(None);
    }
    let (failure, guid) = match transition {
        domain::Transition::Fail(code) => (Some(name(&FAILURES, *code)), None),
        domain::Transition::Observe(guid) => (None, Some(guid)),
        _ => (None, None),
    };
    tx.prepare_cached(
        "UPDATE outgoing_operation SET state = ?2, failure_code = ?3, observed_message_guid = ?4,
             attempted_at = CASE ?2 WHEN 'attempting' THEN ?5 WHEN 'queued' THEN NULL ELSE attempted_at END,
             updated_at = ?5
         WHERE id = ?1",
    )?
    .execute(params![id.0, name(&STATES, to), failure, guid, now])?;
    Ok(Some(current.conversation))
}

/// Records the chat chosen at the attempt.
pub fn set_target(tx: &Transaction, id: &OperationId, chat_guid: &str, now: UnixMs) -> Result<()> {
    tx.prepare_cached(
        "UPDATE outgoing_operation SET target_chat_guid = ?2, updated_at = ?3 WHERE id = ?1",
    )?
    .execute(params![id.0, chat_guid, now])?;
    Ok(())
}

/// Records that automation reported success.
pub fn set_submitted(tx: &Transaction, id: &OperationId, now: UnixMs) -> Result<()> {
    tx.prepare_cached(
        "UPDATE outgoing_operation SET submitted_at = ?2, updated_at = ?2 WHERE id = ?1",
    )?
    .execute(params![id.0, now])?;
    Ok(())
}

const STATES: [(OperationState, &str); 6] = [
    (OperationState::Queued, "queued"),
    (OperationState::Attempting, "attempting"),
    (OperationState::Observed, "observed"),
    (OperationState::Failed, "failed"),
    (OperationState::Unknown, "unknown"),
    (OperationState::Dismissed, "dismissed"),
];

const FAILURES: [(FailureCode, &str); 5] = [
    (FailureCode::AutomationDenied, "automation_denied"),
    (FailureCode::TargetMissing, "target_missing"),
    (FailureCode::RecipientsChanged, "recipients_changed"),
    (FailureCode::SourceReplaced, "source_replaced"),
    (FailureCode::AutomationFailed, "automation_failed"),
];

/// The stored name of `value` in a `(value, name)` table.
fn name<T: PartialEq>(table: &[(T, &'static str)], value: T) -> &'static str {
    table
        .iter()
        .find(|(v, _)| *v == value)
        .expect("every value is named")
        .1
}

/// The value stored as `name` in column `column`.
fn parse<T: Copy>(table: &[(T, &str)], column: usize, name: &str) -> rusqlite::Result<T> {
    table
        .iter()
        .find(|(_, n)| *n == name)
        .map(|(value, _)| *value)
        .ok_or_else(|| invalid(column, "unknown name".into()))
}

fn invalid(column: usize, error: Box<dyn std::error::Error + Send + Sync>) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(column, rusqlite::types::Type::Text, error)
}
