//! The only SQL against message-store's tables.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    path::PathBuf,
};

use rusqlite::{OptionalExtension, Row, Transaction, params};
use sm_contacts::Contact;
use sm_ids::{
    AttachmentId, ConversationId, ConversationKey, LinkId, MessageId, ParticipantId, UnixMs,
};
use sm_infra::InfraError;
use sm_source::{
    Anchor,
    model::{
        Availability, ChatRow, DecodeErrorCode, DecodeFailure, DecodedAttachment, DecodedRow,
        ReactionKind, RowId, Service,
    },
};

use crate::{
    AttachmentFile, AttachmentView, ConversationSummary, LinkView, MessageState, MessageView,
    Person, ReactionView, ReplyRef, SendTarget, SentMessage, Shared, SidebarFilter,
    domain::{
        self,
        apply::{Link, Message},
        reactions::Reaction,
    },
};

type Result<T> = std::result::Result<T, InfraError>;

/// The newest committed row plus up to 15 sampled older rows.
const SAMPLED_ANCHORS: i64 = 15;
const TRANSCRIPT_LIMIT: i64 = 10_000;

pub fn service_name(service: &Service) -> &str {
    match service {
        Service::IMessage => "iMessage",
        Service::Sms => "SMS",
        Service::Rcs => "RCS",
        Service::Satellite => "Satellite",
        Service::Other(name) => name,
    }
}

fn service(name: String) -> Service {
    match name.as_str() {
        "iMessage" => Service::IMessage,
        "SMS" => Service::Sms,
        "RCS" => Service::Rcs,
        "Satellite" => Service::Satellite,
        _ => Service::Other(name),
    }
}

fn state_name(state: MessageState) -> &'static str {
    match state {
        MessageState::Visible => "visible",
        MessageState::Unsent => "unsent",
        MessageState::RecentlyDeleted => "recently_deleted",
    }
}

fn state(name: &str) -> MessageState {
    match name {
        "unsent" => MessageState::Unsent,
        "recently_deleted" => MessageState::RecentlyDeleted,
        _ => MessageState::Visible,
    }
}

fn availability_name(availability: Availability) -> &'static str {
    match availability {
        Availability::Available => "available",
        Availability::NotDownloaded => "not_downloaded",
        Availability::Missing => "missing",
    }
}

fn availability(name: &str) -> Availability {
    match name {
        "available" => Availability::Available,
        "not_downloaded" => Availability::NotDownloaded,
        _ => Availability::Missing,
    }
}

fn kind_name(kind: ReactionKind) -> &'static str {
    match kind {
        ReactionKind::Love => "love",
        ReactionKind::Like => "like",
        ReactionKind::Dislike => "dislike",
        ReactionKind::Laugh => "laugh",
        ReactionKind::Emphasize => "emphasize",
        ReactionKind::Question => "question",
        ReactionKind::Emoji => "emoji",
        ReactionKind::Sticker => "sticker",
    }
}

fn kind(name: &str) -> ReactionKind {
    match name {
        "like" => ReactionKind::Like,
        "dislike" => ReactionKind::Dislike,
        "laugh" => ReactionKind::Laugh,
        "emphasize" => ReactionKind::Emphasize,
        "question" => ReactionKind::Question,
        "emoji" => ReactionKind::Emoji,
        "sticker" => ReactionKind::Sticker,
        _ => ReactionKind::Love,
    }
}

fn error_code(code: DecodeErrorCode) -> &'static str {
    match code {
        DecodeErrorCode::AttributedBody => "attributed_body",
        DecodeErrorCode::Typedstream => "typedstream",
        DecodeErrorCode::PayloadData => "payload_data",
        DecodeErrorCode::MissingColumnValue => "missing_column_value",
        DecodeErrorCode::Other => "other",
    }
}

/// The current generation's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Generation {
    pub id: i64,
    pub live_cursor: RowId,
    pub history_start: RowId,
    pub history_cursor: RowId,
    pub history_completed_at: Option<UnixMs>,
    pub reconcile_cursor: Option<RowId>,
    pub last_reconciled_at: Option<UnixMs>,
}

/// Where a commit moves the generation's cursors.
#[derive(Clone, Copy, Debug)]
pub enum Cursor {
    Unchanged,
    /// Refresh read up to this row.
    Live(RowId),
    /// Backfill read down to this row; `done` when nothing is below it.
    History {
        before: RowId,
        done: bool,
    },
    /// The running reconciliation pass continues at this row; `None` when it completed.
    Reconcile(Option<RowId>),
}

/// Chats and conversations a write changed, for `last_message_at` and `StoreEvent::Changed`.
#[derive(Default)]
pub struct Touched {
    pub chats: BTreeSet<i64>,
    pub conversations: BTreeSet<i64>,
}

pub fn generation(tx: &Transaction) -> Result<Option<Generation>> {
    Ok(tx
        .prepare_cached(
            "SELECT id, live_cursor_rowid, history_start_rowid, history_cursor_rowid,
                    history_completed_at, reconcile_cursor_rowid, last_reconciled_at
             FROM source_generation",
        )?
        .query_row([], |row| {
            Ok(Generation {
                id: row.get(0)?,
                live_cursor: row.get(1)?,
                history_start: row.get(2)?,
                history_cursor: row.get(3)?,
                history_completed_at: row.get(4)?,
                reconcile_cursor: row.get(5)?,
                last_reconciled_at: row.get(6)?,
            })
        })
        .optional()?)
}

/// The newest anchor first, then the sampled ones.
pub fn anchors(tx: &Transaction, generation: i64) -> Result<Vec<Anchor>> {
    Ok(tx
        .prepare_cached(
            "SELECT source_rowid, guid FROM source_anchor WHERE generation_id = ?1
             ORDER BY is_newest DESC, source_rowid DESC",
        )?
        .query_map([generation], |row| {
            Ok(Anchor {
                rowid: row.get(0)?,
                guid: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// A generation whose cursors start at `newest`, the newest `chat.db` row (0 when empty), so the
/// first backfill batch includes it.
pub fn create_generation(
    tx: &Transaction,
    fingerprint: &str,
    newest: RowId,
    anchor: Option<&Anchor>,
    now: UnixMs,
) -> Result<()> {
    let id: i64 = tx.query_row(
        "INSERT INTO source_generation
             (schema_fingerprint, created_at, live_cursor_rowid, history_start_rowid, history_cursor_rowid)
         VALUES (?1, ?2, ?3, ?3, ?3 + 1) RETURNING id",
        params![fingerprint, now, newest],
        |row| row.get(0),
    )?;
    if let Some(anchor) = anchor {
        tx.execute(
            "INSERT INTO source_anchor VALUES (?1, ?2, ?3, 1)",
            params![id, anchor.rowid, anchor.guid],
        )?;
    }
    Ok(())
}

/// Cascades to every message-store table and to search documents; pins stay.
pub fn delete_generation(tx: &Transaction) -> Result<()> {
    tx.execute("DELETE FROM source_generation", [])?;
    Ok(())
}

pub fn set_cursor(tx: &Transaction, generation: i64, cursor: Cursor, now: UnixMs) -> Result<()> {
    match cursor {
        Cursor::Unchanged => return Ok(()),
        Cursor::Live(rowid) => tx.execute(
            "UPDATE source_generation SET live_cursor_rowid = ?2 WHERE id = ?1 AND live_cursor_rowid < ?2",
            params![generation, rowid],
        )?,
        Cursor::History { before, done } => tx.execute(
            "UPDATE source_generation
             SET history_cursor_rowid = ?2, history_completed_at = CASE WHEN ?3 THEN ?4 END
             WHERE id = ?1",
            params![generation, before, done, now],
        )?,
        Cursor::Reconcile(next) => tx.execute(
            "UPDATE source_generation SET reconcile_cursor_rowid = ?2,
                 last_reconciled_at = CASE WHEN ?2 IS NULL THEN ?3 ELSE last_reconciled_at END
             WHERE id = ?1",
            params![generation, next, now],
        )?,
    };
    Ok(())
}

/// Moves the newest anchor up to the highest of `seen` (rows the read proved exist, ascending)
/// and, while fewer than 15 sampled anchors exist, samples `seen`'s median row.
pub fn update_anchors(tx: &Transaction, generation: i64, seen: &[(RowId, &str)]) -> Result<()> {
    let Some(&(highest, guid)) = seen.last() else {
        return Ok(());
    };
    let newest: Option<RowId> = tx
        .prepare_cached(
            "SELECT source_rowid FROM source_anchor WHERE generation_id = ?1 AND is_newest = 1",
        )?
        .query_row([generation], |row| row.get(0))
        .optional()?;
    if newest.is_none_or(|newest| highest > newest) {
        tx.prepare_cached(
            "DELETE FROM source_anchor WHERE generation_id = ?1 AND (is_newest = 1 OR source_rowid = ?2)",
        )?
        .execute(params![generation, highest])?;
        tx.prepare_cached("INSERT INTO source_anchor VALUES (?1, ?2, ?3, 1)")?
            .execute(params![generation, highest, guid])?;
    }
    let (median, guid) = seen[seen.len() / 2];
    tx.prepare_cached(
        "INSERT OR IGNORE INTO source_anchor
         SELECT ?1, ?2, ?3, 0 WHERE (SELECT count(*) FROM source_anchor WHERE generation_id = ?1 AND is_newest = 0) < ?4",
    )?
    .execute(params![generation, median, guid, SAMPLED_ANCHORS])?;
    Ok(())
}

/// The participant for one address on one service; a new one takes `contact`.
pub fn put_participant(
    tx: &Transaction,
    generation: i64,
    address: &str,
    service: &Service,
    contact: Option<&Contact>,
) -> Result<i64> {
    let service = service_name(service);
    tx.prepare_cached(
        "INSERT INTO participant (generation_id, address, service, contact_id, contact_name, contact_details)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO NOTHING",
    )?
    .execute(params![
        generation,
        address,
        service,
        contact.map(|c| &c.contact_id),
        contact.map(|c| &c.name),
        contact.map(|c| serde_json::to_string(c.details.as_ref()).expect("contact details serialize"))
    ])?;
    Ok(tx
        .prepare_cached(
            "SELECT id FROM participant WHERE generation_id = ?1 AND address = ?2 AND service = ?3",
        )?
        .query_row(params![generation, address, service], |row| row.get(0))?)
}

/// `(id, address)` of every participant.
pub fn participants(tx: &Transaction) -> Result<Vec<(i64, String)>> {
    Ok(tx
        .prepare("SELECT id, address FROM participant")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// `(address, contact name)` of every participant of the current generation.
pub fn people(tx: &Transaction) -> Result<Vec<(String, Option<String>)>> {
    Ok(tx
        .prepare(
            "SELECT address, contact_name FROM participant
             WHERE generation_id = (SELECT id FROM source_generation) ORDER BY id",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// `(conversation, is group, member address)` of every conversation, the most recent
/// conversation first and each one's rows together.
pub fn members(tx: &Transaction) -> Result<Vec<(ConversationId, bool, String)>> {
    Ok(tx
        .prepare(
            "SELECT DISTINCT v.id, v.is_group, p.address, v.last_message_at FROM conversation v
             JOIN chat c ON c.conversation_id = v.id JOIN chat_participant cp ON cp.chat_id = c.id
             JOIN participant p ON p.id = cp.participant_id
             WHERE v.generation_id = (SELECT id FROM source_generation)
             ORDER BY v.last_message_at DESC, v.id DESC",
        )?
        .query_map([], |row| {
            Ok((ConversationId(row.get(0)?), row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Stores each participant's contact (`None` clears it) and returns the conversations whose
/// members, historical senders, or reaction senders changed name.
pub fn set_contacts(
    tx: &Transaction,
    contacts: &[(i64, Option<Contact>)],
) -> Result<Vec<ConversationId>> {
    let mut updated = Vec::new();
    for (id, contact) in contacts {
        let rows = tx
            .prepare_cached(
                "UPDATE participant SET contact_id = ?2, contact_name = ?3, contact_details = ?4
                 WHERE id = ?1 AND (contact_id IS NOT ?2 OR contact_name IS NOT ?3 OR contact_details IS NOT ?4)",
            )?
            .execute(params![
                id,
                contact.as_ref().map(|c| &c.contact_id),
                contact.as_ref().map(|c| &c.name),
                contact.as_ref().map(|c| serde_json::to_string(c.details.as_ref()).expect("contact details serialize"))
            ])?;
        if rows > 0 {
            updated.push(*id);
        }
    }
    if updated.is_empty() {
        return Ok(Vec::new());
    }
    // One set-based read: reaction has no sender index, so a query per participant rescans it.
    let mut statement = tx.prepare_cached(
        "WITH updated(id) AS (SELECT value FROM json_each(?1))
         SELECT c.conversation_id FROM chat_participant cp JOIN chat c ON c.id = cp.chat_id
         WHERE cp.participant_id IN updated
         UNION
         SELECT cm.conversation_id FROM message m
         JOIN conversation_message cm ON cm.message_id = m.id
         WHERE m.sender_participant_id IN updated
         UNION
         SELECT cm.conversation_id FROM reaction r
         JOIN message m ON m.generation_id = r.generation_id AND m.source_guid = r.target_message_guid
         JOIN conversation_message cm ON cm.message_id = m.id
         WHERE r.active = 1 AND r.sender_participant_id IN updated",
    )?;
    let ids = serde_json::to_string(&updated).expect("ids serialize");
    let conversations = statement
        .query_map([ids], |row| row.get(0).map(ConversationId))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(conversations)
}

pub struct StoredChat {
    pub guid: String,
    pub id: i64,
    pub conversation: i64,
    pub hash: Vec<u8>,
    /// Its `lookup_group` when it is a group chat; only group chats are keyed by lookup group.
    pub group: Option<String>,
}

/// The stored chats matching `filter`, which may use `?2`.
fn chats(
    tx: &Transaction,
    generation: i64,
    filter: &str,
    value: Option<&str>,
) -> Result<Vec<StoredChat>> {
    Ok(tx
        .prepare_cached(&format!(
            "SELECT source_guid, id, conversation_id, source_hash,
                    CASE WHEN is_group = 1 THEN lookup_group END
             FROM chat WHERE generation_id = ?1 {filter}"
        ))?
        .query_map(params![generation, value], |row| {
            Ok(StoredChat {
                guid: row.get(0)?,
                id: row.get(1)?,
                conversation: row.get(2)?,
                hash: row.get(3)?,
                group: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn chat(tx: &Transaction, generation: i64, guid: &str) -> Result<Option<StoredChat>> {
    Ok(chats(tx, generation, "AND source_guid = ?2", Some(guid))?.pop())
}

/// Stored group chats sharing `lookup_group`.
pub fn linked_chats(
    tx: &Transaction,
    generation: i64,
    lookup_group: &str,
) -> Result<Vec<StoredChat>> {
    chats(
        tx,
        generation,
        "AND lookup_group = ?2 AND is_group = 1",
        Some(lookup_group),
    )
}

pub fn put_conversation(
    tx: &Transaction,
    generation: i64,
    key: &ConversationKey,
    is_group: bool,
) -> Result<i64> {
    tx.prepare_cached(
        "INSERT INTO conversation (generation_id, key, is_group) VALUES (?1, ?2, ?3) ON CONFLICT DO NOTHING",
    )?
    .execute(params![generation, key.0, is_group])?;
    Ok(tx
        .prepare_cached("SELECT id FROM conversation WHERE generation_id = ?1 AND key = ?2")?
        .query_row(params![generation, key.0], |row| row.get(0))?)
}

/// Upserts a chat and its members. A new chat joins `conversation`; an existing one keeps its
/// conversation until [`move_chat`].
pub fn put_chat(
    tx: &Transaction,
    generation: i64,
    chat: &ChatRow,
    conversation: i64,
    members: &[i64],
    touched: &mut Touched,
) -> Result<i64> {
    let id: i64 = tx
        .prepare_cached(
            "INSERT INTO chat (generation_id, conversation_id, source_guid, service, identifier,
                               display_name, is_group, lookup_group, source_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (generation_id, source_guid) DO UPDATE SET service = excluded.service,
                 identifier = excluded.identifier, display_name = excluded.display_name,
                 is_group = excluded.is_group, lookup_group = excluded.lookup_group,
                 source_hash = excluded.source_hash
             RETURNING id",
        )?
        .query_row(
            params![
                generation,
                conversation,
                chat.guid,
                service_name(&chat.service),
                chat.identifier,
                chat.display_name,
                chat.is_group,
                chat.lookup_group,
                chat.hash.as_slice()
            ],
            |row| row.get(0),
        )?;
    tx.prepare_cached("DELETE FROM chat_participant WHERE chat_id = ?1")?
        .execute([id])?;
    let mut insert = tx.prepare_cached("INSERT OR IGNORE INTO chat_participant VALUES (?1, ?2)")?;
    for member in members {
        insert.execute([id, *member])?;
    }
    touched.chats.insert(id);
    touched.conversations.insert(conversation);
    Ok(id)
}

/// Moves a chat and its messages' timeline entries into `to`, removing `from` once it has no chat.
pub fn move_chat(
    tx: &Transaction,
    chat: i64,
    from: i64,
    to: i64,
    touched: &mut Touched,
) -> Result<()> {
    tx.prepare_cached("UPDATE chat SET conversation_id = ?2 WHERE id = ?1")?
        .execute([chat, to])?;
    reindex(tx, Of::Chat(chat))?;
    touched.chats.insert(chat);
    touched.conversations.extend([from, to]);
    delete_if_empty(tx, from)
}

/// Deletes every chat whose GUID is not in `keep`, with its memberships; returns the lookup
/// groups the deleted group chats belonged to.
pub fn delete_chats_except(
    tx: &Transaction,
    generation: i64,
    keep: &BTreeSet<&str>,
    touched: &mut Touched,
) -> Result<Vec<String>> {
    let mut groups = Vec::new();
    for chat in chats(tx, generation, "AND ?2 IS NULL", None)? {
        if keep.contains(chat.guid.as_str()) {
            continue;
        }
        let messages: Vec<i64> = tx
            .prepare_cached("SELECT message_id FROM chat_message WHERE chat_id = ?1")?
            .query_map([chat.id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        tx.prepare_cached("DELETE FROM chat WHERE id = ?1")?
            .execute([chat.id])?;
        for message in messages {
            reindex(tx, Of::Message(message))?;
        }
        touched.conversations.insert(chat.conversation);
        delete_if_empty(tx, chat.conversation)?;
        groups.extend(chat.group);
    }
    Ok(groups)
}

fn delete_if_empty(tx: &Transaction, conversation: i64) -> Result<()> {
    tx.prepare_cached(
        "DELETE FROM conversation WHERE id = ?1 AND NOT EXISTS (SELECT 1 FROM chat WHERE conversation_id = ?1)",
    )?
    .execute([conversation])?;
    Ok(())
}

pub fn chat_ids(tx: &Transaction, generation: i64, guids: &[String]) -> Result<Vec<i64>> {
    let mut statement =
        tx.prepare_cached("SELECT id FROM chat WHERE generation_id = ?1 AND source_guid = ?2")?;
    let mut ids = Vec::new();
    for guid in guids {
        ids.extend(
            statement
                .query_row(params![generation, guid], |row| row.get::<_, i64>(0))
                .optional()?,
        );
    }
    Ok(ids)
}

/// The messages whose timeline entries [`reindex`] rebuilds.
enum Of {
    Message(i64),
    Chat(i64),
}

/// Rebuilds `conversation_message` for messages from their chats' conversations.
fn reindex(tx: &Transaction, of: Of) -> Result<()> {
    let (messages, id) = match of {
        Of::Message(id) => ("?1", id),
        Of::Chat(id) => ("SELECT message_id FROM chat_message WHERE chat_id = ?1", id),
    };
    tx.prepare_cached(&format!(
        "DELETE FROM conversation_message WHERE message_id IN ({messages})"
    ))?
    .execute([id])?;
    tx.prepare_cached(&format!(
        "INSERT OR IGNORE INTO conversation_message (conversation_id, sent_at, message_id)
         SELECT c.conversation_id, m.sent_at, m.id FROM chat_message x
         JOIN chat c ON c.id = x.chat_id JOIN message m ON m.id = x.message_id
         WHERE x.message_id IN ({messages})"
    ))?
    .execute([id])?;
    Ok(())
}

/// Adds the message's chats and conversations to `touched`.
fn touch(tx: &Transaction, message: i64, touched: &mut Touched) -> Result<()> {
    for (sql, set) in [
        (
            "SELECT chat_id FROM chat_message WHERE message_id = ?1",
            &mut touched.chats,
        ),
        (
            "SELECT conversation_id FROM conversation_message WHERE message_id = ?1",
            &mut touched.conversations,
        ),
    ] {
        for id in tx
            .prepare_cached(sql)?
            .query_map([message], |row| row.get(0))?
        {
            set.insert(id?);
        }
    }
    Ok(())
}

pub fn message_hash(tx: &Transaction, generation: i64, guid: &str) -> Result<Option<Vec<u8>>> {
    Ok(tx
        .prepare_cached(
            "SELECT source_hash FROM message WHERE generation_id = ?1 AND source_guid = ?2",
        )?
        .query_row(params![generation, guid], |row| row.get(0))
        .optional()?)
}

/// Upserts a message with its chat memberships and timeline entries.
pub fn put_message(
    tx: &Transaction,
    generation: i64,
    row: &DecodedRow,
    message: &Message,
    sender: Option<i64>,
    chats: &[i64],
    touched: &mut Touched,
) -> Result<i64> {
    let event = message
        .event
        .map(|event| serde_json::to_string(event).expect("events serialize"));
    let mentions = (!message.mentions.is_empty()).then(|| json(&message.mentions));
    // The same row number under another GUID means the row was replaced in place: the new row
    // wins, and the old one goes with its documents.
    let replaced: Option<i64> = tx
        .prepare_cached(
            "SELECT id FROM message WHERE generation_id = ?1 AND source_rowid = ?2 AND source_guid <> ?3",
        )?
        .query_row(params![generation, row.rowid, row.guid], |row| row.get(0))
        .optional()?;
    if let Some(replaced) = replaced {
        touch(tx, replaced, touched)?;
        tx.prepare_cached("DELETE FROM message WHERE id = ?1")?
            .execute([replaced])?;
    }
    let id: i64 = tx
        .prepare_cached(
            "INSERT INTO message (generation_id, source_guid, source_rowid, kind, is_from_me,
                 sender_participant_id, service, sent_at, delivered_at, read_at, edited_at, state,
                 body, event_json, reply_to_guid, source_hash, mentions)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT (generation_id, source_guid) DO UPDATE SET
                 source_rowid = excluded.source_rowid, kind = excluded.kind,
                 is_from_me = excluded.is_from_me, sender_participant_id = excluded.sender_participant_id,
                 service = excluded.service, sent_at = excluded.sent_at,
                 delivered_at = excluded.delivered_at, read_at = excluded.read_at,
                 edited_at = excluded.edited_at, state = excluded.state, body = excluded.body,
                 event_json = excluded.event_json, reply_to_guid = excluded.reply_to_guid,
                 source_hash = excluded.source_hash, mentions = excluded.mentions
             RETURNING id",
        )?
        .query_row(
            params![
                generation,
                row.guid,
                row.rowid,
                if event.is_some() { "event" } else { "message" },
                sender.is_none(),
                sender,
                service_name(&row.service),
                row.sent_at,
                row.delivered_at,
                row.read_at,
                row.edited_at,
                state_name(message.state),
                message.body,
                event,
                message.reply_to,
                row.hash.as_slice(),
                mentions
            ],
            |row| row.get(0),
        )?;
    touch(tx, id, touched)?;
    tx.prepare_cached("DELETE FROM chat_message WHERE message_id = ?1")?
        .execute([id])?;
    let mut insert = tx.prepare_cached("INSERT OR IGNORE INTO chat_message VALUES (?1, ?2)")?;
    for chat in chats {
        insert.execute([*chat, id])?;
    }
    reindex(tx, Of::Message(id))?;
    touch(tx, id, touched)?;
    Ok(id)
}

/// Replaces the message's attachments, keeping each one's id; returns their ids in order.
pub fn put_attachments(
    tx: &Transaction,
    message: i64,
    attachments: &[DecodedAttachment],
) -> Result<Vec<AttachmentId>> {
    let guids: Vec<&str> = attachments.iter().map(|a| a.guid.as_str()).collect();
    tx.prepare_cached(
        "DELETE FROM attachment WHERE message_id = ?1 AND source_guid NOT IN (SELECT value FROM json_each(?2))",
    )?
    .execute(params![message, json(&guids)])?;
    let mut upsert = tx.prepare_cached(
        "INSERT INTO attachment (message_id, source_guid, part, name, mime_type, uti, total_bytes, path, availability)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (message_id, source_guid) DO UPDATE SET part = excluded.part, name = excluded.name,
             mime_type = excluded.mime_type, uti = excluded.uti, total_bytes = excluded.total_bytes,
             path = excluded.path, availability = excluded.availability
         RETURNING id",
    )?;
    attachments
        .iter()
        .map(|a| {
            Ok(AttachmentId(upsert.query_row(
                params![
                    message,
                    a.guid,
                    a.part,
                    a.name,
                    a.mime_type,
                    a.uti,
                    a.total_bytes.and_then(|bytes| i64::try_from(bytes).ok()),
                    a.path.as_ref().map(|path| path.to_string_lossy()),
                    availability_name(a.availability)
                ],
                |row| row.get(0),
            )?))
        })
        .collect()
}

/// Replaces the message's links, keeping each part's id; returns their ids in order.
pub fn put_links(tx: &Transaction, message: i64, links: &[Link]) -> Result<Vec<LinkId>> {
    let parts: Vec<u16> = links.iter().map(|link| link.part).collect();
    tx.prepare_cached(
        "DELETE FROM link WHERE message_id = ?1 AND part NOT IN (SELECT value FROM json_each(?2))",
    )?
    .execute(params![message, json(&parts)])?;
    let mut upsert = tx.prepare_cached(
        "INSERT INTO link (message_id, part, url, domain, title, site_name) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (message_id, part) DO UPDATE SET url = excluded.url, domain = excluded.domain,
             title = excluded.title, site_name = excluded.site_name
         RETURNING id",
    )?;
    links
        .iter()
        .map(|l| {
            Ok(LinkId(upsert.query_row(
                params![message, l.part, l.url, l.domain, l.title, l.site_name],
                |row| row.get(0),
            )?))
        })
        .collect()
}

fn json(values: &impl serde::Serialize) -> String {
    serde_json::to_string(values).expect("plain values serialize")
}

/// Deletes the message with `guid`, if stored; its documents go by cascade.
pub fn delete_message(
    tx: &Transaction,
    generation: i64,
    guid: &str,
    touched: &mut Touched,
) -> Result<()> {
    let id: Option<i64> = tx
        .prepare_cached("SELECT id FROM message WHERE generation_id = ?1 AND source_guid = ?2")?
        .query_row(params![generation, guid], |row| row.get(0))
        .optional()?;
    if let Some(id) = id {
        touch(tx, id, touched)?;
        tx.prepare_cached("DELETE FROM message WHERE id = ?1")?
            .execute([id])?;
    }
    Ok(())
}

/// The `chat.db` row the stored state of this reaction came from.
pub fn reaction_rowid(
    tx: &Transaction,
    generation: i64,
    reaction: &Reaction,
    sender: Option<i64>,
) -> Result<Option<RowId>> {
    Ok(tx
        .prepare_cached(
            "SELECT source_rowid FROM reaction WHERE generation_id = ?1 AND target_message_guid = ?2
             AND target_part = ?3 AND ifnull(sender_participant_id, 0) = ifnull(?4, 0)",
        )?
        .query_row(
            params![generation, reaction.target_guid, reaction.part, sender],
            |row| row.get(0),
        )
        .optional()?)
}

/// Stores the reaction's state for its sender and part, touching its target's conversations.
pub fn put_reaction(
    tx: &Transaction,
    generation: i64,
    reaction: &Reaction,
    sender: Option<i64>,
    touched: &mut Touched,
) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO reaction (generation_id, target_message_guid, target_part, is_from_me,
             sender_participant_id, source_rowid, kind, emoji, active, reacted_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (generation_id, target_message_guid, target_part, ifnull(sender_participant_id, 0))
         DO UPDATE SET source_rowid = excluded.source_rowid, kind = excluded.kind,
             emoji = excluded.emoji, active = excluded.active, reacted_at = excluded.reacted_at",
    )?
    .execute(params![
        generation,
        reaction.target_guid,
        reaction.part,
        sender.is_none(),
        sender,
        reaction.rowid,
        kind_name(reaction.kind),
        reaction.emoji,
        reaction.active,
        reaction.at
    ])?;
    let mut statement = tx.prepare_cached(
        "SELECT cm.conversation_id FROM message m JOIN conversation_message cm ON cm.message_id = m.id
         WHERE m.generation_id = ?1 AND m.source_guid = ?2",
    )?;
    for conversation in
        statement.query_map(params![generation, reaction.target_guid], |row| row.get(0))?
    {
        touched.conversations.insert(conversation?);
    }
    Ok(())
}

pub fn record_failure(
    tx: &Transaction,
    generation: i64,
    failure: &DecodeFailure,
    now: UnixMs,
) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO decode_failure (generation_id, source_rowid, error_code, first_seen_at, last_seen_at)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT DO UPDATE SET error_code = excluded.error_code,
             last_seen_at = excluded.last_seen_at, attempts = attempts + 1",
    )?
    .execute(params![generation, failure.rowid, error_code(failure.code), now])?;
    Ok(())
}

pub fn delete_failure(tx: &Transaction, generation: i64, rowid: RowId) -> Result<()> {
    tx.prepare_cached("DELETE FROM decode_failure WHERE generation_id = ?1 AND source_rowid = ?2")?
        .execute([generation, rowid])?;
    Ok(())
}

/// Up to `limit` recorded failures, oldest first.
pub fn failed_rowids(tx: &Transaction, generation: i64, limit: usize) -> Result<Vec<RowId>> {
    Ok(tx
        .prepare_cached(
            "SELECT source_rowid FROM decode_failure WHERE generation_id = ?1 ORDER BY source_rowid LIMIT ?2",
        )?
        .query_map(params![generation, limit as i64], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// A stored message whose row no longer decodes: clears its body, mentions, links, and
/// attachments, and its hash, so the next successful decode restores it. Returns its id unless already cleared.
pub fn quarantine(
    tx: &Transaction,
    generation: i64,
    rowid: RowId,
    touched: &mut Touched,
) -> Result<Option<MessageId>> {
    let id: Option<i64> = tx
        .prepare_cached(
            "SELECT id FROM message WHERE generation_id = ?1 AND source_rowid = ?2 AND source_hash <> x''",
        )?
        .query_row([generation, rowid], |row| row.get(0))
        .optional()?;
    let Some(id) = id else { return Ok(None) };
    for sql in [
        "UPDATE message SET body = NULL, mentions = NULL, source_hash = x'' WHERE id = ?1",
        "DELETE FROM link WHERE message_id = ?1",
        "DELETE FROM attachment WHERE message_id = ?1",
    ] {
        tx.prepare_cached(sql)?.execute([id])?;
    }
    touch(tx, id, touched)?;
    Ok(Some(MessageId(id)))
}

/// After a complete read of `range`, deletes stored messages, failures, and sampled anchors in it
/// whose rows the read did not see.
pub fn delete_absent(
    tx: &Transaction,
    generation: i64,
    range: &RangeInclusive<RowId>,
    present: &BTreeMap<RowId, Option<String>>,
    touched: &mut Touched,
) -> Result<()> {
    let bounds = params![generation, range.start(), range.end()];
    let messages: Vec<(i64, RowId)> = tx
        .prepare_cached(
            "SELECT id, source_rowid FROM message WHERE generation_id = ?1 AND source_rowid BETWEEN ?2 AND ?3",
        )?
        .query_map(bounds, |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, _) in messages
        .into_iter()
        .filter(|(_, rowid)| !present.contains_key(rowid))
    {
        touch(tx, id, touched)?;
        tx.prepare_cached("DELETE FROM message WHERE id = ?1")?
            .execute([id])?;
    }
    for (select, delete) in [
        (
            "SELECT source_rowid FROM decode_failure WHERE generation_id = ?1 AND source_rowid BETWEEN ?2 AND ?3",
            "DELETE FROM decode_failure WHERE generation_id = ?1 AND source_rowid = ?2",
        ),
        (
            "SELECT source_rowid FROM source_anchor WHERE generation_id = ?1 AND is_newest = 0
             AND source_rowid BETWEEN ?2 AND ?3",
            "DELETE FROM source_anchor WHERE generation_id = ?1 AND source_rowid = ?2",
        ),
    ] {
        let rowids: Vec<RowId> = tx
            .prepare_cached(select)?
            .query_map(bounds, |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for rowid in rowids
            .into_iter()
            .filter(|rowid| !present.contains_key(rowid))
        {
            tx.prepare_cached(delete)?.execute([generation, rowid])?;
        }
    }
    Ok(())
}

/// A conversation's latest visible, unsent, or event message, or tapback (or removal of one) on
/// such a message, as Messages orders its list.
const LAST_MESSAGE_AT: &str = "(SELECT max(max(cm.sent_at), ifnull(max(r.reacted_at), 0))
     FROM conversation_message cm JOIN message m ON m.id = cm.message_id
     LEFT JOIN reaction r ON r.generation_id = m.generation_id AND r.target_message_guid = m.source_guid
     WHERE cm.conversation_id = conversation.id AND m.state <> 'recently_deleted')";

/// Recomputes `last_message_at` of every conversation, since one stored before tapbacks counted
/// stays until its conversation changes; returns those it corrected.
pub fn refresh_last_message_at(tx: &Transaction) -> Result<Vec<ConversationId>> {
    Ok(tx
        .prepare_cached(&format!(
            "UPDATE conversation SET last_message_at = {LAST_MESSAGE_AT}
             WHERE last_message_at IS NOT {LAST_MESSAGE_AT} RETURNING id"
        ))?
        .query_map([], |row| Ok(ConversationId(row.get(0)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

/// Recomputes `last_message_at` of touched chats (latest visible, unsent, or event message) and
/// conversations.
pub fn update_last_message_at(tx: &Transaction, touched: &Touched) -> Result<()> {
    let mut chats = tx.prepare_cached(
        "UPDATE chat SET last_message_at = (SELECT max(m.sent_at) FROM chat_message x
             JOIN message m ON m.id = x.message_id
             WHERE x.chat_id = chat.id AND m.state <> 'recently_deleted')
         WHERE id = ?1",
    )?;
    for chat in &touched.chats {
        chats.execute([chat])?;
    }
    let mut conversations = tx.prepare_cached(&format!(
        "UPDATE conversation SET last_message_at = {LAST_MESSAGE_AT} WHERE id = ?1"
    ))?;
    for conversation in &touched.conversations {
        conversations.execute([conversation])?;
    }
    Ok(())
}

/// Marks exactly the messages whose GUID is in `unread` as unread; returns the conversations whose
/// marks changed.
pub fn set_unread(
    tx: &Transaction,
    generation: i64,
    unread: &[String],
) -> Result<Vec<ConversationId>> {
    let guids = json(&unread);
    let mut touched = Touched::default();
    // `+` keeps the clear on the few unread rows instead of every message of the generation.
    for sql in [
        "UPDATE message SET unread = 0 WHERE unread = 1 AND +generation_id = ?1
           AND source_guid NOT IN (SELECT value FROM json_each(?2)) RETURNING id",
        "UPDATE message SET unread = 1 WHERE generation_id = ?1
           AND source_guid IN (SELECT value FROM json_each(?2)) AND unread = 0 RETURNING id",
    ] {
        let ids: Vec<i64> = tx
            .prepare_cached(sql)?
            .query_map(params![generation, guids], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for id in ids {
            touch(tx, id, &mut touched)?;
        }
    }
    Ok(touched
        .conversations
        .into_iter()
        .map(ConversationId)
        .collect())
}

/// `(rowid, (guid, hash))` of stored messages in `range`.
pub fn stored_hashes(
    tx: &Transaction,
    generation: i64,
    range: RangeInclusive<RowId>,
) -> Result<BTreeMap<RowId, (String, Vec<u8>)>> {
    Ok(tx
        .prepare_cached(
            "SELECT source_rowid, source_guid, source_hash FROM message
             WHERE generation_id = ?1 AND source_rowid BETWEEN ?2 AND ?3",
        )?
        .query_map(params![generation, range.start(), range.end()], |row| {
            Ok((row.get(0)?, (row.get(1)?, row.get(2)?)))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// The lowest row number of a message sent at or after `since`.
pub fn lowest_rowid_since(
    tx: &Transaction,
    generation: i64,
    since: UnixMs,
) -> Result<Option<RowId>> {
    Ok(tx
        .prepare_cached(
            "SELECT min(source_rowid) FROM message WHERE generation_id = ?1 AND sent_at >= ?2",
        )?
        .query_row(params![generation, since], |row| row.get(0))?)
}

// Reads.

pub fn contact_details(
    tx: &Transaction,
    participant: ParticipantId,
) -> std::result::Result<Option<crate::ContactDetails>, crate::StoreError> {
    let json: Option<String> = tx
        .query_row(
            "SELECT contact_details FROM participant WHERE id = ?1",
            [participant.0],
            |row| row.get(0),
        )
        .optional()
        .map_err(InfraError::from)?
        .ok_or(crate::StoreError::NotFound)?;
    json.map(|json| {
        serde_json::from_str(&json)
            .map_err(|_| InfraError::Sqlite(rusqlite::ErrorCode::DatabaseCorrupt).into())
    })
    .transpose()
}

/// The participant in columns `first..first + 3` (id, address, contact name), if any.
fn person(row: &Row, first: usize) -> rusqlite::Result<Option<Person>> {
    row.get::<_, Option<i64>>(first)?
        .map(|id| {
            Ok(Person {
                participant: ParticipantId(id),
                address: row.get(first + 1)?,
                name: row.get(first + 2)?,
            })
        })
        .transpose()
}

pub fn conversation_id(tx: &Transaction, key: &ConversationKey) -> Result<Option<ConversationId>> {
    Ok(tx
        .prepare_cached(
            "SELECT id FROM conversation WHERE generation_id = (SELECT id FROM source_generation) AND key = ?1",
        )?
        .query_row([&key.0], |row| Ok(ConversationId(row.get(0)?)))
        .optional()?)
}

/// The kind of a message's file, a MIME type or else a UTI, less a link preview's own data file.
const FILE_KIND: &str = "coalesce(nullif(a.mime_type, ''), a.uti) FROM attachment a
     WHERE a.message_id = m.id AND ifnull(a.name, '') NOT LIKE '%.pluginPayloadAttachment'";

/// The ids of the conversations holding a visible message `chat.db` marks unread, sent after the
/// conversation was last read here: `ConversationSummary::unread`. CROSS JOIN starts from the few
/// unread messages, never a long timeline, and the set is read once per statement.
const UNREAD_CONVERSATIONS: &str =
    "SELECT cm.conversation_id FROM message m CROSS JOIN conversation_message cm
     JOIN conversation uc ON uc.id = cm.conversation_id
     LEFT JOIN conversation_read ur ON ur.conversation_key = uc.key
     WHERE m.unread = 1 AND m.state = 'visible' AND cm.message_id = m.id
       AND (ur.read_at IS NULL OR m.sent_at > ur.read_at)";

/// `filter` as a sidebar page binds it: whether only unread conversations are listed, and the one kept.
fn filter_params(filter: SidebarFilter) -> (bool, Option<i64>) {
    match filter {
        SidebarFilter::All => (false, None),
        SidebarFilter::Unread { keep } => (true, keep.map(|id| id.0)),
    }
}

pub fn summary(tx: &Transaction, id: ConversationId) -> Result<Option<ConversationSummary>> {
    let head = tx
        .prepare_cached(&format!(
            "SELECT c.key, c.is_group, c.last_message_at, p.pinned_at IS NOT NULL,
                     c.id IN ({UNREAD_CONVERSATIONS})
                 FROM conversation c
                 LEFT JOIN conversation_pin p ON p.conversation_key = c.key WHERE c.id = ?1"
        ))?
        .query_row([id.0], |row| {
            Ok((
                ConversationKey(row.get(0)?),
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .optional()?;
    let Some((key, is_group, last_message_at, pinned, unread)) = head else {
        return Ok(None);
    };
    // Newest chat first, as search orders them for the same title.
    let chats: Vec<(Option<String>, String, Option<UnixMs>)> = tx
        .prepare_cached(
            "SELECT display_name, service, last_message_at FROM chat WHERE conversation_id = ?1
             ORDER BY last_message_at DESC, id DESC",
        )?
        .query_map([id.0], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let members: Vec<Person> = tx
        .prepare_cached(
            "SELECT DISTINCT p.id, p.address, p.contact_name FROM chat c
             JOIN chat_participant cp ON cp.chat_id = c.id JOIN participant p ON p.id = cp.participant_id
             WHERE c.conversation_id = ?1 ORDER BY p.id",
        )?
        .query_map([id.0], |row| Ok(person(row, 0)?.expect("joined participant")))?
        .collect::<rusqlite::Result<_>>()?;
    // The latest visible message with text, or with none that is an audio message.
    let preview: Option<Option<String>> = tx
        .prepare_cached(
            "SELECT m.body FROM conversation_message cm JOIN message m ON m.id = cm.message_id
             WHERE cm.conversation_id = ?1 AND m.state = 'visible' AND (m.body IS NOT NULL
                 OR EXISTS (SELECT 1 FROM attachment a WHERE a.message_id = m.id AND a.uti = ?2))
             ORDER BY cm.sent_at DESC, cm.message_id DESC LIMIT 1",
        )?
        .query_row(params![id.0, domain::AUDIO_MESSAGE_UTI], |row| row.get(0))
        .optional()?;
    // A tapback later than every message is the latest activity, and what the row says of it.
    let latest_message = chats.first().and_then(|chat| chat.2);
    let tapback = if last_message_at > latest_message {
        tx.prepare_cached(&format!(
            // CROSS JOIN starts from the tapbacks of that moment, never a long timeline.
            "SELECT r.kind, r.emoji, r.active, r.is_from_me, p.contact_name, p.address, m.body,
                 (SELECT {FILE_KIND} AND a.part = r.target_part),
                 (SELECT {FILE_KIND} ORDER BY a.part, a.id LIMIT 1)
             FROM reaction r
             CROSS JOIN message m ON m.generation_id = r.generation_id AND m.source_guid = r.target_message_guid
             CROSS JOIN conversation_message cm ON cm.message_id = m.id
             LEFT JOIN participant p ON p.id = r.sender_participant_id
             WHERE r.reacted_at = ?2 AND cm.conversation_id = ?1 AND m.state <> 'recently_deleted'
             ORDER BY r.source_rowid DESC LIMIT 1"
        ))?
        .query_row(params![id.0, last_message_at], |row| {
            // As Messages names who: the reader, a contact by first name, anyone else by address.
            let name: Option<String> = row.get(4)?;
            let name = name.as_deref().and_then(|name| name.split_whitespace().next());
            let address: Option<String> = row.get(5)?;
            let sender = (!row.get::<_, bool>(3)?).then(|| name.or(address.as_deref())).flatten();
            let target = domain::tapback_target(
                row.get::<_, Option<String>>(6)?.as_deref(),
                row.get::<_, Option<String>>(7)?.as_deref(),
                row.get::<_, Option<String>>(8)?.as_deref(),
            );
            let emoji: Option<String> = row.get(1)?;
            let (kind, active) = (kind(&row.get::<_, String>(0)?), row.get(2)?);
            Ok(domain::tapback_preview(sender, kind, emoji.as_deref(), active, &target))
        })
        .optional()?
    } else {
        None
    };
    let group_name = chats.iter().find_map(|(name, ..)| name.as_deref());
    let labels = members
        .iter()
        .map(|member| member.name.as_deref().unwrap_or(&member.address));
    let mut services = Vec::new();
    for (_, name, _) in &chats {
        let service = service(name.clone());
        if !services.contains(&service) {
            services.push(service);
        }
    }
    Ok(Some(ConversationSummary {
        id,
        title: domain::title(group_name, labels),
        key,
        members,
        is_group,
        services,
        last_message_at,
        preview: tapback.or(preview.map(|body| {
            body.map_or_else(
                || domain::AUDIO_MESSAGE_PREVIEW.into(),
                |body| domain::preview(&body),
            )
        })),
        pinned,
        unread,
    }))
}

/// Pinned conversations with a message after `(pinned_at, id)` that `filter` lists, oldest pin first: `(id, pinned_at)`.
pub fn pinned_page(
    tx: &Transaction,
    after: (UnixMs, i64),
    take: usize,
    filter: SidebarFilter,
) -> Result<Vec<(ConversationId, UnixMs)>> {
    let (unread, keep) = filter_params(filter);
    Ok(tx
        .prepare_cached(&format!(
            "SELECT c.id, p.pinned_at FROM conversation_pin p JOIN conversation c ON c.key = p.conversation_key
             WHERE c.generation_id = (SELECT id FROM source_generation) AND c.last_message_at IS NOT NULL
               AND (p.pinned_at, c.id) > (?1, ?2)
               AND (NOT ?4 OR c.id IS ?5 OR c.id IN ({UNREAD_CONVERSATIONS}))
             ORDER BY p.pinned_at, c.id LIMIT ?3"
        ))?
        .query_map(params![after.0, after.1, take as i64, unread, keep], |row| {
            Ok((ConversationId(row.get(0)?), row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Unpinned conversations with a message before `(last_message_at, id)` that `filter` lists, newest first.
pub fn recent_page(
    tx: &Transaction,
    before: (UnixMs, i64),
    take: usize,
    filter: SidebarFilter,
) -> Result<Vec<(ConversationId, UnixMs)>> {
    let (unread, keep) = filter_params(filter);
    Ok(tx
        .prepare_cached(&format!(
            "SELECT c.id, c.last_message_at FROM conversation c
             WHERE c.generation_id = (SELECT id FROM source_generation) AND c.last_message_at IS NOT NULL
               AND (c.last_message_at, c.id) < (?1, ?2)
               AND NOT EXISTS (SELECT 1 FROM conversation_pin p WHERE p.conversation_key = c.key)
               AND (NOT ?4 OR c.id IS ?5 OR c.id IN ({UNREAD_CONVERSATIONS}))
             ORDER BY c.last_message_at DESC, c.id DESC LIMIT ?3"
        ))?
        .query_map(params![before.0, before.1, take as i64, unread, keep], |row| {
            Ok((ConversationId(row.get(0)?), row.get(1)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

pub fn conversation_exists(tx: &Transaction, id: ConversationId) -> Result<bool> {
    Ok(tx
        .prepare_cached("SELECT 1 FROM conversation WHERE id = ?1")?
        .exists([id.0])?)
}

/// Timeline entries strictly older (newest first) or newer (oldest first) than `from`,
/// excluding Recently Deleted messages, and only those carrying `only` when given: `(sent_at, id)`.
pub fn timeline(
    tx: &Transaction,
    conversation: ConversationId,
    from: (UnixMs, i64),
    older: bool,
    only: Option<Shared>,
    take: usize,
) -> Result<Vec<(UnixMs, MessageId)>> {
    let (compare, order) = if older { ("<", "DESC") } else { (">", "") };
    let only = match only {
        None => "",
        Some(Shared::Photos) => {
            "AND EXISTS (SELECT 1 FROM attachment a WHERE a.message_id = cm.message_id
               AND (a.mime_type GLOB 'image/*' OR a.mime_type GLOB 'video/*'))"
        }
        Some(Shared::Links) => {
            "AND EXISTS (SELECT 1 FROM link l WHERE l.message_id = cm.message_id)"
        }
    };
    Ok(tx
        .prepare_cached(&format!(
            "SELECT cm.sent_at, cm.message_id FROM conversation_message cm
             JOIN message m ON m.id = cm.message_id
             WHERE cm.conversation_id = ?1 AND (cm.sent_at, cm.message_id) {compare} (?2, ?3)
               AND m.state <> 'recently_deleted' {only}
             ORDER BY cm.sent_at {order}, cm.message_id {order} LIMIT ?4"
        ))?
        .query_map(
            params![conversation.0, from.0, from.1, take as i64],
            |row| Ok((row.get(0)?, MessageId(row.get(1)?))),
        )?
        .collect::<rusqlite::Result<_>>()?)
}

/// The message's conversation (the lowest, when its chats span several) and `sent_at`.
pub fn position(tx: &Transaction, message: MessageId) -> Result<Option<(ConversationId, UnixMs)>> {
    Ok(tx
        .prepare_cached(
            "SELECT conversation_id, sent_at FROM conversation_message WHERE message_id = ?1
             ORDER BY conversation_id LIMIT 1",
        )?
        .query_row([message.0], |row| {
            Ok((ConversationId(row.get(0)?), row.get(1)?))
        })
        .optional()?)
}

/// Visible and unsent messages with `from <= sent_at < to`, oldest first, at most 10,000.
pub fn transcript(
    tx: &Transaction,
    conversation: ConversationId,
    from: UnixMs,
    to: UnixMs,
) -> Result<Vec<MessageId>> {
    Ok(tx
        .prepare_cached(
            "SELECT cm.message_id FROM conversation_message cm JOIN message m ON m.id = cm.message_id
             WHERE cm.conversation_id = ?1 AND cm.sent_at >= ?2 AND cm.sent_at < ?3
               AND m.state IN ('visible', 'unsent')
             ORDER BY cm.sent_at, cm.message_id LIMIT ?4",
        )?
        .query_map(params![conversation.0, from, to, TRANSCRIPT_LIMIT], |row| {
            Ok(MessageId(row.get(0)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// The message with `guid` and the replies to it that `conversation` shows, oldest first, excluding
/// Recently Deleted messages. Found by GUID: `+` keeps the planner off a scan of the conversation.
pub fn thread(
    tx: &Transaction,
    conversation: ConversationId,
    guid: &str,
) -> Result<Vec<MessageId>> {
    Ok(tx
        .prepare_cached(
            "SELECT cm.message_id FROM conversation_message cm JOIN message m ON m.id = cm.message_id
             WHERE m.id IN (SELECT id FROM message
                            WHERE generation_id = (SELECT id FROM source_generation) AND source_guid = ?2
                            UNION ALL
                            SELECT id FROM message
                            WHERE generation_id = (SELECT id FROM source_generation) AND reply_to_guid = ?2)
               AND +cm.conversation_id = ?1 AND m.state <> 'recently_deleted'
             ORDER BY cm.sent_at, cm.message_id",
        )?
        .query_map(params![conversation.0, guid], |row| {
            Ok(MessageId(row.get(0)?))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// Each message as shown in `conversation`.
pub fn messages(
    tx: &Transaction,
    conversation: ConversationId,
    ids: &[MessageId],
) -> Result<Vec<MessageView>> {
    ids.iter()
        .map(|id| message(tx, conversation, *id))
        .collect()
}

fn message(tx: &Transaction, conversation: ConversationId, id: MessageId) -> Result<MessageView> {
    let (mut view, generation, reply_to) = tx
        .prepare_cached(
            "SELECT m.source_guid, m.is_from_me, m.service, m.sent_at, m.delivered_at, m.read_at,
                    m.edited_at, m.state, m.body, m.event_json, m.generation_id, m.reply_to_guid,
                    p.id, p.address, p.contact_name, m.mentions
             FROM message m LEFT JOIN participant p ON p.id = m.sender_participant_id WHERE m.id = ?1",
        )?
        .query_row([id.0], |row| {
            let view = MessageView {
                id,
                guid: row.get(0)?,
                conversation,
                from_me: row.get(1)?,
                service: service(row.get(2)?),
                sent_at: row.get(3)?,
                delivered_at: row.get(4)?,
                read_at: row.get(5)?,
                edited_at: row.get(6)?,
                state: state(&row.get::<_, String>(7)?),
                body: row.get(8)?,
                event: row
                    .get::<_, Option<String>>(9)?
                    .and_then(|json| serde_json::from_str(&json).ok()),
                sender: person(row, 12)?,
                reply_to: None,
                replies: 0,
                reactions: Vec::new(),
                attachments: Vec::new(),
                links: Vec::new(),
                mentions: row
                    .get::<_, Option<String>>(15)?
                    .and_then(|json| serde_json::from_str(&json).ok())
                    .unwrap_or_default(),
            };
            Ok((view, row.get::<_, i64>(10)?, row.get::<_, Option<String>>(11)?))
        })?;
    view.replies = tx
        .prepare_cached(
            "SELECT count(*) FROM message
             WHERE generation_id = ?1 AND reply_to_guid = ?2 AND state <> 'recently_deleted'",
        )?
        .query_row(
            params![generation, reply_to.as_ref().unwrap_or(&view.guid)],
            |row| row.get(0),
        )?;
    view.reply_to = reply_to
        .map(|guid| {
            let target: Option<(i64, Option<String>)> = tx
                .prepare_cached(
                    "SELECT id, CASE WHEN state <> 'unsent' THEN body END FROM message
                     WHERE generation_id = ?1 AND source_guid = ?2",
                )?
                .query_row(params![generation, guid], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .optional()?;
            Ok::<_, InfraError>(ReplyRef {
                guid,
                message: target.as_ref().map(|(id, _)| MessageId(*id)),
                preview: target
                    .and_then(|(_, body)| body)
                    .as_deref()
                    .map(domain::preview),
            })
        })
        .transpose()?;
    view.reactions = tx
        .prepare_cached(
            "SELECT r.target_part, r.kind, r.emoji, r.is_from_me, p.id, p.address, p.contact_name
             FROM reaction r LEFT JOIN participant p ON p.id = r.sender_participant_id
             WHERE r.generation_id = ?1 AND r.target_message_guid = ?2 AND r.active = 1
             ORDER BY r.target_part, r.source_rowid",
        )?
        .query_map(params![generation, view.guid], |row| {
            Ok(ReactionView {
                part: row.get(0)?,
                kind: kind(&row.get::<_, String>(1)?),
                emoji: row.get(2)?,
                from_me: row.get(3)?,
                sender: person(row, 4)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    view.attachments = tx
        .prepare_cached(
            "SELECT id, part, name, mime_type, uti, total_bytes, availability FROM attachment
             WHERE message_id = ?1 ORDER BY part, id",
        )?
        .query_map([id.0], |row| {
            Ok(AttachmentView {
                id: AttachmentId(row.get(0)?),
                part: row.get(1)?,
                name: row.get(2)?,
                mime_type: row.get(3)?,
                uti: row.get(4)?,
                total_bytes: row.get::<_, Option<i64>>(5)?.map(|bytes| bytes as u64),
                availability: availability(&row.get::<_, String>(6)?),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    view.links = tx
        .prepare_cached(
            "SELECT id, part, url, domain, title, site_name FROM link WHERE message_id = ?1 ORDER BY part",
        )?
        .query_map([id.0], |row| {
            Ok(LinkView {
                id: LinkId(row.get(0)?),
                part: row.get(1)?,
                url: row.get(2)?,
                domain: row.get(3)?,
                title: row.get(4)?,
                site_name: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(view)
}

/// The conversation's iMessage chat if it has one, else its chat with the latest message.
pub fn send_target(tx: &Transaction, key: &ConversationKey) -> Result<Option<SendTarget>> {
    let chat: Option<(i64, i64, String, String, bool)> = tx
        .prepare_cached(
            "SELECT c.id, c.generation_id, c.source_guid, c.service, c.is_group FROM chat c
             JOIN conversation v ON v.id = c.conversation_id
             WHERE v.generation_id = (SELECT id FROM source_generation) AND v.key = ?1
             ORDER BY c.service = 'iMessage' DESC, c.last_message_at DESC, c.id DESC LIMIT 1",
        )?
        .query_row([&key.0], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .optional()?;
    let Some((chat, generation, chat_guid, name, is_group)) = chat else {
        return Ok(None);
    };
    let recipients = tx
        .prepare_cached(
            "SELECT p.address FROM chat_participant cp JOIN participant p ON p.id = cp.participant_id
             WHERE cp.chat_id = ?1 ORDER BY p.address",
        )?
        .query_map([chat], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(SendTarget {
        generation,
        chat_guid,
        service: service(name),
        is_group,
        recipients,
    }))
}

/// The user's visible messages in the conversation with `from <= sent_at <= to`, oldest first.
pub fn sent_messages(
    tx: &Transaction,
    conversation: ConversationId,
    from: UnixMs,
    to: UnixMs,
) -> Result<Vec<SentMessage>> {
    Ok(tx
        .prepare_cached(
            "SELECT m.source_guid, ifnull(m.body, ''), m.sent_at,
                    (SELECT json_group_array(ifnull(a.name, '') ORDER BY a.part, a.id)
                     FROM attachment a WHERE a.message_id = m.id)
             FROM conversation_message cm
             JOIN message m ON m.id = cm.message_id
             WHERE cm.conversation_id = ?1 AND cm.sent_at BETWEEN ?2 AND ?3
               AND m.is_from_me = 1 AND m.state = 'visible' AND m.kind = 'message'
             ORDER BY cm.sent_at, cm.message_id",
        )?
        .query_map(params![conversation.0, from, to], |row| {
            Ok(SentMessage {
                guid: row.get(0)?,
                body: row.get(1)?,
                sent_at: row.get(2)?,
                attachments: serde_json::from_str(&row.get::<_, String>(3)?).unwrap_or_default(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// The conversation of the current generation's message `guid`; `None` when there is no such message.
pub fn conversation_of(tx: &Transaction, guid: &str) -> Result<Option<ConversationId>> {
    Ok(tx
        .prepare_cached(
            "SELECT cm.conversation_id FROM message m
             JOIN conversation_message cm ON cm.message_id = m.id
             WHERE m.generation_id = (SELECT id FROM source_generation) AND m.source_guid = ?1
             ORDER BY cm.conversation_id LIMIT 1",
        )?
        .query_row([guid], |row| Ok(ConversationId(row.get(0)?)))
        .optional()?)
}

/// The GUID and time of the conversation's newest visible message that `chat.db` marks unread.
pub fn newest_unread(
    tx: &Transaction,
    conversation: ConversationId,
) -> Result<Option<(String, UnixMs)>> {
    Ok(tx
        .prepare_cached(
            // CROSS JOIN starts from the few unread messages, never a long timeline.
            "SELECT m.source_guid, cm.sent_at FROM message m CROSS JOIN conversation_message cm
             WHERE m.unread = 1 AND m.state = 'visible' AND cm.message_id = m.id
               AND cm.conversation_id = ?1
             ORDER BY cm.sent_at DESC, cm.message_id DESC LIMIT 1",
        )?
        .query_row([conversation.0], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?)
}

/// Coverage counts over the current generation.
pub struct Counts {
    pub messages: u64,
    pub earliest: Option<UnixMs>,
    pub latest: Option<UnixMs>,
    pub decode_failures: u64,
    pub attachments_unavailable: u64,
}

pub fn counts(tx: &Transaction) -> Result<Counts> {
    Ok(tx.query_row(
        "SELECT (SELECT count(*) FROM message), (SELECT min(sent_at) FROM message),
                (SELECT max(sent_at) FROM message), (SELECT count(*) FROM decode_failure),
                (SELECT count(*) FROM attachment WHERE availability <> 'available')",
        [],
        |row| {
            Ok(Counts {
                messages: row.get::<_, i64>(0)? as u64,
                earliest: row.get(1)?,
                latest: row.get(2)?,
                decode_failures: row.get::<_, i64>(3)? as u64,
                attachments_unavailable: row.get::<_, i64>(4)? as u64,
            })
        },
    )?)
}

/// Keeps the original `pinned_at` when already pinned.
pub fn pin(tx: &Transaction, key: &ConversationKey, now: UnixMs) -> Result<()> {
    tx.execute(
        "INSERT INTO conversation_pin VALUES (?1, ?2) ON CONFLICT DO NOTHING",
        params![key.0, now],
    )?;
    Ok(())
}

pub fn unpin(tx: &Transaction, key: &ConversationKey) -> Result<()> {
    tx.execute(
        "DELETE FROM conversation_pin WHERE conversation_key = ?1",
        [&key.0],
    )?;
    Ok(())
}

/// Returns the newest message newly read here. A stale timeline must not clear a newer arrival;
/// repeated focus events must not request the same mark while Messages still shows it unread.
pub fn mark_read(
    tx: &Transaction,
    id: ConversationId,
    through: UnixMs,
) -> Result<Option<(String, UnixMs)>> {
    let Some((guid, at)) = newest_unread(tx, id)? else {
        return Ok(None);
    };
    if at > through {
        return Ok(None);
    }
    let changed = tx.execute(
        "INSERT INTO conversation_read SELECT key, min(last_message_at, ?2) FROM conversation
         WHERE id = ?1 AND last_message_at IS NOT NULL
         ON CONFLICT DO UPDATE SET read_at = excluded.read_at WHERE read_at < ?3",
        params![id.0, through, at],
    )?;
    Ok((changed != 0).then_some((guid, at)))
}

pub fn attachment_file(tx: &Transaction, id: AttachmentId) -> Result<Option<AttachmentFile>> {
    Ok(tx
        .prepare_cached(
            "SELECT source_guid, path, name, mime_type, uti, availability FROM attachment WHERE id = ?1",
        )?
        .query_row([id.0], |row| {
            Ok(AttachmentFile {
                id,
                guid: row.get(0)?,
                path: row.get::<_, Option<String>>(1)?.map(PathBuf::from),
                name: row.get(2)?,
                mime_type: row.get(3)?,
                uti: row.get(4)?,
                availability: availability(&row.get::<_, String>(5)?),
            })
        })
        .optional()?)
}

pub fn link_url(tx: &Transaction, id: LinkId) -> Result<Option<String>> {
    Ok(tx
        .prepare_cached("SELECT url FROM link WHERE id = ?1")?
        .query_row([id.0], |row| row.get(0))
        .optional()?)
}

/// Stores a changed availability and returns the attachment's conversations.
pub fn set_availability(
    tx: &Transaction,
    id: AttachmentId,
    availability: Availability,
) -> Result<Vec<ConversationId>> {
    tx.execute(
        "UPDATE attachment SET availability = ?2 WHERE id = ?1",
        params![id.0, availability_name(availability)],
    )?;
    Ok(tx
        .prepare_cached(
            "SELECT cm.conversation_id FROM attachment a
             JOIN conversation_message cm ON cm.message_id = a.message_id WHERE a.id = ?1",
        )?
        .query_map([id.0], |row| Ok(ConversationId(row.get(0)?)))?
        .collect::<rusqlite::Result<_>>()?)
}
