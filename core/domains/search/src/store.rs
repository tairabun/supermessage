//! The only SQL against search's tables, and its reads of message-store's tables.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Transaction, params, params_from_iter, types::Value};
use sm_ids::{AttachmentId, ConversationId, LinkId, MessageId, ParticipantId, UnixMs};
use sm_infra::InfraError;

use crate::{
    api::{DocumentKind, FilterTarget, IndexChange, LinkText, SavedSearch, Sort},
    domain::parse::{Conversation, Directory, Person, Query},
};

type Result<T> = std::result::Result<T, InfraError>;

const KINDS: [DocumentKind; 3] = [
    DocumentKind::MessageText,
    DocumentKind::Link,
    DocumentKind::AttachmentName,
];

/// Relevance: bm25 times a weight per matched field (body > link title > URL > attachment name),
/// times a recency boost of up to 25% that halves after 30 days.
const RELEVANCE: &str = " ORDER BY min(hit.score * CASE WHEN hit.url THEN 0.5 \
    WHEN d.kind = 'message_text' THEN 1.0 WHEN d.kind = 'link' THEN 0.75 ELSE 0.25 END) \
    * (1.0 + 0.25 / (1.0 + max(0, ? - m.sent_at) / 2592000000.0)), d.id";

fn kind_name(kind: DocumentKind) -> &'static str {
    match kind {
        DocumentKind::MessageText => "message_text",
        DocumentKind::Link => "link",
        DocumentKind::AttachmentName => "attachment_name",
    }
}

fn kind_from(name: &str) -> DocumentKind {
    match name {
        "message_text" => DocumentKind::MessageText,
        "link" => DocumentKind::Link,
        _ => DocumentKind::AttachmentName,
    }
}

/// The message-store row a document indexes.
#[derive(Clone, Copy)]
pub enum Source {
    MessageText(MessageId),
    Link(LinkId, MessageId),
    AttachmentName(AttachmentId, MessageId),
}

impl Source {
    /// `(kind, message_id, link_id, attachment_id)`
    fn columns(self) -> (&'static str, i64, Option<i64>, Option<i64>) {
        match self {
            Source::MessageText(message) => ("message_text", message.0, None, None),
            Source::Link(link, message) => ("link", message.0, Some(link.0), None),
            Source::AttachmentName(attachment, message) => {
                ("attachment_name", message.0, None, Some(attachment.0))
            }
        }
    }
}

pub fn put_document(
    tx: &Transaction,
    source: Source,
    tokens: &str,
    url: Option<&str>,
) -> Result<()> {
    let id: i64 = tx
        .prepare_cached(
            "INSERT INTO search_document (kind, message_id, link_id, attachment_id) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (message_id) WHERE kind = 'message_text' DO UPDATE SET message_id = excluded.message_id
             ON CONFLICT (link_id) WHERE link_id IS NOT NULL DO UPDATE SET message_id = excluded.message_id
             ON CONFLICT (attachment_id) WHERE attachment_id IS NOT NULL DO UPDATE SET message_id = excluded.message_id
             RETURNING id",
        )?
        .query_row(source.columns(), |row| row.get(0))?;
    tx.prepare_cached("DELETE FROM search_text WHERE rowid = ?1")?
        .execute([id])?;
    tx.prepare_cached("INSERT INTO search_text (rowid, tokens) VALUES (?1, ?2)")?
        .execute(params![id, tokens])?;
    tx.prepare_cached("DELETE FROM search_url WHERE rowid = ?1")?
        .execute([id])?;
    if let Some(url) = url {
        tx.prepare_cached("INSERT INTO search_url (rowid, url) VALUES (?1, ?2)")?
            .execute(params![id, url])?;
    }
    Ok(())
}

/// The `search_document_deindex` trigger removes the index rows.
pub fn is_unsent(tx: &Transaction, message: MessageId) -> Result<bool> {
    Ok(tx
        .prepare_cached("SELECT 1 FROM message WHERE id = ?1 AND state = 'unsent'")?
        .exists([message.0])?)
}

pub fn delete_message_documents(tx: &Transaction, message: MessageId) -> Result<()> {
    tx.prepare_cached("DELETE FROM search_document WHERE message_id = ?1")?
        .execute([message.0])?;
    Ok(())
}

pub fn delete_document(tx: &Transaction, source: Source) -> Result<()> {
    tx.prepare_cached(
        "DELETE FROM search_document WHERE kind = ?1 AND message_id = ?2 AND link_id IS ?3 AND attachment_id IS ?4",
    )?
    .execute(source.columns())?;
    Ok(())
}

/// Adds a row for each kind without one: complete at `version` when there are no messages, else at
/// version 0, so the rebuild indexes the messages that exist.
pub fn init_index_state(tx: &Transaction, version: i64, now: UnixMs) -> Result<()> {
    let empty = !tx.query_row("SELECT EXISTS (SELECT 1 FROM message)", [], |row| {
        row.get::<_, bool>(0)
    })?;
    let (version, completed_at) = if empty {
        (version, Some(now))
    } else {
        (0, None)
    };
    let mut insert = tx.prepare_cached(
        "INSERT INTO search_index_state (kind, version, completed_at) VALUES (?1, ?2, ?3) ON CONFLICT (kind) DO NOTHING",
    )?;
    for kind in KINDS {
        insert.execute(params![kind_name(kind), version, completed_at])?;
    }
    Ok(())
}

/// Marks every kind stored at an older version as building and returns them.
pub fn start_stale_rebuilds(tx: &Transaction, version: i64) -> Result<Vec<DocumentKind>> {
    let mut kinds: Vec<DocumentKind> = tx
        .prepare(
            "UPDATE search_index_state SET completed_at = NULL WHERE version < ?1 RETURNING kind",
        )?
        .query_map([version], |row| Ok(kind_from(&row.get::<_, String>(0)?)))?
        .collect::<rusqlite::Result<_>>()?;
    kinds.sort_by_key(|kind| KINDS.iter().position(|k| k == kind));
    Ok(kinds)
}

pub fn finish_rebuild(
    tx: &Transaction,
    kind: DocumentKind,
    version: i64,
    now: UnixMs,
) -> Result<()> {
    tx.execute(
        "UPDATE search_index_state SET version = ?2, completed_at = ?3 WHERE kind = ?1",
        params![kind_name(kind), version, now],
    )?;
    Ok(())
}

pub fn message_count(tx: &Transaction) -> Result<u64> {
    let count: i64 = tx.query_row("SELECT count(*) FROM message", [], |row| row.get(0))?;
    Ok(count as u64)
}

pub fn message_ids_after(tx: &Transaction, after: i64, limit: usize) -> Result<Vec<i64>> {
    Ok(tx
        .prepare_cached("SELECT id FROM message WHERE id > ?1 ORDER BY id LIMIT ?2")?
        .query_map(params![after, limit as i64], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}

/// The current text of every `kind` document for messages `first..=last`, as message-store
/// would index it: unsent and event messages have no text, and an unnamed attachment no name.
pub fn source_changes(
    tx: &Transaction,
    kind: DocumentKind,
    first: i64,
    last: i64,
) -> Result<Vec<IndexChange>> {
    let range = [first, last];
    let changes: rusqlite::Result<Vec<IndexChange>> = match kind {
        DocumentKind::MessageText => tx
            .prepare_cached("SELECT id, CASE WHEN state <> 'unsent' THEN body END FROM message WHERE id BETWEEN ?1 AND ?2")?
            .query_map(range, |row| {
                Ok(IndexChange::MessageText {
                    message: MessageId(row.get(0)?),
                    text: row.get(1)?,
                })
            })?
            .collect(),
        DocumentKind::Link => tx
            .prepare_cached(
                "SELECT id, message_id, url, domain, title, site_name FROM link WHERE message_id BETWEEN ?1 AND ?2",
            )?
            .query_map(range, |row| {
                Ok(IndexChange::Link {
                    link: LinkId(row.get(0)?),
                    message: MessageId(row.get(1)?),
                    text: Some(LinkText {
                        url: row.get(2)?,
                        domain: row.get(3)?,
                        title: row.get(4)?,
                        site_name: row.get(5)?,
                    }),
                })
            })?
            .collect(),
        DocumentKind::AttachmentName => tx
            .prepare_cached("SELECT id, message_id, name FROM attachment WHERE message_id BETWEEN ?1 AND ?2")?
            .query_map(range, |row| {
                Ok(IndexChange::AttachmentName {
                    attachment: AttachmentId(row.get(0)?),
                    message: MessageId(row.get(1)?),
                    name: row.get(2)?,
                })
            })?
            .collect(),
    };
    Ok(changes?)
}

/// Every participant, and every conversation with its title and members.
pub fn directory(tx: &Transaction) -> Result<Directory> {
    let people = tx
        .prepare("SELECT id, contact_name, address FROM participant ORDER BY id")?
        .query_map([], |row| {
            Ok(Person {
                id: ParticipantId(row.get(0)?),
                name: row.get(1)?,
                address: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Directory {
        people,
        conversations: conversations(tx, None)?,
    })
}

/// Conversations (one, or all) newest first, as message-store titles them: the newest group name,
/// else each distinct member name (or address) joined with ", ".
pub fn conversations(tx: &Transaction, only: Option<ConversationId>) -> Result<Vec<Conversation>> {
    let mut statement = tx.prepare_cached(
        "SELECT c.conversation_id, c.display_name, p.id, coalesce(p.contact_name, p.address)
         FROM chat c
         JOIN conversation v ON v.id = c.conversation_id
         LEFT JOIN chat_participant cp ON cp.chat_id = c.id
         LEFT JOIN participant p ON p.id = cp.participant_id
         WHERE ?1 IS NULL OR c.conversation_id = ?1
         ORDER BY v.last_message_at DESC, c.conversation_id DESC, c.last_message_at DESC, c.id DESC",
    )?;
    let mut rows = statement.query([only.map(|id| id.0)])?;
    let mut grouped: Vec<(ConversationId, Option<String>, BTreeMap<i64, String>)> = Vec::new();
    while let Some(row) = rows.next()? {
        let id = ConversationId(row.get(0)?);
        if grouped.last().is_none_or(|last| last.0 != id) {
            grouped.push((id, None, BTreeMap::new()));
        }
        let Some((_, name, members)) = grouped.last_mut() else {
            continue;
        };
        if name.is_none() {
            *name = row
                .get::<_, Option<String>>(1)?
                .filter(|name| !name.is_empty());
        }
        if let Some(member) = row.get::<_, Option<i64>>(2)? {
            members.insert(member, row.get(3)?);
        }
    }
    Ok(grouped
        .into_iter()
        .map(|(id, name, members)| {
            let mut labels: Vec<String> = Vec::new();
            for label in members.into_values() {
                if !labels.contains(&label) {
                    labels.push(label);
                }
            }
            let members = labels.join(", ");
            Conversation {
                id,
                title: name.unwrap_or_else(|| members.clone()),
                members,
            }
        })
        .collect())
}

/// Every matching document id, in `sort` order, ties by document id: one query whose user text
/// reaches SQLite only as bound parameters.
pub fn matching_ids(
    tx: &Transaction,
    query: &Query,
    sort: Sort,
    now: UnixMs,
) -> Result<Vec<(i64, MessageId)>> {
    let mut sql = String::new();
    let mut values: Vec<Value> = Vec::new();
    let text = query.text_match();
    if let Some(text) = &text {
        sql += "WITH hit (id, score, url) AS MATERIALIZED (\
                SELECT rowid, bm25(search_text), 0 FROM search_text WHERE search_text MATCH ?";
        values.push(text.clone().into());
        if let Some(url) = query.url_match() {
            sql += " UNION ALL SELECT rowid, bm25(search_url), 1 FROM search_url WHERE search_url MATCH ?";
            values.push(url.into());
        }
        sql += ") SELECT d.id, d.message_id FROM hit JOIN search_document d ON d.id = hit.id";
    } else {
        sql += "SELECT d.id, d.message_id FROM search_document d";
    }
    sql += " JOIN message m ON m.id = d.message_id WHERE 1";
    for target in &query.from {
        match target {
            FilterTarget::Me => sql += " AND m.is_from_me = 1",
            FilterTarget::Participant(id) => {
                sql += " AND m.is_from_me = 0 AND m.sender_participant_id = ?";
                values.push(id.0.into());
            }
            FilterTarget::Conversation(_) => sql += " AND 0",
        }
    }
    for conversation in &query.conversations {
        sql += " AND EXISTS (SELECT 1 FROM conversation_message cm WHERE cm.message_id = m.id AND cm.conversation_id = ?)";
        values.push(conversation.0.into());
    }
    if let Some(after) = query.after {
        sql += " AND m.sent_at >= ?";
        values.push(after.into());
    }
    if let Some(before) = query.before {
        sql += " AND m.sent_at < ?";
        values.push(before.into());
    }
    if query.has_link {
        sql += " AND EXISTS (SELECT 1 FROM link l WHERE l.message_id = m.id)";
    }
    if query.has_attachment {
        sql += " AND EXISTS (SELECT 1 FROM attachment a WHERE a.message_id = m.id)";
    }
    for domain in &query.domains {
        sql += " AND EXISTS (SELECT 1 FROM link l WHERE l.message_id = m.id AND l.domain = ?)";
        values.push(domain.clone().into());
    }
    if text.is_some() {
        sql += " GROUP BY d.id";
    }
    match sort {
        Sort::Relevance if text.is_some() => {
            sql += RELEVANCE;
            values.push(now.into());
        }
        Sort::Relevance | Sort::Newest => sql += " ORDER BY m.sent_at DESC, d.id",
        Sort::Oldest => sql += " ORDER BY m.sent_at, d.id",
    }
    Ok(tx
        .prepare(&sql)?
        .query_map(params_from_iter(values), |row| {
            Ok((row.get(0)?, MessageId(row.get(1)?)))
        })?
        .collect::<rusqlite::Result<_>>()?)
}

/// A document with what its hit shows, read from message-store's tables.
pub struct DocumentRow {
    pub kind: DocumentKind,
    pub message: MessageId,
    pub conversation: ConversationId,
    pub sender: Option<String>,
    pub from_me: bool,
    pub sent_at: UnixMs,
    pub recently_deleted: bool,
    pub body: Option<String>,
    pub link: Option<LinkText>,
    pub attachment_name: Option<String>,
}

/// `None` when the document is gone or its id now names a document of another message.
pub fn document(
    tx: &Transaction,
    id: i64,
    message: MessageId,
    prefer: Option<ConversationId>,
) -> Result<Option<DocumentRow>> {
    Ok(tx
        .prepare_cached(
            "SELECT d.kind, d.message_id, cm.conversation_id, coalesce(p.contact_name, p.address),
                    m.is_from_me, m.sent_at, m.state = 'recently_deleted', m.body,
                    l.url, l.domain, l.title, l.site_name, a.name
             FROM search_document d
             JOIN message m ON m.id = d.message_id
             JOIN conversation_message cm ON cm.message_id = m.id
             LEFT JOIN participant p ON p.id = m.sender_participant_id
             LEFT JOIN link l ON l.id = d.link_id
             LEFT JOIN attachment a ON a.id = d.attachment_id
             WHERE d.id = ?1 AND d.message_id = ?2
             ORDER BY cm.conversation_id IS ?3 DESC, cm.conversation_id
             LIMIT 1",
        )?
        .query_row(params![id, message.0, prefer.map(|c| c.0)], |row| {
            let url: Option<String> = row.get(8)?;
            Ok(DocumentRow {
                kind: kind_from(&row.get::<_, String>(0)?),
                message: MessageId(row.get(1)?),
                conversation: ConversationId(row.get(2)?),
                sender: row.get(3)?,
                from_me: row.get(4)?,
                sent_at: row.get(5)?,
                recently_deleted: row.get(6)?,
                body: row.get(7)?,
                link: url
                    .map(|url| {
                        Ok::<_, rusqlite::Error>(LinkText {
                            url,
                            domain: row.get(9)?,
                            title: row.get(10)?,
                            site_name: row.get(11)?,
                        })
                    })
                    .transpose()?,
                attachment_name: row.get(12)?,
            })
        })
        .optional()?)
}

/// Whether an indexed term starts with `prefix`: the first term at or after it, in term order.
pub fn vocab_has_prefix(tx: &Transaction, prefix: &str) -> Result<bool> {
    let first: Option<String> = tx
        .prepare_cached("SELECT term FROM search_vocab WHERE term >= ?1 LIMIT 1")?
        .query_row([prefix], |row| row.get(0))
        .optional()?;
    Ok(first.is_some_and(|term| term.starts_with(prefix)))
}

/// Calls `f(term, document count)` for indexed terms starting with `first` (or all terms), in
/// term order, until it returns `false`.
pub fn scan_vocab(
    tx: &Transaction,
    first: Option<char>,
    mut f: impl FnMut(&str, i64) -> bool,
) -> Result<()> {
    let (low, high) = match first {
        Some(first) => (first, char::from_u32(first as u32 + 1).unwrap_or(char::MAX)),
        None => ('\0', char::MAX),
    };
    let mut statement =
        tx.prepare_cached("SELECT term, doc FROM search_vocab WHERE term >= ?1 AND term < ?2")?;
    let mut rows = statement.query([low.to_string(), high.to_string()])?;
    while let Some(row) = rows.next()? {
        if !f(&row.get::<_, String>(0)?, row.get(1)?) {
            break;
        }
    }
    Ok(())
}

pub fn saved_searches(tx: &Transaction) -> Result<Vec<SavedSearch>> {
    Ok(tx
        .prepare("SELECT id, name, query, created_at FROM saved_search ORDER BY name, id")?
        .query_map([], saved_search)?
        .collect::<rusqlite::Result<_>>()?)
}

/// Fails with a `ConstraintViolation` when the name is taken.
pub fn insert_saved_search(
    tx: &Transaction,
    name: &str,
    text: &str,
    now: UnixMs,
) -> Result<SavedSearch> {
    Ok(tx.query_row(
        "INSERT INTO saved_search (name, query, created_at) VALUES (?1, ?2, ?3) RETURNING id, name, query, created_at",
        params![name, text, now],
        saved_search,
    )?)
}

/// The number of rows deleted.
pub fn delete_saved_search(tx: &Transaction, id: i64) -> Result<usize> {
    Ok(tx.execute("DELETE FROM saved_search WHERE id = ?1", [id])?)
}

fn saved_search(row: &rusqlite::Row) -> rusqlite::Result<SavedSearch> {
    Ok(SavedSearch {
        id: row.get(0)?,
        name: row.get(1)?,
        text: row.get(2)?,
        created_at: row.get(3)?,
    })
}
