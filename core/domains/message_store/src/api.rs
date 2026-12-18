use std::{
    collections::{BTreeSet, HashSet},
    ops::RangeInclusive,
    path::PathBuf,
    sync::Arc,
};

use rusqlite::Transaction;
use serde::{Deserialize, Serialize};
use sm_contacts::{Access, Contacts, normalize};
use sm_ids::{
    AttachmentId, ConversationId, ConversationKey, LinkId, MessageId, ParticipantId, UnixMs,
};
use sm_infra::{Db, InfraError, Worker, spawn_worker};
use sm_search::Search;
use sm_source::{
    Source, SourceError, SourceStatus,
    model::{Availability, GroupEvent, Mention, ReactionKind, Service},
};

use crate::{
    domain,
    service::{self, Inner, now_ms},
    store,
};

const PAGE: RangeInclusive<u16> = 1..=200;
const MAX_CONTEXT: u16 = 50;
const MAX_SENT_WINDOW: UnixMs = 10 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct Person {
    pub participant: ParticipantId,
    pub address: String,
    pub name: Option<String>,
}

/// Someone a conversation can be started with: a normalized address, and its contact's name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub struct RecipientSuggestion {
    pub address: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct ConversationSummary {
    pub id: ConversationId,
    pub key: ConversationKey,
    /// The newest group name, else member names (or addresses) joined ", ".
    pub title: String,
    /// The union of its chats' members, excluding the user.
    pub members: Vec<Person>,
    pub is_group: bool,
    /// Of its chats.
    pub services: Vec<Service>,
    pub last_message_at: Option<UnixMs>,
    /// The first 140 characters of the latest visible body, or "1 Audio Message" when an audio
    /// message is later.
    pub preview: Option<String>,
    pub pinned: bool,
    /// Holds a received message Messages counts as unread, sent after it was last read here.
    pub unread: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct SidebarCursor {
    pub pinned: bool,
    pub sort_at: UnixMs,
    pub id: ConversationId,
}

/// Which conversations the sidebar lists: all of them, or, as Messages' View > Filter By > Unread,
/// only the unread ones, and `keep` whether or not it is (the one shown, so reading it does not take
/// it out of the list).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, specta::Type)]
pub enum SidebarFilter {
    #[default]
    All,
    Unread {
        keep: Option<ConversationId>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct SidebarPage {
    pub items: Vec<ConversationSummary>,
    pub next: Option<SidebarCursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub enum MessageState {
    Visible,
    Unsent,
    RecentlyDeleted,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct ReplyRef {
    pub guid: String,
    pub message: Option<MessageId>,
    pub preview: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct ReactionView {
    pub part: u16,
    pub kind: ReactionKind,
    pub emoji: Option<String>,
    pub from_me: bool,
    pub sender: Option<Person>,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct AttachmentView {
    pub id: AttachmentId,
    pub part: u16,
    pub name: Option<String>,
    pub mime_type: Option<String>,
    pub uti: Option<String>,
    pub total_bytes: Option<u64>,
    pub availability: Availability,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct LinkView {
    pub id: LinkId,
    pub part: u16,
    pub url: String,
    pub domain: String,
    pub title: Option<String>,
    pub site_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct MessageView {
    pub id: MessageId,
    pub guid: String,
    pub conversation: ConversationId,
    pub from_me: bool,
    /// `None` when from the user.
    pub sender: Option<Person>,
    pub service: Service,
    pub sent_at: UnixMs,
    pub delivered_at: Option<UnixMs>,
    pub read_at: Option<UnixMs>,
    pub edited_at: Option<UnixMs>,
    pub state: MessageState,
    /// `None` when unsent.
    pub body: Option<String>,
    pub event: Option<GroupEvent>,
    pub reply_to: Option<ReplyRef>,
    /// The replies in its thread: the one it started, or the one it answers in.
    pub replies: u32,
    /// Active only.
    pub reactions: Vec<ReactionView>,
    pub attachments: Vec<AttachmentView>,
    pub links: Vec<LinkView>,
    /// The people `body` mentions, in its order.
    pub mentions: Vec<Mention>,
}

/// What a conversation's shared items are: photos and videos, or links.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum Shared {
    Photos,
    Links,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct TimelineCursor {
    pub sent_at: UnixMs,
    pub id: MessageId,
}

/// `messages` are in the order the method states.
#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct TimelinePage {
    pub messages: Vec<MessageView>,
    pub next: Option<TimelineCursor>,
}

/// `messages` oldest first.
#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct ContextView {
    pub conversation: ConversationSummary,
    pub messages: Vec<MessageView>,
    pub focus: MessageId,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub enum HistoryProgress {
    NotStarted,
    Running { done_rows: u64, total_rows: u64 },
    Complete { at: UnixMs },
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct Coverage {
    pub source: SourceStatus,
    pub messages: u64,
    pub earliest: Option<UnixMs>,
    pub latest: Option<UnixMs>,
    pub history: HistoryProgress,
    pub decode_failures: u64,
    pub attachments_unavailable: u64,
    pub last_reconciled_at: Option<UnixMs>,
    pub contacts: ContactsAccess,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub enum ContactsAccess {
    NotDetermined,
    Denied,
    Authorized,
}

impl From<Access> for ContactsAccess {
    fn from(access: Access) -> Self {
        match access {
            Access::NotDetermined => ContactsAccess::NotDetermined,
            Access::Denied => ContactsAccess::Denied,
            Access::Authorized => ContactsAccess::Authorized,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct AttachmentFile {
    pub id: AttachmentId,
    pub guid: String,
    pub path: Option<PathBuf>,
    pub name: Option<String>,
    pub mime_type: Option<String>,
    pub uti: Option<String>,
    pub availability: Availability,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct SendTarget {
    pub generation: i64,
    pub chat_guid: String,
    pub service: Service,
    pub is_group: bool,
    /// Sorted addresses.
    pub recipients: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct SentMessage {
    pub guid: String,
    pub body: String,
    pub sent_at: UnixMs,
    /// Its attachments' names, in order.
    pub attachments: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreEvent {
    /// The launch replacement check passed (or a new generation exists).
    Ready,
    Changed {
        conversations: Vec<ConversationId>,
    },
    CoverageChanged,
    /// A replaced `chat.db` emptied the store; every id is stale.
    Reset,
}

pub enum ImportCommand {
    Refresh,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// `message_store.not_found`; a stale id or key.
    #[error("not found")]
    NotFound,
    /// `message_store.invalid_argument`; a limit or window out of range.
    #[error("invalid argument")]
    InvalidArgument,
    /// `message_store.source`; retryable.
    #[error("source")]
    Source(#[from] SourceError),
    /// `message_store.contacts`; retryable.
    #[error("contacts")]
    Contacts(#[from] sm_contacts::ReadError),
    /// `message_store.db`
    #[error("db")]
    Db(#[from] InfraError),
}

impl StoreError {
    /// The content-free code commands and logs report.
    pub fn code(&self) -> &'static str {
        match self {
            StoreError::NotFound => "message_store.not_found",
            StoreError::InvalidArgument => "message_store.invalid_argument",
            StoreError::Source(_) => "message_store.source",
            StoreError::Contacts(_) => "message_store.contacts",
            StoreError::Db(_) => "message_store.db",
        }
    }
}

/// Where a newest-first page starts: strictly before the cursor, or at the newest message.
fn older_than(before: Option<TimelineCursor>) -> (UnixMs, i64) {
    before.map_or((UnixMs::MAX, i64::MAX), |c| (c.sent_at, c.id.0))
}

fn check(valid: bool) -> Result<(), StoreError> {
    valid.then_some(()).ok_or(StoreError::InvalidArgument)
}

/// Supermessage's copy of the Messages history. A cheap `Clone` handle: clones share one state.
#[derive(Clone)]
pub struct MessageStore(pub(crate) Arc<Inner>);

impl MessageStore {
    pub fn new(db: Db, source: Source, search: Search, contacts: Contacts) -> MessageStore {
        MessageStore(Arc::new(Inner::new(db, source, search, contacts)))
    }

    /// Spawns the import worker, `message-store-import`.
    pub fn start(&self) -> Worker<ImportCommand> {
        let inner = self.0.clone();
        spawn_worker("message-store-import", move |commands, stop| {
            service::run(&inner, &commands, &stop);
        })
    }

    pub fn conversations(
        &self,
        after: Option<SidebarCursor>,
        limit: u16,
        filter: SidebarFilter,
    ) -> Result<SidebarPage, StoreError> {
        check(PAGE.contains(&limit))?;
        let take = usize::from(limit) + 1;
        self.read(|tx| {
            let mut ids: Vec<(bool, ConversationId, UnixMs)> = Vec::new();
            let pinned_after = match &after {
                None => Some((UnixMs::MIN, i64::MIN)),
                Some(cursor) if cursor.pinned => Some((cursor.sort_at, cursor.id.0)),
                Some(_) => None,
            };
            if let Some(after) = pinned_after {
                let pinned = store::pinned_page(tx, after, take, filter)?;
                ids.extend(pinned.into_iter().map(|(id, at)| (true, id, at)));
            }
            if ids.len() < take {
                let before = match &after {
                    Some(cursor) if !cursor.pinned => (cursor.sort_at, cursor.id.0),
                    _ => (UnixMs::MAX, i64::MAX),
                };
                let recent = store::recent_page(tx, before, take - ids.len(), filter)?;
                ids.extend(recent.into_iter().map(|(id, at)| (false, id, at)));
            }
            let next = (ids.len() == take).then(|| {
                let (pinned, id, sort_at) = ids[usize::from(limit) - 1];
                SidebarCursor {
                    pinned,
                    sort_at,
                    id,
                }
            });
            ids.truncate(usize::from(limit));
            let items = ids
                .into_iter()
                .filter_map(|(_, id, _)| store::summary(tx, id).transpose())
                .collect::<Result<_, _>>()?;
            Ok(SidebarPage { items, next })
        })
    }

    pub fn conversation(&self, id: ConversationId) -> Result<ConversationSummary, StoreError> {
        self.read(|tx| store::summary(tx, id)?.ok_or(StoreError::NotFound))
    }

    /// The current generation, within which ids are valid; `None` before the first import.
    pub fn generation(&self) -> Result<Option<i64>, StoreError> {
        self.read(|tx| Ok(store::generation(tx)?.map(|generation| generation.id)))
    }

    pub fn conversation_by_key(
        &self,
        key: &ConversationKey,
    ) -> Result<ConversationSummary, StoreError> {
        self.read(|tx| {
            let id = store::conversation_id(tx, key)?.ok_or(StoreError::NotFound)?;
            store::summary(tx, id)?.ok_or(StoreError::NotFound)
        })
    }

    /// The conversation Messages would send to `addresses` in: the most recent one-to-one
    /// conversation of a single address, else the most recent group whose members are exactly
    /// `addresses`, each matched as Contacts matches addresses (`sm_contacts::same`). `None` when
    /// there is none yet.
    pub fn conversation_with(
        &self,
        addresses: &[String],
    ) -> Result<Option<ConversationSummary>, StoreError> {
        let wanted: BTreeSet<String> = addresses.iter().map(|a| normalize(a)).collect();
        if wanted.is_empty() {
            return Ok(None);
        }
        self.read(|tx| {
            let mut conversations: Vec<(ConversationId, bool, BTreeSet<String>)> = Vec::new();
            for (id, is_group, address) in store::members(tx)? {
                match conversations.last_mut() {
                    Some((last, _, members)) if *last == id => members.insert(normalize(&address)),
                    _ => {
                        conversations.push((id, is_group, BTreeSet::from([normalize(&address)])));
                        true
                    }
                };
            }
            let found = conversations.into_iter().find(|(_, is_group, members)| {
                *is_group == (wanted.len() > 1) && domain::same_people(members, &wanted)
            });
            Ok(found
                .map(|(id, ..)| store::summary(tx, id))
                .transpose()?
                .flatten())
        })
    }

    /// Up to `limit` (1..=200) addresses whose contact name has a word starting with `query`, or
    /// that contain it (a number's digits, ignoring formatting), normalized: every address in Contacts, then
    /// every participant's, each once, named ones first in name order.
    pub fn suggestions(
        &self,
        query: &str,
        limit: u16,
    ) -> Result<Vec<RecipientSuggestion>, StoreError> {
        check(PAGE.contains(&limit))?;
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let contacts = self.0.contacts.addresses()?;
        let known = self.read(|tx| Ok(store::people(tx)?))?;
        let people = contacts
            .into_iter()
            .map(|(address, contact)| (address, Some(contact.name)));
        let digits: String = query.chars().filter(char::is_ascii_digit).collect();
        let numeric = query
            .chars()
            .all(|c| c.is_ascii_digit() || "+-() .".contains(c));
        let mut seen = HashSet::new();
        let mut found: Vec<RecipientSuggestion> = people
            .chain(known)
            .filter(|(address, name)| {
                let named = name.as_deref().is_some_and(|name| {
                    let name = name.to_lowercase();
                    name.starts_with(&query)
                        || name.split_whitespace().any(|word| word.starts_with(&query))
                });
                let normalized = normalize(address);
                named
                    || match numeric && !digits.is_empty() {
                        true => normalized.contains(&digits),
                        false => normalized.contains(&query),
                    }
            })
            .filter(|(address, _)| seen.insert(normalize(address)))
            .map(|(address, name)| RecipientSuggestion {
                address: normalize(&address),
                name,
            })
            .collect();
        found.sort_by(|a, b| {
            (a.name.is_none(), &a.name, &a.address).cmp(&(b.name.is_none(), &b.name, &b.address))
        });
        found.truncate(usize::from(limit));
        Ok(found)
    }

    /// Messages strictly before the cursor, newest first.
    pub fn timeline(
        &self,
        id: ConversationId,
        before: Option<TimelineCursor>,
        limit: u16,
    ) -> Result<TimelinePage, StoreError> {
        self.page(id, older_than(before), true, None, limit)
    }

    /// Messages strictly before the cursor that carry `kind`, newest first; a photo page keeps only
    /// each message's photos and videos.
    pub fn shared(
        &self,
        id: ConversationId,
        kind: Shared,
        before: Option<TimelineCursor>,
        limit: u16,
    ) -> Result<TimelinePage, StoreError> {
        let mut page = self.page(id, older_than(before), true, Some(kind), limit)?;
        if kind == Shared::Photos {
            for message in &mut page.messages {
                message.attachments.retain(|attachment| {
                    attachment.mime_type.as_deref().is_some_and(|mime| {
                        mime.starts_with("image/") || mime.starts_with("video/")
                    })
                });
            }
        }
        Ok(page)
    }

    /// Messages strictly after the cursor, oldest first.
    pub fn timeline_newer(
        &self,
        id: ConversationId,
        after: TimelineCursor,
        limit: u16,
    ) -> Result<TimelinePage, StoreError> {
        self.page(id, (after.sent_at, after.id.0), false, None, limit)
    }

    fn page(
        &self,
        id: ConversationId,
        from: (UnixMs, i64),
        older: bool,
        only: Option<Shared>,
        limit: u16,
    ) -> Result<TimelinePage, StoreError> {
        check(PAGE.contains(&limit))?;
        self.read(|tx| {
            if !store::conversation_exists(tx, id)? {
                return Err(StoreError::NotFound);
            }
            let mut entries = store::timeline(tx, id, from, older, only, usize::from(limit) + 1)?;
            let more = entries.len() > usize::from(limit);
            entries.truncate(usize::from(limit));
            let next = more
                .then(|| entries.last())
                .flatten()
                .map(|&(sent_at, id)| TimelineCursor { sent_at, id });
            let ids: Vec<MessageId> = entries.into_iter().map(|(_, id)| id).collect();
            Ok(TimelinePage {
                messages: store::messages(tx, id, &ids)?,
                next,
            })
        })
    }

    /// The focus message plus up to `before` and `after` neighbors, oldest first.
    pub fn context(
        &self,
        message: MessageId,
        before: u16,
        after: u16,
    ) -> Result<ContextView, StoreError> {
        check(before <= MAX_CONTEXT && after <= MAX_CONTEXT)?;
        self.read(|tx| {
            let (conversation, sent_at) =
                store::position(tx, message)?.ok_or(StoreError::NotFound)?;
            let from = (sent_at, message.0);
            let older = store::timeline(tx, conversation, from, true, None, before.into())?;
            let newer = store::timeline(tx, conversation, from, false, None, after.into())?;
            let ids: Vec<MessageId> = (older.into_iter().rev().map(|(_, id)| id))
                .chain([message])
                .chain(newer.into_iter().map(|(_, id)| id))
                .collect();
            Ok(ContextView {
                conversation: store::summary(tx, conversation)?.ok_or(StoreError::NotFound)?,
                messages: store::messages(tx, conversation, &ids)?,
                focus: message,
            })
        })
    }

    /// Visible and unsent messages with `from <= sent_at < to`, oldest first, at most 10,000.
    pub fn transcript(
        &self,
        id: ConversationId,
        from: UnixMs,
        to: UnixMs,
    ) -> Result<Vec<MessageView>, StoreError> {
        self.read(|tx| {
            if !store::conversation_exists(tx, id)? {
                return Err(StoreError::NotFound);
            }
            let ids = store::transcript(tx, id, from, to)?;
            Ok(store::messages(tx, id, &ids)?)
        })
    }

    /// The message with `guid` and every reply to it, oldest first.
    pub fn thread(&self, id: ConversationId, guid: &str) -> Result<Vec<MessageView>, StoreError> {
        self.read(|tx| {
            if !store::conversation_exists(tx, id)? {
                return Err(StoreError::NotFound);
            }
            let ids = store::thread(tx, id, guid)?;
            Ok(store::messages(tx, id, &ids)?)
        })
    }

    pub fn send_target(&self, key: &ConversationKey) -> Result<SendTarget, StoreError> {
        self.read(|tx| store::send_target(tx, key)?.ok_or(StoreError::NotFound))
    }

    /// The user's visible messages with `from <= sent_at <= to` (at most 10 minutes), oldest first.
    pub fn sent_messages(
        &self,
        key: &ConversationKey,
        from: UnixMs,
        to: UnixMs,
    ) -> Result<Vec<SentMessage>, StoreError> {
        let window = to.checked_sub(from);
        check(window.is_some_and(|window| (0..=MAX_SENT_WINDOW).contains(&window)))?;
        self.read(|tx| {
            let id = store::conversation_id(tx, key)?.ok_or(StoreError::NotFound)?;
            Ok(store::sent_messages(tx, id, from, to)?)
        })
    }

    /// The GUID of the newest visible message `chat.db` marks unread in the conversation the
    /// message `guid` is in, while it was sent no later than `by`; `None` when none is unread
    /// there, or the newest is newer. Marks read here are not consulted: these are Messages' own.
    /// `NotFound` when the current generation has no message `guid`.
    pub fn unread_in_messages(&self, guid: &str, by: UnixMs) -> Result<Option<String>, StoreError> {
        self.read(|tx| {
            let id = store::conversation_of(tx, guid)?.ok_or(StoreError::NotFound)?;
            let newest = store::newest_unread(tx, id)?;
            Ok(newest
                .filter(|(_, sent_at)| *sent_at <= by)
                .map(|(guid, _)| guid))
        })
    }

    /// Works when the source is unavailable, reporting its status.
    pub fn coverage(&self) -> Result<Coverage, StoreError> {
        let source = self.0.source.status();
        let min_rowid = self.0.source.bounds().ok().flatten().map(|b| b.min_rowid);
        let contacts = self.contacts_access();
        self.read(|tx| {
            let counts = store::counts(tx)?;
            let generation = store::generation(tx)?;
            let history = match &generation {
                None => HistoryProgress::NotStarted,
                Some(g) => match g.history_completed_at {
                    Some(at) => HistoryProgress::Complete { at },
                    None => {
                        let total = g.history_start + 1 - min_rowid.unwrap_or(1);
                        let done = g.history_start + 1 - g.history_cursor;
                        HistoryProgress::Running {
                            done_rows: done.clamp(0, total.max(0)) as u64,
                            total_rows: total.max(0) as u64,
                        }
                    }
                },
            };
            Ok(Coverage {
                source,
                messages: counts.messages,
                earliest: counts.earliest,
                latest: counts.latest,
                history,
                decode_failures: counts.decode_failures,
                attachments_unavailable: counts.attachments_unavailable,
                last_reconciled_at: generation.and_then(|g| g.last_reconciled_at),
                contacts,
            })
        })
    }

    /// Idempotent; keeps the original `pinned_at`.
    pub fn pin(&self, key: &ConversationKey) -> Result<(), StoreError> {
        let now = now_ms();
        self.set_local(key, move |tx, key| store::pin(tx, key, now))
    }

    pub fn unpin(&self, key: &ConversationKey) -> Result<(), StoreError> {
        self.set_local(key, store::unpin)
    }

    /// Clears a local unread dot only through the latest message the timeline showed.
    pub fn mark_read(&self, key: &ConversationKey, through: UnixMs) -> Result<(), StoreError> {
        let key = key.clone();
        let (id, read) = self.0.db.write(move |tx| {
            let id = store::conversation_id(tx, &key)?.ok_or(StoreError::NotFound)?;
            let read = store::mark_read(tx, id, through)?;
            Ok::<_, StoreError>((id, read))
        })?;
        if let Some(read) = read {
            self.0.changed(vec![id]);
            self.0.local_reads.emit(read);
        }
        Ok(())
    }

    /// The newest unread message's GUID and time for each committed local read, for sending.
    pub fn local_reads(&self) -> crossbeam_channel::Receiver<(String, UnixMs)> {
        self.0.local_reads.subscribe()
    }

    /// Writes local state keyed by the conversation's key, then emits `Changed` for it.
    fn set_local(
        &self,
        key: &ConversationKey,
        write: impl FnOnce(&Transaction, &ConversationKey) -> Result<(), InfraError> + Send + 'static,
    ) -> Result<(), StoreError> {
        let key = key.clone();
        let id = self.0.db.write(move |tx| {
            let id = store::conversation_id(tx, &key)?.ok_or(StoreError::NotFound)?;
            write(tx, &key)?;
            Ok::<_, StoreError>(id)
        })?;
        self.0.changed(vec![id]);
        Ok(())
    }

    pub fn attachment_file(&self, id: AttachmentId) -> Result<AttachmentFile, StoreError> {
        self.read(|tx| store::attachment_file(tx, id)?.ok_or(StoreError::NotFound))
    }

    /// The shared link's original URL.
    pub fn link_url(&self, id: LinkId) -> Result<String, StoreError> {
        self.read(|tx| store::link_url(tx, id)?.ok_or(StoreError::NotFound))
    }

    /// Re-checks availability on disk and stores a change.
    pub fn refresh_attachment(&self, id: AttachmentId) -> Result<Availability, StoreError> {
        let file = self.attachment_file(id)?;
        let availability = file.path.as_deref().map_or(Availability::Missing, |path| {
            self.0.source.attachment_availability(path)
        });
        if availability != file.availability {
            let conversations = self
                .0
                .db
                .write(move |tx| store::set_availability(tx, id, availability))?;
            self.0.changed(conversations);
            self.0.coverage_changed();
        }
        Ok(availability)
    }

    pub fn contacts_access(&self) -> ContactsAccess {
        self.0.contacts.access().into()
    }

    /// Only local, authorized contact data; no profile survives a permission revocation on reads.
    pub fn contact_details(
        &self,
        participant: ParticipantId,
    ) -> Result<Option<crate::ContactDetails>, StoreError> {
        if self.0.contacts.access() != Access::Authorized {
            return Ok(None);
        }
        self.read(|tx| store::contact_details(tx, participant))
    }

    /// Shows the system prompt once, blocking until answered, then refreshes names.
    pub fn request_contacts_access(&self) -> ContactsAccess {
        let access = self.0.contacts.request_access();
        if let Err(error) = service::refresh_names(&self.0) {
            tracing::warn!(code = error.code(), "contact names did not refresh");
        }
        self.0.coverage_changed();
        access.into()
    }

    pub fn events(&self) -> crossbeam_channel::Receiver<StoreEvent> {
        self.0.bus.subscribe()
    }

    fn read<T>(
        &self,
        f: impl FnOnce(&Transaction) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        self.0.db.read(f)
    }
}
