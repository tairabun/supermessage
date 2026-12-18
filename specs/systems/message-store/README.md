Status: target

# Message store

Supermessage's own copy of the Messages history on this Mac: which conversations exist, who is in them, and every message's current state. Its import worker fills it from [messages-source](../messages-source/README.md) and keeps it equal to `chat.db`; [conversations](../conversations/README.md), [search](../search/README.md), and [sending](../sending/README.md) read it. It answers "what does this Mac's Messages history say right now?" without opening `chat.db` on the UI path, and never shows text that `chat.db` no longer shows.

## Ownership

### Owns

- Every table in [0001_message_store_init.sql](../../../core/migrations/0001_message_store_init.sql), `message.unread` and `conversation_read` from [0007_message_store_unread.sql](../../../core/migrations/0007_message_store_unread.sql), and `message.mentions` from [0009_message_store_mentions.sql](../../../core/migrations/0009_message_store_mentions.sql).
- The import worker: initial import, live refresh, 24-hour recheck, history backfill, full reconciliation, decode retries, and wipe-and-re-import after a replaced `chat.db`.
- Conversation merging: which `chat.db` chats form one conversation, and each conversation's stable key.
- Local pins and local read marks.
- Contact names, photos, and labeled profile fields, through `sm-contacts` (`core/integrations/contacts/`), the only crate that calls the Contacts framework.
- `sm-ids`, the identifier types other crates name.
- Tauri command file `client/src-tauri/src/commands/message_store.rs`.

### Does not own

| Concern | Owner |
| --- | --- |
| Opening and decoding `chat.db`; deciding whether it was replaced | [messages-source](../messages-source/README.md) |
| Search documents and indexes | [search](../search/README.md) (written only through its `index`) |
| Sidebar, timeline, and attachment UI; thumbnails | [conversations](../conversations/README.md) |
| Drafts and the send queue | [sending](../sending/README.md) |
| Rendering coverage and permission screens | [app-shell](../app-shell/README.md) |
| Connections, pragmas, migrations | [infra](../../ARCHITECTURE.md#infra) |
| Separating two Apple IDs' histories | not in v1 ([docs/architecture.md](../../../docs/architecture.md) §5) |

### Invariants

- **Identity is generation plus GUID.** `source_rowid` is only a cursor; a replaced `chat.db` can reuse row numbers. Enforced by `UNIQUE (generation_id, source_guid)`.
- **A replaced `chat.db` is re-imported, never merged.** Every read of the source passes the generation's anchors (the newest committed row plus up to 15 sampled older rows, in `source_anchor`), and messages-source checks them in the same read transaction as the rows it returns, so rows from a replacement file are never committed under the old generation. On `Replaced`, one transaction deletes the `source_generation` row, which cascades to every table here and to search documents, and import starts over, recent messages first. Prevents two databases' rows from mixing and old text from staying searchable. Enforced by `ON DELETE CASCADE` from `source_generation`, `source_generation_single`, and the replaced-database fixtures.
- **Text leaves search in the transaction that changes it.** Every write that changes a body, link, or attachment name calls `search.index` in the same transaction; deleting a message cascades to its search documents. Enforced by the edit, unsend, and delete integration tests.
- **A message is deleted only when a complete read of its row range lacks it.** `read_range` and `inventory` report `covered_to`; rows in that range that are absent are deleted, and nothing outside a covered range ever is. A failed read deletes nothing. Enforced by the partial-read test.
- **Unsent messages carry no text.** Enforced by `CHECK (state <> 'unsent' OR body IS NULL)`.
- **Recently Deleted is hidden, not lost.** A message in Messages' Recently Deleted keeps its text with `state = 'recently_deleted'`: absent from timelines, present in search with a label, deleted when `chat.db` drops it, and visible again if the user recovers it. Enforced by the Recently Deleted fixtures.
- **Reaction order does not matter.** A reaction row changes only for a `chat.db` row with a higher row number, and removals are kept as `active = 0`, so backfill, which reads newest first, cannot revive a removed reaction. Enforced by unit tests over every add/remove order.
- **Cursors and anchors advance only in the commit that contains their rows,** so a crash resumes without duplicates or gaps.
- **Local state survives re-imports.** Pins and read marks are keyed by conversation key, not by generation-scoped ids.

### Depends on

- [messages-source](../messages-source/README.md): `status`, `schema_fingerprint`, `continuity`, `bounds`, `read_new`, `read_history`, `read_range`, `read_rows`, `inventory`, `chats`, `unread`, `attachment_availability`, `events`.
- [search](../search/README.md): `index(tx, changes)`, inside this system's write transactions; `clear_sessions()` after a wipe.
- `sm-contacts`: the Contacts framework via `objc2-contacts`: `Contacts::system` (registers for `CNContactStoreDidChangeNotification`), `access`, `request_access`, `addresses` (every phone number and email address in Contacts with its contact, empty unless authorized), `lookup` (contacts keyed by normalized address, empty unless authorized; matched against every phone number and email address in Contacts, because Contacts' phone predicate finds nothing on macOS; the system backend caches a successful read until invalidated by a refresh, change notification, or loss of access; failed enumeration returns `ReadError`, distinct from no matches; an exact normalized match wins, else alternatives are tried best first (a country code's digits before the bare national number), and international and national numbers match in either direction, ignoring trunk `0`s for national numbers while at least seven digits remain; an alternative saved on different contacts is left unmatched, and different international country codes never match each other), `invalidate` (forces the next lookup to reread Contacts), `changes`, `normalize` (lowercase; a phone number reduced to its leading `+` and digits), which `domain/merge.rs` also uses for keys, and `same` (whether two addresses are one person's as `lookup` matches them: equal once normalized, or a national number of seven digits or more is an international one's without its country code; test `one_persons_addresses_are_the_same`). `Contacts::new` takes any `Backend`; the `fake` feature's `FakeContacts` is the test double, so no test prompts or reads the user's contacts. `sm-contacts` and `sm-conversations` (QuickLook, [conversations](../conversations/README.md#depends-on)) are the only crates that may contain `unsafe`: each `Cargo.toml` denies `unsafe_code` instead of inheriting the workspace's `forbid`, and here only the Objective-C calls in `src/system.rs` allow it, each block with a `// SAFETY:` comment.
- [infra](../../ARCHITECTURE.md#infra): `Db`, `Bus`, `spawn_worker`.

### Code

```text
core/domains/message_store/
├── ids/                              sm-ids: ConversationId, ConversationKey, MessageId, AttachmentId, LinkId, ParticipantId
└── src/
    ├── api.rs                        MessageStore and its methods
    ├── service.rs                    import worker: scheduling, batches, reconciliation, wipe
    ├── domain/
    │   ├── merge.rs                  conversation keys and chat grouping
    │   ├── reactions.rs              reaction state by row number
    │   └── apply.rs                  decoded row → row changes and search changes
    ├── store.rs                      the only SQL against these tables
    └── tests/                        schedule, reads, and worker tests on chat.db fixtures and the Contacts double
core/integrations/contacts/           sm-contacts: authorization, lookup, change notifications
├── src/lib.rs                        Contacts, Backend, normalize
├── src/system.rs                     the Contacts framework (the crate's only unsafe code)
└── src/fake.rs                       FakeContacts (feature `fake`)
client/src-tauri/src/commands/message_store.rs   get_coverage, get_contacts_access, request_contacts_access
```

### Current gaps

- [ ] `link` is unique per `(message_id, part)`, but the decoder returns every link in a body part, so a part with several links stores only its first; keeping all of them needs a migration that keys links by position.
- [ ] The program 1 spike confirms that Messages.app shows a person's iMessage and SMS chats as one thread and what `chat_lookup` links, so the merge rules match it; and that a sender has at most one reaction per message part.

## Interfaces

### Types

```rust
// sm-ids
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(transparent)]
pub struct ConversationId(pub i64);          // also MessageId, AttachmentId, LinkId, ParticipantId
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(transparent)]
pub struct ConversationKey(pub String);      // "dm:<address>" | "group:<chat guid>"; stable across re-imports
pub type UnixMs = i64;
```

Ids are valid only within one generation; after `StoreEvent::Reset`, every id a caller holds is stale.

```rust
// sm-message-store (all derive Clone, Serialize, specta::Type)
pub struct Person { pub participant: ParticipantId, pub address: String, pub name: Option<String> }
// Re-exported from sm-contacts; Clone, Serialize, Deserialize, specta::Type.
pub struct ContactDetails { pub photo: Option<String>, pub fields: Vec<ContactField> }
pub struct ContactField { pub kind: String, pub label: String, pub value: String }

pub struct ConversationSummary {
    pub id: ConversationId,
    pub key: ConversationKey,
    pub title: String,                    // newest group name, else each distinct member name (or address) joined ", "
    pub members: Vec<Person>,             // union of its chats' members, excluding the user
    pub is_group: bool,
    pub services: Vec<Service>,           // of its chats
    pub last_message_at: Option<UnixMs>,  // the latest message, or tapback on one (see `conversations`)
    pub preview: Option<String>,          // first 140 characters of the latest visible body, or "1 Audio Message" when an audio message is later, or of the latest tapback's line when that is later than every message (see `conversations`)
    pub pinned: bool,
    pub unread: bool,                     // holds a visible message chat.db marks unread, sent after the conversation's read mark
}
pub struct RecipientSuggestion { pub address: String, pub name: Option<String> }  // address normalized
pub struct SidebarCursor { pub pinned: bool, pub sort_at: UnixMs, pub id: ConversationId }  // also Copy, Deserialize
pub struct SidebarPage { pub items: Vec<ConversationSummary>, pub next: Option<SidebarCursor> }
pub enum SidebarFilter { All, Unread { keep: Option<ConversationId> } }  // Copy, Default (All), Deserialize; not Serialize

pub enum MessageState { Visible, Unsent, RecentlyDeleted }
pub struct ReplyRef { pub guid: String, pub message: Option<MessageId>, pub preview: Option<String> }
pub struct ReactionView { pub part: u16, pub kind: ReactionKind, pub emoji: Option<String>, pub from_me: bool, pub sender: Option<Person> }
pub struct AttachmentView {
    pub id: AttachmentId, pub part: u16, pub name: Option<String>, pub mime_type: Option<String>,
    pub uti: Option<String>, pub total_bytes: Option<u64>, pub availability: Availability,
}
pub struct LinkView { pub id: LinkId, pub part: u16, pub url: String, pub domain: String, pub title: Option<String>, pub site_name: Option<String> }

pub struct MessageView {
    pub id: MessageId,
    pub guid: String,
    pub conversation: ConversationId,
    pub from_me: bool,
    pub sender: Option<Person>,           // None when from_me
    pub service: Service,
    pub sent_at: UnixMs,
    pub delivered_at: Option<UnixMs>,
    pub read_at: Option<UnixMs>,
    pub edited_at: Option<UnixMs>,
    pub state: MessageState,
    pub body: Option<String>,             // None when unsent
    pub event: Option<GroupEvent>,
    pub reply_to: Option<ReplyRef>,
    pub replies: u32,                     // the replies in its thread: the one it started, or the one it answers in
    pub reactions: Vec<ReactionView>,     // active only
    pub attachments: Vec<AttachmentView>,
    pub links: Vec<LinkView>,
    pub mentions: Vec<Mention>,           // the people `body` mentions, in its order
}
pub struct TimelineCursor { pub sent_at: UnixMs, pub id: MessageId }  // also Copy, Deserialize
pub struct TimelinePage { pub messages: Vec<MessageView>, pub next: Option<TimelineCursor> }  // in the order the method states
pub struct ContextView { pub conversation: ConversationSummary, pub messages: Vec<MessageView>, pub focus: MessageId }  // oldest first

pub enum HistoryProgress { NotStarted, Running { done_rows: u64, total_rows: u64 }, Complete { at: UnixMs } }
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
pub enum ContactsAccess { NotDetermined, Denied, Authorized }

pub struct AttachmentFile {
    pub id: AttachmentId, pub guid: String, pub path: Option<PathBuf>, pub name: Option<String>,
    pub mime_type: Option<String>, pub uti: Option<String>, pub availability: Availability,
}
pub struct SendTarget { pub generation: i64, pub chat_guid: String, pub service: Service, pub is_group: bool, pub recipients: Vec<String> }  // recipients: sorted addresses
pub struct SentMessage { pub guid: String, pub body: String, pub sent_at: UnixMs, pub attachments: Vec<String> }   // attachments: their names, in order

#[derive(Clone)]
pub enum StoreEvent {
    Ready,                                         // the launch replacement check passed (or a new generation exists)
    Changed { conversations: Vec<ConversationId> },
    CoverageChanged,
    Reset,                                         // a replaced chat.db emptied the store
}
pub enum ImportCommand { Refresh }

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("not found")] NotFound,                          // message_store.not_found; stale id or key
    #[error("invalid argument")] InvalidArgument,            // message_store.invalid_argument; limit out of range
    #[error("source")] Source(#[from] SourceError),          // message_store.source; retryable
    #[error("contacts")] Contacts(#[from] sm_contacts::ReadError), // message_store.contacts; retryable
    #[error("db")] Db(#[from] InfraError),                   // message_store.db
}
impl StoreError { pub fn code(&self) -> &'static str; }   // the code above; commands and logs report only it
```

`Service`, `ReactionKind`, `GroupEvent`, `Availability`, `Mention`, `SourceStatus`, and `SourceError` are [messages-source](../messages-source/README.md#types) types; `sm-message-store` re-exports the first five, so callers of `send_target` and readers of its views name them without depending on `sm-source`. An audio message is a message with an attachment in the type of the recordings Messages makes, `AUDIO_MESSAGE_UTI` (`com.apple.coreaudio-format`); a summary's `preview` names one with no text as Messages does, and passes over a message with neither text nor a recording. Test: `the_preview_names_an_audio_message_and_no_other_attachment`.

### Rust API

```rust
impl MessageStore {
    pub fn new(db: Db, source: Source, search: Search, contacts: Contacts) -> MessageStore;
    pub fn start(&self) -> Worker<ImportCommand>;
}
```

`start` spawns the import worker thread `message-store-import`, which runs this schedule:

1. Wait for `SourceStatus::Ready`.
2. If no generation exists, create one in one transaction: schema fingerprint, live cursor and the newest anchor at the newest `chat.db` row, `history_start_rowid` at that row, and `history_cursor_rowid` at that row plus one, so the first backfill batch includes the newest row. Then emit `Ready`. Otherwise check `continuity(anchors)`: `Same` recomputes every conversation's `last_message_at`, emitting `Changed` for those it corrects (one stored before tapbacks counted would otherwise stay until its conversation next changed), and emits `Ready`; `Replaced` wipes (below) and repeats this step.
3. Retry up to 1000 recorded decode failures with `read_rows`; a success deletes the failure row, a failure increments `attempts`, and a listed row that no longer exists is a complete read of that row: its failure row (and any stored message) is deleted.
4. Loop, always taking the highest-priority unit that is due, one write transaction per unit; every source read passes the anchors, and a `SourceError::Replaced` from any of them triggers the wipe:
   1. **Refresh**, due on `SourceEvent::Changed`, `ImportCommand::Refresh`, or 60 s since the last one: `read_new` until `done`, then mirror `chat.db`'s unread marks (below), then re-read every message sent in the last 24 hours with `read_range(from = lowest source_rowid with sent_at ≥ now − 24 h, to = live cursor)`.
   2. **Backfill**, until `history_completed_at` is set: `read_history(before = history cursor, 1000)`, then mirror the unread marks, so backfilled rows take theirs without waiting for a refresh.
   3. **Reconcile**, due once backfill completes and then 24 h after `last_reconciled_at`: a pass first applies `chats()`, then walks `inventory(from = reconcile cursor, 5000)`; changed or unknown rows are fetched with `read_rows` and applied; inventory failures are recorded in `decode_failure` and kept, and a stored message whose row now fails to decode (in any read) has its body, mentions, links, and attachments cleared, its search documents removed, and its stored hash emptied in the same transaction, so the retry or pass that decodes it restores it; rows absent from both `entries` and `failures` in the covered range are deleted, and the last chunk (`done`) covers every row number above it too. A sampled anchor found missing is deleted with the absent rows, and the batch-median rule below replaces it from the same chunk.
5. **Wipe**, on `Replaced`: delete the generation row, end search's result sessions (`clear_sessions`, because the new generation reuses their document and message ids), emit `Reset`, and go to step 2.

Before step 1 and before every unit, the worker compares Contacts access with the one names were last refreshed for and refreshes them on a change or a Contacts notification, so a revocation clears names even while `chat.db` is unreadable. A separate 60-second deadline forces a fresh Contacts read even if a notification was missed; idle waits are capped at two seconds to detect permission changes. A failed Contacts enumeration preserves the last successful names, retries after five seconds, and does not pause message import or cache unmatched addresses from that failure. It logs only `StoreError::code`. A `CoverageChanged` the one-per-second throttle holds back wakes the idle worker, which emits it when due.

Mirroring unread marks: `unread(anchors)`, then one transaction sets `message.unread` on exactly the stored messages with those GUIDs (clearing through the partial `message_unread` index, never a scan of every message), and emits `Changed` for conversations whose marks changed. Message upserts leave the mark as it is. Test: `unread_follows_chat_db_until_read_here`.

Every complete read deletes the stored messages, decode failures, and sampled anchors it did not see in its range: the 24-hour recheck's `read_range`, reconciliation's `inventory`, and retries' `read_rows`. `read_new` and `read_history` read only rows not yet stored.

Applying rows: chats and participants are upserted (a new participant takes its contact from the lookup, cached by normalized address until the next names refresh) and grouped into conversations (rules below); a message row is inserted or, when its hash differs, updated; `Membership::Chats` makes it `visible` or `unsent`, `RecentlyDeleted` makes it `recently_deleted`, `Orphaned` deletes it; a reaction row replaces the stored state only if its row number is higher (an emoji reaction without its emoji stores an empty one, as the schema requires one); attachments and links are replaced, and the body's mentions are stored with it; `search.index` receives every text, link, and attachment-name change; `last_message_at` is recomputed for touched chats (their latest message) and conversations (below). The same commit moves the newest anchor to the highest committed row whose GUID is known and, while fewer than 15 sampled anchors exist, adds the batch's median row as one. After each commit: `Changed` with the touched conversation ids, and `CoverageChanged` at most once per second.

A message row whose number is stored under another GUID was replaced in place: the stored message is deleted (with its documents) in the same transaction, so `UNIQUE (generation_id, source_rowid)` never blocks a batch. Contact names a batch looked up are written only if access is still authorized inside its write transaction, so a batch never restores names a revocation cleared.

Conversation grouping (`domain/merge.rs`):

| Chat | Conversation key |
| --- | --- |
| Group chat with a `lookup_group` | `group:` + the lowest chat GUID sharing that `lookup_group` |
| Other group chat | `group:` + its chat GUID |
| One-to-one chat | `dm:` + its member's address, lowercased, and for phone numbers reduced to a leading `+` and digits |

One-to-one chats with the same normalized address across iMessage, SMS, and RCS therefore share one conversation; two group chats with the same members stay distinct. Only group chats are keyed by `lookup_group` (the decoder also sets it for one-to-one chats). Whenever a group chat joins, leaves, or is deleted from a lookup group, every stored group chat still in that group moves to the conversation keyed by their lowest GUID.

Tests: each schedule step on fixtures; crash between transactions resumes without duplicates; every `Content` and `Membership` variant applied; grouping table; wipe on each `Replaced` case of [continuity](../messages-source/README.md#rust-api).

```rust
pub fn conversations(&self, after: Option<SidebarCursor>, limit: u16, filter: SidebarFilter) -> Result<SidebarPage, StoreError>;
```

Conversations with at least one visible, unsent, or event message (`last_message_at` set), pinned first (by `pinned_at`, oldest first), then by `last_message_at` and id, both descending. `last_message_at` is the time of the conversation's latest such message, or of the latest tapback on one if that is later: the time of the `chat.db` row a stored reaction state came from, whether it added the tapback or removed it, since Messages raises a conversation in its list for both. A tapback on a message in Recently Deleted counts no more than the message does. Test: `a_tapback_or_its_removal_is_its_conversations_latest_activity`. While that tapback is later than every message of the conversation, `preview` is its line, in Messages' words: who ("You", a contact's first name, or else the sender's address), what they did, and to what, as in "You reacted 👍 to “see you at 7”" and "Alisa loved “yes nw”". What they did is "loved", "liked", "disliked", "laughed at", "emphasized", "questioned", "reacted <emoji> to", or "reacted with a sticker to"; a removal is "removed a heart from", "a like", "a dislike", "a laugh", "an exclamation", "a question mark", "removed <emoji> from", or "removed a sticker from". What it is on is the file at the part the tapback is on ("an image", "a movie", "an audio message", else "an attachment"; a link preview's own data file is not one), else the message's text in quotes, else its first file, else "a message". The wording of the added tapbacks and of the six removals is what `chat.db` holds for such rows, and the sidebar's "You" and name are as Messages showed them on 2026-11-30; the wording of a removed emoji, of a sticker, and of a removal in the sidebar follows the same pattern and was not seen there. Tests: `a_tapback_later_than_every_message_is_what_its_conversations_row_says`, `a_tapback_is_worded_as_messages_words_it`. `filter` `Unread` lists, in the same order and pages, only the conversations whose summary is `unread`, as Messages' View > Filter By > Unread does, and `keep` whether or not it is, so the conversation the reader is in stays listed once read; the unread set is read once per page from the few messages marked unread. Test: `the_unread_filter_lists_only_unread_conversations_and_the_one_kept`. `limit` is 1..=200, else `InvalidArgument`. One read transaction.

```rust
pub fn generation(&self) -> Result<Option<i64>, StoreError>;
```

The current generation, within which ids are valid; `None` before the first import. For [assistant](../assistant/README.md#invariants), which records it with every item it stores.

```rust
pub fn conversation(&self, id: ConversationId) -> Result<ConversationSummary, StoreError>;
pub fn conversation_by_key(&self, key: &ConversationKey) -> Result<ConversationSummary, StoreError>;
pub fn conversation_with(&self, addresses: &[String]) -> Result<Option<ConversationSummary>, StoreError>;
pub fn suggestions(&self, query: &str, limit: u16) -> Result<Vec<RecipientSuggestion>, StoreError>;
```

`NotFound` when the id or key is not in the current generation. `conversation_with` is the conversation a message to `addresses` belongs in, as Messages would choose it: of one address, the most recent one-to-one conversation whose member is that person; of more, the most recent group conversation whose members, the union of its chats', are exactly those people, each matched once with `sm_contacts::same`; `None` for no address or no such conversation. Test: `a_conversation_with_these_people_is_found_by_their_addresses`. `suggestions` lists at most `limit` (1..=200, else `InvalidArgument`) people for a trimmed, non-empty `query` (empty for a blank one): every address in Contacts (`Contacts::addresses`, with its contact's name; `Contacts` on a failed read), then every participant's (with its stored contact name), each normalized address once, Contacts first; kept when a word of the name starts with `query` (case-insensitively), or when the normalized address contains `query`'s digits (a query of digits and `+-(). `) or `query` itself; named ones first, by name, then by address. Test: `suggestions_are_contacts_then_people_messaged_matched_by_name_or_address`.

```rust
pub fn timeline(&self, id: ConversationId, before: Option<TimelineCursor>, limit: u16) -> Result<TimelinePage, StoreError>;
pub fn timeline_newer(&self, id: ConversationId, after: TimelineCursor, limit: u16) -> Result<TimelinePage, StoreError>;
```

- `timeline`: messages strictly before the cursor (by `sent_at`, then id), newest first, at most `limit` (1..=200): visible messages, unsent placeholders, and group events; never `recently_deleted`. `next` is `None` at the oldest message.
- `timeline_newer`: the same set strictly after the cursor, oldest first; `next` is `None` at the newest message. Used after jumping to an old message.
- Each is one index range scan on `conversation_message`. Test: a 100k-message conversation pages in under 20 ms per page in both directions on the reference Mac.

```rust
pub enum Shared { Photos, Links }   // derives Clone, Copy, Serialize, Deserialize, specta::Type
pub fn shared(&self, id: ConversationId, kind: Shared, before: Option<TimelineCursor>, limit: u16) -> Result<TimelinePage, StoreError>;
pub fn link_url(&self, id: LinkId) -> Result<String, StoreError>;
```

- `shared`: `timeline`'s messages, order, and paging, limited to those with a photo or video (an attachment whose `mime_type` is `image/*` or `video/*`; each message keeps only those attachments) or with a link. Test: `shared_pages_messages_with_photos_or_links_and_keeps_only_their_photos`.
- `link_url`: the link's original URL, for opening; `NotFound` for a stale id.

```rust
pub fn context(&self, message: MessageId, before: u16, after: u16) -> Result<ContextView, StoreError>;
```

The focus message plus up to `before` and `after` (each ≤ 50) neighbors in its conversation, oldest first. The focus may be `recently_deleted`; neighbors exclude other `recently_deleted` messages.

```rust
pub fn thread(&self, id: ConversationId, guid: &str) -> Result<Vec<MessageView>, StoreError>;
```

A reply thread as Messages shows one: the message with that GUID and every reply to it (`reply_to_guid`) in the conversation, oldest first, all of them, never `recently_deleted`. The original is absent when this Mac does not have it, and an unknown GUID gives none; `NotFound` for an unknown conversation. The messages are found by GUID through `message`'s indexes, never by a scan of the conversation. Every view's `replies` counts the same replies, whichever method returned it, so a message outside any thread has 0. Test: `a_thread_is_its_message_and_every_reply_and_each_counts_the_replies`.

```rust
pub fn transcript(&self, id: ConversationId, from: UnixMs, to: UnixMs) -> Result<Vec<MessageView>, StoreError>;
```

Visible and unsent messages with `from <= sent_at < to`, oldest first, at most 10,000; for the post-MVP assistant.

```rust
pub fn send_target(&self, key: &ConversationKey) -> Result<SendTarget, StoreError>;
pub fn sent_messages(&self, key: &ConversationKey, from: UnixMs, to: UnixMs) -> Result<Vec<SentMessage>, StoreError>;
pub fn unread_in_messages(&self, guid: &str, by: UnixMs) -> Result<Option<String>, StoreError>;
```

- `send_target`: the conversation's iMessage chat if it has one, else its chat with the latest `last_message_at`; recipients are that chat's member addresses, sorted; `generation` is the current generation id, so sending can refuse an operation queued against an earlier one. `NotFound` for an unknown key.
- `sent_messages`: visible messages (not events) from the user in that conversation with `from <= sent_at <= to` (`0 <= to − from <=` 10 minutes, else `InvalidArgument`), oldest first, all of them, with an empty `body` for an attachment-only message and each attachment's name (empty when it has none) in `attachments`, by part. `NotFound` for an unknown key. Used by sending to observe its sends.
- `unread_in_messages`: the GUID of the newest visible message `chat.db` marks unread (`message.unread`, mirrored as below) in the conversation the current generation's message `guid` is in, while its `sent_at` is no later than `by`; `None` when none is unread there or the newest is newer. Marks read here (`conversation_read`) are not consulted: these are Messages' own. One read, starting from the few unread messages (`message_unread`). `NotFound` when the current generation has no message `guid`. Sending calls it after a send or a local read to mark the conversation read in Messages ([sending](../sending/README.md#rust-api)). Test: `messages_unread_marks_are_found_only_up_to_a_time_whatever_is_read_here`.

```rust
pub fn coverage(&self) -> Result<Coverage, StoreError>;
```

Counts over the current generation; `history` is `NotStarted` before a generation exists, `Complete` once `history_completed_at` is set, and otherwise `Running` with `total_rows = history_start_rowid + 1 − bounds().min_rowid` and `done_rows = history_start_rowid + 1 − history_cursor_rowid` (row numbers, so gaps count; `min_rowid` is 1 when the source is unavailable). Works when the source is unavailable (reports its status).

```rust
pub fn pin(&self, key: &ConversationKey) -> Result<(), StoreError>;
pub fn unpin(&self, key: &ConversationKey) -> Result<(), StoreError>;
```

Idempotent; `pin` keeps the original `pinned_at` when already pinned. Emits `Changed` with the conversation's id. `NotFound` when the key is not in the current generation.

```rust
pub fn mark_read(&self, key: &ConversationKey, through: UnixMs) -> Result<(), StoreError>;
pub fn local_reads(&self) -> crossbeam_channel::Receiver<(String, UnixMs)>;
```

`mark_read` checks the newest visible message marked unread by Messages and advances `conversation_read` in one transaction. Nothing changes if there is none, it was already read here, or it is newer than `through` (the latest message shown). Otherwise it records `through` capped at `last_message_at`, emits `Changed` with the conversation id after commit and publishes that unread message's GUID and `sent_at` to `local_reads` for [sending](../sending/README.md#rust-api). A later unread message makes the summary unread again. `NotFound` when the key is not in the current generation. Tests: `unread_follows_chat_db_until_read_here`, `only_a_new_local_read_through_the_newest_unread_message_requests_sync`.

```rust
pub fn attachment_file(&self, id: AttachmentId) -> Result<AttachmentFile, StoreError>;
pub fn refresh_attachment(&self, id: AttachmentId) -> Result<Availability, StoreError>;
```

`refresh_attachment` re-checks availability with `attachment_availability`, stores a change in one transaction, and emits `Changed` for its conversation when it changed.

```rust
pub fn contact_details(&self, participant: ParticipantId) -> Result<Option<ContactDetails>, StoreError>;
pub fn contacts_access(&self) -> ContactsAccess;
pub fn request_contacts_access(&self) -> ContactsAccess;
pub fn events(&self) -> crossbeam_channel::Receiver<StoreEvent>;
```

`request_contacts_access` shows the system prompt once (blocking until answered), refreshes names, and returns the result. Names are refreshed for every participant at launch, when access changes (the worker compares access before each unit), on each Contacts change notification, and every 60 seconds, in one transaction; each refresh discards the integration's saved snapshot first. Denied access clears names; a failed enumeration preserves them and is retried. A refresh emits `Changed` for conversations whose member, historical sender, or reaction sender names changed (resolved in one set-based query, so a grant or revocation that renames everyone stays fast), and `CoverageChanged` only when access changed. A contact card's display name is Contacts' formatted full name, else its nickname or company; a card with none of these is not matched, so a participant is never named after a different address on the same card. Successful deletions and removed addresses clear stale matches. Contacts come from all accounts available in macOS Contacts, including iCloud after macOS syncs it; Supermessage does not sign in to an Apple account or force iCloud to sync. The app bundle's `Info.plist` carries `NSContactsUsageDescription`, which macOS requires before it prompts. Tests cover missed notifications with an explicit scheduler clock, failed reads and recovery, and automatic rename/deletion/revocation through the worker.

`contact_details` reads the matched participant's local profile, or `None` when unmatched or access is not authorized; stale participant IDs return `NotFound` when authorized. Profiles contain a thumbnail image data URL (never a remote URL) and labeled fields: phone numbers, email and postal addresses, URLs, nickname, organization, department, job title, birthdays and other dates, relationships, social profiles, and instant-message addresses. Notes require Apple's separately approved entitlement and are not requested. Social profiles may omit their service, URL, username, or identifier; nullable Objective-C reads preserve the remaining fields instead of terminating the worker. A native `CNSocialProfile` fixture exercises this path without reading the user's Contacts store. Only profiles matched to message participants are persisted in `participant.contact_details`, added by [0006_message_store_contact_details.sql](../../../core/migrations/0006_message_store_contact_details.sql). Photo-only and field-only edits also emit `Changed`; revocation, deletion, removed addresses, and source-generation wipes clear the stored profile. Photos and fields never enter logs, diagnostics, or network requests.

### Events

| Event | Tauri name | Emitted when |
| --- | --- | --- |
| `local_reads()` | None (Rust only) | Once per committed local read; no replay on launch or import, no GUID in bridge events or logs |
| `StoreEvent::Ready` | `message-store-ready` | Step 2 of the schedule completes, once per launch and again after each wipe. Rust subscribers (sending) subscribe before `start`; the webview can attach after it fires, so no UI depends on it: queries fetch after `eventsReady()`, and `message-store-changed` and `message-store-reset` keep them current |
| `StoreEvent::Changed { conversations }` | `message-store-changed` | After each commit that touched those conversations |
| `StoreEvent::CoverageChanged` | `message-store-coverage-changed` | Counts or progress changed; at most once per second |
| `StoreEvent::Reset` | `message-store-reset` | After a wipe commits; every id is stale |

### Tauri commands

```rust
pub async fn get_coverage(app: State<'_, App>) -> Result<Coverage, CommandError>;
pub async fn get_contact_details(app: State<'_, App>, participant: ParticipantId) -> Result<Option<ContactDetails>, CommandError>;
pub async fn get_contacts_access(app: State<'_, App>) -> Result<ContactsAccess, CommandError>;
pub async fn request_contacts_access(app: State<'_, App>) -> Result<ContactsAccess, CommandError>;
pub async fn suggest_recipients(app: State<'_, App>, query: String, limit: u16) -> Result<Vec<RecipientSuggestion>, CommandError>;
```

Each calls the method of the same name (`suggest_recipients` calls `suggestions`). The sidebar, timeline, context, and pin commands belong to [conversations](../conversations/README.md#tauri-commands).

### Client

None; [conversations](../conversations/README.md) and [app-shell](../app-shell/README.md) render this system's data.

## Db

### Local SQLite

Owns every table in [0001_message_store_init.sql](../../../core/migrations/0001_message_store_init.sql), plus `message.unread` and `conversation_read` from [0007_message_store_unread.sql](../../../core/migrations/0007_message_store_unread.sql) and `message.mentions` from [0009_message_store_mentions.sql](../../../core/migrations/0009_message_store_mentions.sql), which also makes a full reconciliation due at once, from the first row (a pass under way starts over): it re-reads every row whose hash changed, so the messages stored before mentions were read take theirs. The SQL is the authority.

| Table | Holds |
| --- | --- |
| `source_generation` | The single `chat.db` this copy came from: cursors, backfill and reconciliation progress |
| `source_anchor` | Rows that prove `chat.db` is still the same file: the newest committed row and up to 15 sampled older rows |
| `participant` | One address on one service, with its Contacts name when permitted |
| `conversation` | One thread as Messages.app shows it, with its stable key; `last_message_at` (its latest message or tapback) orders the sidebar |
| `chat`, `chat_participant` | `chat.db` chats, their members, and the conversation each belongs to |
| `message` | Current state of each message: body and the people it mentions (a JSON array of messages-source's `Mention`), timestamps, edit, unsend, and Recently Deleted state, reply target, or a group event, and whether `chat.db` marks it unread |
| `chat_message` | Which chats each message belongs to (many-to-many), including Recently Deleted membership |
| `conversation_message` | Timeline index: each message in its conversation, with `sent_at` copied for paging |
| `reaction` | Latest reaction state per sender per message part |
| `attachment`, `link` | Attachment metadata and availability (files stay in `~/Library/Messages`), and shared URLs with the preview metadata Messages stored |
| `decode_failure` | `chat.db` rows the decoder could not read, retried and reported in coverage |
| `conversation_pin` | Local pins, keyed by conversation key |
| `conversation_read` | Local read marks, keyed by conversation key: the latest message time read here |

Reads no other owner's tables. Writes search's tables only through `search.index`, plus the cascade from `message`, `link`, and `attachment` deletes.

### `chat.db`

None directly; read through [messages-source](../messages-source/README.md).
