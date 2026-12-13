use std::{
    collections::{HashMap, hash_map::Entry},
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use rusqlite::Transaction;
use sm_ids::{ConversationId, MessageId, UnixMs};
use sm_infra::{Bus, Db, InfraError, StopToken};
use strsim::osa_distance;

use crate::{
    api::{
        ConversationHit, DocumentKind, IndexChange, MatchedField, SearchEvent, SearchHit,
        SessionId, Suggestion,
    },
    domain::{
        normalize::{VERSION, fold, normalize},
        parse::Term,
        snippet::{Field, all_match, snippet},
    },
    store::{self, Source},
};

const SESSION_TTL: Duration = Duration::from_secs(10 * 60);
const MAX_SESSIONS: usize = 8;
const REBUILD_BATCH: usize = 1000;
const MAX_EDITS: usize = 2;
const SUGGESTIONS_PER_WORD: usize = 3;
const MAX_CONVERSATIONS: usize = 10;
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(60);

pub fn now_ms() -> UnixMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as UnixMs)
}

/// Every matching document of one `retrieve`, in rank order, with the message it indexed when the
/// session started (so a reused document id is not mistaken for the original), the terms its
/// snippets highlight, and the `in:` conversation its hits report.
pub struct Results {
    pub ids: Vec<(i64, MessageId)>,
    pub terms: Vec<Term>,
    pub conversation: Option<ConversationId>,
}

/// Result sessions: each lives `SESSION_TTL` after its last use, and at most `MAX_SESSIONS` exist,
/// the least recently used evicted first.
pub struct Sessions {
    /// Distinguishes this process's ids from an earlier launch's.
    epoch: UnixMs,
    next: u64,
    live: HashMap<SessionId, (Arc<Results>, Instant)>,
}

impl Sessions {
    pub fn new(epoch: UnixMs) -> Sessions {
        Sessions {
            epoch,
            next: 0,
            live: HashMap::new(),
        }
    }

    pub fn insert(&mut self, results: Results, now: Instant) -> (SessionId, Arc<Results>) {
        self.expire(now);
        if self.live.len() >= MAX_SESSIONS
            && let Some(oldest) = self
                .live
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(id, _)| id.clone())
        {
            self.live.remove(&oldest);
        }
        self.next += 1;
        let id = SessionId(format!("{:x}-{}", self.epoch, self.next));
        let results = Arc::new(results);
        self.live.insert(id.clone(), (results.clone(), now));
        (id, results)
    }

    pub fn get(&mut self, id: &SessionId, now: Instant) -> Option<Arc<Results>> {
        self.expire(now);
        let (results, used) = self.live.get_mut(id)?;
        *used = now;
        Some(results.clone())
    }

    pub fn clear(&mut self) {
        self.live.clear();
    }

    fn expire(&mut self, now: Instant) {
        self.live
            .retain(|_, (_, used)| now.duration_since(*used) < SESSION_TTL);
    }
}

/// Applies message-store's changes inside its transaction: `Some` upserts the document and its
/// normalized index rows, `None` deletes the document (and, by trigger, its index rows).
/// An unsent message has no documents, whatever the change says.
pub fn index(tx: &Transaction, changes: &[IndexChange]) -> Result<(), InfraError> {
    for change in changes {
        let (IndexChange::MessageText { message, .. }
        | IndexChange::Link { message, .. }
        | IndexChange::AttachmentName { message, .. }) = change;
        if store::is_unsent(tx, *message)? {
            store::delete_message_documents(tx, *message)?;
            continue;
        }
        match change {
            IndexChange::MessageText { message, text } => {
                let source = Source::MessageText(*message);
                match text {
                    Some(text) => store::put_document(tx, source, &normalize(text), None)?,
                    None => store::delete_document(tx, source)?,
                }
            }
            IndexChange::Link {
                link,
                message,
                text,
            } => {
                let source = Source::Link(*link, *message);
                match text {
                    Some(text) => {
                        let fields = [
                            text.title.as_deref(),
                            text.site_name.as_deref(),
                            Some(&text.domain),
                        ];
                        let tokens = fields.into_iter().flatten().collect::<Vec<_>>().join("\n");
                        store::put_document(
                            tx,
                            source,
                            &normalize(&tokens),
                            Some(&normalize(&text.url)),
                        )?
                    }
                    None => store::delete_document(tx, source)?,
                }
            }
            IndexChange::AttachmentName {
                attachment,
                message,
                name,
            } => {
                let source = Source::AttachmentName(*attachment, *message);
                match name {
                    Some(name) => store::put_document(tx, source, &normalize(name), None)?,
                    None => store::delete_document(tx, source)?,
                }
            }
        }
    }
    Ok(())
}

/// The `search-rebuild` worker: records each missing kind at the current version (complete when
/// there are no messages, else to be rebuilt), then re-indexes each older kind from message-store
/// tables, 1000 messages per write transaction. A failed step is retried with backoff from the
/// last committed batch until it succeeds or the worker stops.
pub fn rebuild(db: &Db, bus: &Bus<SearchEvent>, commands: &Receiver<()>, stop: &StopToken) {
    let now = now_ms();
    let Some(stale) = retry(commands, || {
        db.write(move |tx| {
            store::init_index_state(tx, VERSION, now)?;
            store::start_stale_rebuilds(tx, VERSION)
        })
    }) else {
        return;
    };
    for kind in stale {
        let Some(total) = retry(commands, || db.read(store::message_count)) else {
            return;
        };
        let (mut done, mut after) = (0, 0);
        loop {
            if stop.is_stopped() {
                return;
            }
            let Some((count, last)) = retry(commands, || {
                db.write(move |tx| rebuild_batch(tx, kind, after))
            }) else {
                return;
            };
            done += count as u64;
            after = last;
            bus.emit(SearchEvent::RebuildProgress {
                kind,
                done,
                total: total.max(done),
            });
            if count < REBUILD_BATCH {
                break;
            }
        }
    }
}

/// Re-indexes `kind` for the next batch of messages after `after`, marking it complete when the
/// batch is the last. Returns the batch size and its last message id.
fn rebuild_batch(
    tx: &Transaction,
    kind: DocumentKind,
    after: i64,
) -> Result<(usize, i64), InfraError> {
    let ids = store::message_ids_after(tx, after, REBUILD_BATCH)?;
    if let (Some(&first), Some(&last)) = (ids.first(), ids.last()) {
        index(tx, &store::source_changes(tx, kind, first, last)?)?;
    }
    if ids.len() < REBUILD_BATCH {
        store::finish_rebuild(tx, kind, VERSION, now_ms())?;
    }
    Ok((ids.len(), ids.last().copied().unwrap_or(after)))
}

/// Runs `step` until it succeeds, waiting between failures with doubling backoff; `None` when the
/// database is closed or the worker is stopped.
fn retry<T>(commands: &Receiver<()>, mut step: impl FnMut() -> Result<T, InfraError>) -> Option<T> {
    let mut delay = RETRY_FIRST;
    loop {
        match step() {
            Ok(value) => return Some(value),
            Err(InfraError::Closed) => return None,
            Err(error) => tracing::error!(?error, "search rebuild step failed; retrying"),
        }
        if let Err(RecvTimeoutError::Disconnected) = commands.recv_timeout(delay) {
            return None;
        }
        delay = (delay * 2).min(RETRY_MAX);
    }
}

/// Hydrates documents in the given order, skipping any deleted since their session started.
/// A hit reports `conversation` when its message is in it, else the lowest-id one it is in.
pub fn hits(
    tx: &Transaction,
    ids: &[(i64, MessageId)],
    terms: &[Term],
    conversation: Option<ConversationId>,
) -> Result<Vec<SearchHit>, InfraError> {
    let mut titles = HashMap::new();
    let mut hits = Vec::with_capacity(ids.len());
    for &(id, message) in ids {
        let Some(row) = store::document(tx, id, message, conversation)? else {
            continue;
        };
        let conversation_title = match titles.entry(row.conversation) {
            Entry::Occupied(title) => title.into_mut(),
            Entry::Vacant(title) => title.insert(
                store::conversations(tx, Some(row.conversation))?
                    .pop()
                    .map_or_else(String::new, |conversation| conversation.title),
            ),
        }
        .clone();
        let (matched, snippet) = match (&row.kind, &row.link) {
            (DocumentKind::Link, Some(link)) => {
                let fields: Vec<&str> = [
                    link.title.as_deref(),
                    link.site_name.as_deref(),
                    Some(&link.domain),
                ]
                .into_iter()
                .flatten()
                .collect();
                // `search_text` matched only if every term is in the metadata; otherwise the URL did.
                let metadata = (!terms.is_empty() && all_match(&fields, terms))
                    .then(|| fields.iter().map(|text| snippet(text, terms, Field::Words)))
                    .and_then(|mut snippets| {
                        snippets.find(|snippet| !snippet.highlights.is_empty())
                    });
                match metadata {
                    Some(snippet) => (MatchedField::LinkTitle, snippet),
                    None => (MatchedField::Url, snippet(&link.url, terms, Field::Url)),
                }
            }
            (DocumentKind::AttachmentName, _) => (
                MatchedField::AttachmentName,
                snippet(
                    row.attachment_name.as_deref().unwrap_or_default(),
                    terms,
                    Field::Words,
                ),
            ),
            _ => (
                MatchedField::Body,
                snippet(row.body.as_deref().unwrap_or_default(), terms, Field::Words),
            ),
        };
        hits.push(SearchHit {
            kind: row.kind,
            message: row.message,
            conversation: row.conversation,
            conversation_title,
            sender: row.sender.filter(|_| !row.from_me),
            from_me: row.from_me,
            sent_at: row.sent_at,
            matched,
            snippet,
            url: row.link.map(|link| link.url),
            recently_deleted: row.recently_deleted,
        });
    }
    Ok(hits)
}

/// Up to `MAX_CONVERSATIONS` conversations, newest first, whose title or member names contain every
/// word, compared folded as the index compares text.
pub fn conversations(tx: &Transaction, words: &[&str]) -> Result<Vec<ConversationHit>, InfraError> {
    let words: Vec<String> = words
        .iter()
        .map(|word| fold(word))
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    Ok(store::conversations(tx, None)?
        .into_iter()
        .filter(|c| {
            let (title, members) = (fold(&c.title), fold(&c.members));
            words
                .iter()
                .all(|word| title.contains(word) || members.contains(word))
        })
        .take(MAX_CONVERSATIONS)
        .map(|c| ConversationHit {
            conversation: c.id,
            title: c.title,
            members: c.members,
        })
        .collect())
}

/// Up to 3 vocabulary terms within 2 edits of each word that starts no vocabulary term (so matches
/// nothing), most frequent first. Terms sharing the word's first letter are scanned first; the scan
/// stops at `deadline` and returns what it found.
pub fn suggest(
    tx: &Transaction,
    words: &[&str],
    deadline: Instant,
) -> Result<Vec<Suggestion>, InfraError> {
    let mut suggestions = Vec::new();
    for &word in words {
        if Instant::now() >= deadline {
            break;
        }
        let folded = fold(word);
        let Some(first) = folded.chars().next() else {
            continue;
        };
        if store::vocab_has_prefix(tx, &folded)? {
            continue;
        }
        let length = folded.chars().count();
        let mut found: Vec<(i64, usize, String)> = Vec::new();
        let mut consider = |term: &str, documents: i64| {
            if term.chars().count().abs_diff(length) <= MAX_EDITS {
                let distance = osa_distance(&folded, term);
                if distance <= MAX_EDITS {
                    found.push((documents, distance, term.to_owned()));
                }
            }
            Instant::now() < deadline
        };
        store::scan_vocab(tx, Some(first), &mut consider)?;
        store::scan_vocab(tx, None, |term, documents| {
            term.starts_with(first) || consider(term, documents)
        })?;
        found.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        suggestions.extend(found.into_iter().take(SUGGESTIONS_PER_WORD).map(
            |(_, _, replacement)| Suggestion {
                term: word.to_owned(),
                replacement,
            },
        ));
    }
    Ok(suggestions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn results() -> Results {
        Results {
            ids: vec![(1, MessageId(1))],
            terms: Vec::new(),
            conversation: None,
        }
    }

    #[test]
    fn sessions_expire_ten_minutes_after_last_use() {
        let mut sessions = Sessions::new(1);
        let start = Instant::now();
        let id = sessions.insert(results(), start).0;
        let used = start + Duration::from_secs(9 * 60);
        assert!(sessions.get(&id, used).is_some());
        assert!(
            sessions
                .get(&id, used + SESSION_TTL - Duration::from_millis(1))
                .is_some(),
            "use extends the life"
        );
        let later = used + SESSION_TTL - Duration::from_millis(1);
        assert!(sessions.get(&id, later + SESSION_TTL).is_none());
    }

    #[test]
    fn the_least_recently_used_session_is_evicted_at_eight() {
        let mut sessions = Sessions::new(1);
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let ids: Vec<_> = (0..MAX_SESSIONS as u64)
            .map(|n| sessions.insert(results(), at(n)).0)
            .collect();
        assert!(
            sessions.get(&ids[0], at(10)).is_some(),
            "the oldest is now the most recently used"
        );
        let newest = sessions.insert(results(), at(11)).0;
        assert!(
            sessions.get(&ids[1], at(12)).is_none(),
            "the least recently used was evicted"
        );
        assert!(sessions.get(&ids[0], at(12)).is_some());
        assert!(sessions.get(&newest, at(12)).is_some());
        assert_eq!(sessions.live.len(), MAX_SESSIONS);
    }
}
