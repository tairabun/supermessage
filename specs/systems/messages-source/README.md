Status: target

# Messages source

The only part of Supermessage that reads Apple's Messages database. It reports whether `chat.db` is readable, detects when it has been replaced, and turns its rows into plain Rust values for the [message-store](../message-store/README.md), with hints when something changed. It never writes Apple's files and owns no tables in Supermessage's database.

## Ownership

### Owns

- Every read of `~/Library/Messages/chat.db`, through `sm-imessage-db`, the only crate that depends on `imessage-database` 5.0.1 ([decoder ADR](../../../adrs/2026-11-17-imessage-database-decoder.md)).
- The decoded row model (`sm_source::model`), Apple-time conversion, the content hash, the required-columns check, and the continuity rule.
- The file watcher on `chat.db` and `chat.db-wal`, and the status poller.
- Tauri command file `client/src-tauri/src/commands/source.rs`.

### Does not own

| Concern | Owner |
| --- | --- |
| Storing, reconciling, and serving messages; when to read | [message-store](../message-store/README.md) |
| Reading attachment files for thumbnails | [conversations](../conversations/README.md) |
| Permission onboarding screens | [app-shell](../app-shell/README.md) |
| Automation permission and sending into Messages | [sending](../sending/README.md) |

### Invariants

- **Apple's database is read-only.** `chat.db` is opened with `SQLITE_OPEN_READONLY`, and nothing in Supermessage writes under `~/Library/Messages` ([ARCHITECTURE.md](../../ARCHITECTURE.md#the-laws)). Enforced by `sm-imessage-db` being the only code that opens it and a test that the open flags are read-only.
- **A failure is never an empty history.** Missing permission, a missing file, an unreadable page, or a missing required column is a typed error, never zero rows, so the message-store never mistakes it for deletion. Enforced by a test per `SourceStatus` variant.
- **Every read is one short read transaction.** Each method call reads at most one batch inside its own transaction, so Messages' write-ahead-log checkpoint is never blocked and no copy of `chat.db` is ever made ([docs/architecture.md](../../../docs/architecture.md) §5). Enforced by batch limits on every method.
- **Replacement is decided by anchor rows, never by a row count.** Deleting the newest message lowers the count without replacing anything, and a restored older copy keeps old rows while reusing the row numbers of everything after it. Enforced by unit tests of each `continuity` case.
- **A batch never mixes two files.** Every read takes the caller's anchors and checks them inside the same read transaction as the rows it returns, and the connection is reopened whenever `chat.db`'s inode changes, so rows from a replacement file are never returned under the old file's anchors. Enforced by a test that swaps the file between two reads.
- **Undecodable rows are reported, not skipped.** Each comes back as a `DecodeFailure` with its row number, so the message-store can record and retry it. Enforced by the fixture with a corrupt attributed body (`inventory_reports_undecodable_rows_as_failures` in [core/domains/source/tests/source.rs](../../../core/domains/source/tests/source.rs)).
- **Decoder types never leave `sm-imessage-db`.** It converts them to `sm_source::model` types, so the decoder can be replaced without touching anything above this system.
- **One time conversion.** Apple stores nanoseconds since 2001-01-01 UTC; `sm-imessage-db` converts to Unix milliseconds (`ns / 1_000_000 + 978_307_200_000`), and nothing else sees Apple time. Enforced by unit tests at the epoch and today.

### Depends on

- `imessage-database` 5.0.1, only inside `sm-imessage-db`.
- `sha2` for the content hashes and the schema fingerprint; `serde_json` for the hashes' canonical encoding.
- [infra](../../ARCHITECTURE.md#infra): `Bus` for events, `spawn_worker` for the status poller.

### Code

```text
core/integrations/imessage_db/        sm-imessage-db
├── src/
│   ├── lib.rs                        opens chat.db read-only; every query against Apple's tables
│   ├── model.rs                      the model types below (re-exported by sm-source)
│   ├── convert.rs                    imessage-database types → model; Apple time; content hash
│   ├── fixture.rs                    synthetic chat.db builder for tests (feature `fixture`)
│   └── tests.rs                      decoding of every Content and Membership variant
└── fixtures/                         attributedBody and payload_data blobs from Apple's archivers, and their generator
core/domains/source/                  sm-source
├── src/
│   ├── api.rs                        Source and its methods
│   ├── service.rs                    connection and status reporting, status poller, file watcher, batch limits
│   └── domain/                       pure rules: continuity, required columns, schema fingerprint
└── tests/source.rs                   statuses, continuity, file swap, ranges, inventory, attachments, events
client/src-tauri/src/commands/source.rs   get_source_status, the source-status-changed event
```

### Current gaps

- [ ] Decoder tests run on synthetic fixtures: macOS 15's schema with `attributedBody` and `payload_data` blobs written by Apple's archivers on macOS 26. The program 1 spike supplies real `chat.db` fixtures from macOS 15, 26, and 27 and validates every `Content` and `Membership` variant against what Messages.app shows.
- [ ] The program 1 spike confirms that `chat.db`'s `message` table uses `AUTOINCREMENT` and that a Time Machine restore rolls its counter back with the rows. Without `AUTOINCREMENT`, `continuity` needs another way to tell a deleted newest message from a restore.
- [ ] The program 1 spike confirms how Recently Deleted appears in `chat.db` (`chat_recoverable_message_join`) and what `chat_lookup` links, on macOS 15, 26, and 27.
- [ ] The program 1 spike confirms that `attachment.transfer_state` is 5 once a file is on disk and another value while it waits in iCloud, which `NotDownloaded` relies on.
- [ ] Rows the model has no variant for are `DecodeFailure { code: Other }`: poll votes and updates, FaceTime and SharePlay rows, chat-background and phone-number changes, location sharing, and kept audio messages. They need `Content` or `GroupEvent` variants before message-store can show them.

## Interfaces

### Types

```rust
pub type RowId = i64;    // chat.db message ROWID
pub type UnixMs = i64;

#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub enum SourceStatus {
    Ready,
    NeedsFullDiskAccess,                               // open fails with a permission error
    MessagesNotSetUp,                                  // no chat.db
    UnsupportedSchema { missing_columns: Vec<String> },// required column absent
    Unreadable { code: String },                       // any other open or read failure; content-free code
}

#[derive(Debug, thiserror::Error)]
pub enum SourceError {
    #[error("unavailable")] Unavailable(SourceStatus), // code source.unavailable; retryable when status changes
    #[error("busy")] Busy,                             // code source.busy; SQLITE_BUSY after 5 s; retryable
    #[error("replaced")] Replaced,                     // code source.replaced; the anchors fail `continuity`; the caller re-imports
    #[error("invalid argument")] InvalidArgument,      // code source.invalid_argument; a limit, row list, or anchor list outside its range; not retryable
}

pub struct Anchor { pub rowid: RowId, pub guid: String }
pub enum Continuity { Same, Replaced }
pub struct Bounds { pub min_rowid: RowId, pub max_rowid: RowId }
pub struct SchemaFingerprint(pub String);               // hex SHA-256 of sorted "table.column" names

#[derive(Clone, PartialEq, Serialize, specta::Type)]
pub enum Service { IMessage, Sms, Rcs, Satellite, Other(String) }

pub struct Batch {
    pub rows: Vec<DecodedRow>,          // ordered as the method states
    pub failures: Vec<DecodeFailure>,
    pub chats: Vec<ChatRow>,            // every chat any row in `rows` belongs to
}

pub struct DecodedRow {
    pub rowid: RowId,
    pub guid: String,
    pub membership: Membership,
    pub sender: Sender,
    pub service: Service,
    pub sent_at: UnixMs,
    pub delivered_at: Option<UnixMs>,
    pub read_at: Option<UnixMs>,
    pub edited_at: Option<UnixMs>,
    pub content: Content,
    pub hash: [u8; 32],                 // SHA-256 over every field above except rowid
}

pub enum Membership {
    Chats(Vec<String>),                 // chat GUIDs from chat_message_join
    RecentlyDeleted(Vec<String>),       // chat GUIDs from chat_recoverable_message_join
    Orphaned,                           // in no chat; treated as deleted
}

pub enum Sender { Me, Handle { address: String, service: Service } }

pub enum Content {
    Message {
        body: Option<String>,           // decoded visible text; None when unsent or attachment-only
        unsent: bool,
        reply_to: Option<String>,       // thread originator GUID
        attachments: Vec<DecodedAttachment>,
        links: Vec<DecodedLink>,
        mentions: Vec<Mention>,         // the people the body mentions, in its order; left out of the hash when empty
    },
    Reaction {
        target_guid: String,
        target_part: u16,
        kind: ReactionKind,
        emoji: Option<String>,          // Some only for ReactionKind::Emoji
        removed: bool,                  // true for a removal row
    },
    GroupEvent(GroupEvent),
}

#[derive(Clone, Serialize, specta::Type)]
pub enum ReactionKind { Love, Like, Dislike, Laugh, Emphasize, Question, Emoji, Sticker }

#[derive(Clone, Serialize, Deserialize, specta::Type)]
pub enum GroupEvent {
    Renamed { name: Option<String> },
    MemberAdded { address: String },
    MemberRemoved { address: String },
    MemberLeft { address: String },
    PhotoChanged,
}

#[derive(Clone, Copy, Serialize, specta::Type)]
pub enum Availability { Available, NotDownloaded, Missing }

pub struct DecodedAttachment {
    pub guid: String,
    pub part: u16,
    pub name: Option<String>,           // transfer name shown to the user
    pub mime_type: Option<String>,
    pub uti: Option<String>,
    pub total_bytes: Option<u64>,
    pub path: Option<PathBuf>,          // absolute, under ~/Library/Messages/Attachments
    pub availability: Availability,
}

pub struct DecodedLink { pub part: u16, pub url: String, pub title: Option<String>, pub site_name: Option<String> }

#[derive(Clone, Serialize, Deserialize, specta::Type)]
pub struct Mention { pub start: u32, pub end: u32, pub address: String }  // body[start..end] in UTF-16 code units; the address Messages mentions them by

pub struct ChatRow {
    pub guid: String,
    pub service: Service,
    pub identifier: String,             // chat_identifier
    pub display_name: Option<String>,   // user-set group name
    pub is_group: bool,
    pub members: Vec<Handle>,           // excluding the user
    pub lookup_group: Option<String>,   // chats Apple's chat_lookup links into one conversation share this value: the GUID of the group's highest-ROWID chat
    pub hash: [u8; 32],                 // over every field above
}

pub struct Handle { pub address: String, pub service: Service }

pub struct DecodeFailure { pub rowid: RowId, pub guid: Option<String>, pub code: DecodeErrorCode }
pub enum DecodeErrorCode {
    AttributedBody,      // attributedBody is set, text is not, and neither decoder recovers any text
    Typedstream,         // an edited or unsent row whose message_summary_info (edit history) does not decode
    PayloadData,         // a URL preview whose payload_data is not a keyed archive
    MissingColumnValue,  // a required value is NULL or of the wrong type, or a referenced handle row is absent
    Other,               // a row with no model variant (see Current gaps) or a malformed reaction target
}

pub struct InventoryEntry { pub rowid: RowId, pub guid: String, pub hash: [u8; 32] }
pub struct Inventory { pub entries: Vec<InventoryEntry>, pub failures: Vec<DecodeFailure> }

/// Every chat.db message row with `from <= rowid <= covered_to` is in `rows`/`entries` or in `failures`.
pub struct RangeRead<T> { pub items: T, pub covered_to: RowId, pub done: bool }

#[derive(Clone)]
pub enum SourceEvent { StatusChanged(SourceStatus), Changed }
```

Decoding rules, all in `sm-imessage-db`:

- **Sender:** `Me` when the row is from the user or names handle 0, as the decoder treats handle 0; otherwise the `handle` row's address and service.
- **Content:** a tapback (`associated_message_type` 1000, 2000–2007, 3000–3007) is a `Reaction` whose target comes from `associated_message_guid` (`p:<part>/<guid>`); a row with a non-zero `item_type` is a `GroupEvent` (`MemberLeft` names the sender, or `destination_caller_id` when the sender is the user), or `Other` when no variant fits; everything else is a `Message`. `body` drops the attachment and app placeholders (U+FFFC, U+FFFD) and is `None` when nothing else remains. `edited_at` is set only when a part was edited, not for an unsend. An attachment's `part` is the body part that names its transfer GUID, else its position among the row's attachments. `links` is the URL preview from `payload_data` when the row is one, else every link in the body text; a keyed archive without link metadata (a preview not yet fetched) gives no preview link and keeps the row and its text. `mentions` is each range of the body Messages marked as a mention (`__kIMMentionConfirmedMention`, whose value is the person's address; [mentions ADR](../../../adrs/2026-11-28-mentions-are-made-in-messages-own-field.md)), placed in `body` as it is shown, placeholders dropped, and counted in UTF-16 code units, as the client indexes text; an unsent row has none. Test: `mentions_are_placed_in_the_visible_text_in_utf16`.
- **Hashes:** SHA-256 over the JSON (`serde_json`) of the hashed fields in declaration order; the model has no maps or floats, so equal values hash equally in every run. An empty `mentions` is left out, so a row that mentions no one hashes as it did before mentions were read. Tested against pinned values.

### Rust API

```rust
impl Source {
    pub fn open(path: PathBuf) -> Source;
}
```

Records the path (default `~/Library/Messages/chat.db`) and starts the status poller. Does no I/O on the caller's thread and never fails; `status()` reports problems.

```rust
pub fn status(&self) -> SourceStatus;
```

Opens (or reuses) the read-only connection and checks the required columns: every `chat.db` column the reads use, including `sqlite_sequence` (`chat_lookup` is optional). A permission error opening the file is `NeedsFullDiskAccess`, a missing file `MessagesNotSetUp`, a missing required column `UnsupportedSchema`, and any other failure `Unreadable` with `code` `sqlite.<ErrorCode>` or `io.<ErrorKind>`. A lock that outlasts the busy timeout is `Ready`: the file is readable. Returns within 1 s. While the result is not `Ready`, the poller re-checks every 2 s, and it re-checks after every file-watcher hint, emitting `StatusChanged` when it changes, so granting Full Disk Access is noticed without a restart. Test: denied, missing file, removed column, and ready fixtures each return their variant.

```rust
pub fn schema_fingerprint(&self) -> Result<SchemaFingerprint, SourceError>;
```

Hashes the sorted `table.column` names of `chat.db`. Stored with each import generation for diagnostics.

```rust
pub fn continuity(&self, anchors: &[Anchor]) -> Result<Continuity, SourceError>;
```

`anchors[0]` is the newest committed row; the rest (up to 15) are older rows sampled across history. In one read transaction it reads each anchor's row and the `message` entry of `sqlite_sequence` (the highest row number the file has ever assigned), then applies the first rule that matches:

| # | Condition | Result | Typical cause |
| --- | --- | --- | --- |
| 1 | Counter < `anchors[0].rowid` (the highest anchor row number, whatever the order) | `Replaced` | Restored from an older copy, e.g. Time Machine |
| 2 | Any anchor row exists with a different GUID | `Replaced` | `chat.db` recreated, e.g. after deleting `~/Library/Messages` |
| 3 | Any anchor row exists with its GUID | `Same` | Normal use, including a deleted newest message; new messages, including ones synced from other devices, sit above `anchors[0]` |
| 4 | Every anchor row is missing | `Replaced` | A different file, or every sampled message was deleted; re-importing is the safe answer |

An empty `anchors` (an empty `chat.db` at import) is `Same`. Tests: each rule on fixtures, including a deleted newest message and a different file whose anchor rows are missing.

```rust
pub fn bounds(&self) -> Result<Option<Bounds>, SourceError>;
```

The lowest and highest message row numbers present; `None` when `chat.db` has no messages. Used for history progress.

```rust
pub fn read_new(&self, anchors: &[Anchor], after: RowId, limit: u32) -> Result<RangeRead<Batch>, SourceError>;
pub fn read_history(&self, anchors: &[Anchor], before: RowId, limit: u32) -> Result<RangeRead<Batch>, SourceError>;
pub fn read_range(&self, anchors: &[Anchor], from: RowId, to: RowId, limit: u32) -> Result<RangeRead<Batch>, SourceError>;
pub fn read_rows(&self, anchors: &[Anchor], rowids: &[RowId]) -> Result<Batch, SourceError>;
```

- `read_new`: rows with `rowid > after`, ascending, at most `limit` (1..=1000). `covered_to` is the last row number read; `done` when no row is above it.
- `read_history`: rows with `rowid < before`, descending, at most `limit` (1..=1000). `covered_to` is the lowest row number read; `done` when no row is below it.
- `read_range`: rows with `from <= rowid <= to`, ascending, at most `limit` (1..=5000); `done` when `covered_to == to`.
- `read_rows`: exactly the listed rows (at most 1000), for decode retries; a listed row that no longer exists is absent from both `rows` and `failures`.

Each call is one read transaction that first applies `continuity` to `anchors` and fails with `Replaced` unless it is `Same`; before each call the connection is reopened if `chat.db`'s inode changed. A limit, row list, or anchor list (more than 16) outside its range fails with `InvalidArgument` before any read: a caller bug, never a shorter read. `chats` holds every chat referenced by the returned rows. Errors: `Unavailable` when status is not `Ready`, `Busy` when `chat.db` stays locked for 5 s, `Replaced`, `InvalidArgument`. Tests: ordering, limits, `covered_to` across gaps in row numbers, and a decoded-row fixture per `Content` and `Membership` variant on macOS 15, 26, and 27 fixtures.

```rust
pub fn inventory(&self, anchors: &[Anchor], from: RowId, limit: u32) -> Result<RangeRead<Inventory>, SourceError>;
```

Row number, GUID, and hash of rows with `rowid >= from`, ascending, at most `limit` (1..=5000), in one read transaction that checks `anchors` like the reads above; `done` when `covered_to` is the highest row. A row that cannot be decoded is in `failures`, not `entries`: it exists, so the caller must not delete it. The hash is the same as `DecodedRow::hash`, so a changed edit, unsend, receipt, or Recently Deleted move shows up as a different hash.

```rust
pub fn chats(&self, anchors: &[Anchor]) -> Result<Vec<ChatRow>, SourceError>;
```

Every chat with its members, in one read transaction that checks `anchors`. Used by full reconciliation to catch renamed, deleted, or re-linked chats that no new message mentions.

```rust
pub fn unread(&self, anchors: &[Anchor]) -> Result<Vec<String>, SourceError>;
```

GUIDs of the newest 1000 messages Messages counts as unread, newest first: `is_read = 0`, `is_from_me = 0`, `item_type = 0`, `is_finished = 1`, and `is_system_message = 0`, the filter of Messages' own unread index, so the read is one covering index scan. One read transaction that checks `anchors` like the reads above. Test: read, sent, event, and system rows are excluded, newest first, and other anchors are `Replaced`.

```rust
pub fn attachment_availability(&self, path: &Path) -> Availability;
```

`Available` when the file exists and is readable; `NotDownloaded` when the path is set but the file is absent and `chat.db` marks it as not yet downloaded (an `attachment` row with that `filename`, absolute or `~`-relative, whose `transfer_state` is not 5); `Missing` otherwise. File metadata only; never reads the file's content.

```rust
pub fn events(&self) -> crossbeam_channel::Receiver<SourceEvent>;
```

Subscribes to this system's `Bus`.

`Source` is a cheap `Clone` handle: clones share one connection, poller, and bus. The poller thread also runs the file watcher, and both stop when the last clone is dropped.

### Events

| Event | Tauri name | Emitted when |
| --- | --- | --- |
| `SourceEvent::StatusChanged(SourceStatus)` | `source-status-changed` | Any call (the poller's, `status()`, or a read) sees a different status than last reported; the first check after `open` always reports |
| `SourceEvent::Changed` | not forwarded to the UI | The file watcher, which stats `chat.db` and `chat.db-wal` every 250 ms, sees either's inode, length, or modification time change; at most one per 250 ms. It polls because FSEvents reports a write only when the writer closes the file, and Messages keeps `chat.db` open (measured on macOS 26: a live Messages write produced no FSEvent); a kqueue watch on the directory sees only entries created or removed. The message-store also refreshes every 60 s |

### Tauri commands

```rust
pub async fn get_source_status(app: State<'_, App>) -> Result<SourceStatus, CommandError>;
```

Calls `status()`. Used by app-shell onboarding and the coverage indicator.

### Client

None; [app-shell](../app-shell/README.md) renders source status.

## Db

### Local SQLite

None.

### `chat.db`

Read-only, through `sm-imessage-db` only:

| Table | Read for |
| --- | --- |
| `message` | Rows, bodies, timestamps, edit and unsend state, reactions (`associated_message_*`), group events, reply targets, unread marks |
| `chat`, `chat_handle_join`, `handle` | Chats, members, addresses |
| `chat_message_join` | Membership |
| `chat_recoverable_message_join` | Recently Deleted membership |
| `chat_lookup` | Chats Apple links into one conversation |
| `message_attachment_join`, `attachment` | Attachment metadata, paths, and `transfer_state` |
| `sqlite_sequence` | The `message` counter for `continuity` |
| `sqlite_schema` with `pragma_table_info` | Column names for the required-columns check and the schema fingerprint |
