Status: target

# Search

Turns a typed query into every matching message, link, or attachment in the [message-store](../message-store/README.md), and the conversations it names, filtered and ranked, with provenance back to the exact message. It must feel instant (p95 under 100 ms for the first page on a one-million-message index, [docs/architecture.md](../../../docs/architecture.md) §12) and never miss a literal match.

## Ownership

### Owns

- Every table in [0002_search_init.sql](../../../core/migrations/0002_search_init.sql).
- Query parsing, filter resolution, ranking, snippets, result sessions, typo suggestions, conversation-name matches, and saved searches.
- The index-rebuild worker for normalization changes.
- Tauri command file `client/src-tauri/src/commands/search.rs` and client feature `client/src/features/search/` (the search palette, opened with /).

### Does not own

| Concern | Owner |
| --- | --- |
| Message rows and their lifecycle; deciding when text changes | [message-store](../message-store/README.md) |
| The context shown in the preview pane; opening a hit in its conversation | [conversations](../conversations/README.md) |
| Embeddings and answers over results | assistant (post-MVP) |
| Connections and migrations | [infra](../../ARCHITECTURE.md#infra) |

### Invariants

- **Deleted text never stays searchable.** Documents reference message-store rows with `ON DELETE CASCADE`, the `search_document_deindex` trigger removes their index rows, and message-store calls `index` in the transaction that changes text. Enforced by the review script and the edit/unsend/delete tests.
- **Literal results are complete and pages are stable.** The first page materializes every matching document id in rank order into a result session; later pages slice that list, so new messages or changing ranks cannot skip or repeat a hit, and the total is exact. Enforced by a test that pages through 10,000 matches while messages are imported.
- **Typo expansion never truncates literal results.** Suggestions are a separate call with a fixed budget, shown as a separate labeled group.
- **Quoted phrases, domains, and identifiers are never rewritten.** Only unquoted words get suggestions.
- **The index holds normalized text; the screen shows the message store's original.** Normalization (NFKC, lowercase) is versioned in `search_index_state`; a version change rebuilds that kind. Snippets are cut from the original text. Highlights and typo suggestions compare text with the diacritics the index drops (`unicode61 remove_diacritics 2`: those on Latin letters) removed, so they agree with what matched.
- **No unbounded scan per keystroke.** URL fragments need 3 characters (trigram); a shorter URL query returns nothing rather than scanning.
- **Queries are never logged or sent anywhere.**

### Depends on

- [message-store](../message-store/README.md) tables, read by SQL (listed under Db). No Rust dependency: message-store depends on search, not the reverse.
- `sm-ids` for identifiers; [infra](../../ARCHITECTURE.md#infra): `Db`, `Bus`, `spawn_worker`.

### Code

```text
core/domains/search/                  sm-search
└── src/
    ├── api.rs                        Search and its methods
    ├── service.rs                    result sessions, rebuild worker
    ├── domain/
    │   ├── parse.rs                  query language → Query
    │   ├── normalize.rs              NFKC + lowercase, versioned
    │   └── snippet.rs                snippet and highlight ranges on original text
    └── store.rs                      the only SQL against these tables; reads of message-store tables
client/src-tauri/src/commands/search.rs
client/src/features/search/
├── index.ts                          Palette, registerSearchCommands
├── commands.ts                       search.open, search.find, search.save, search.sort.cycle
├── queries.ts                        query keys, paging, saved-search mutations, event handlers
├── tokens.ts                         the parser's token split, for token-indexed problems and picks
└── components/                       Palette, FilterChips, ResultList, PreviewPane, SavedSearches
```

### Current gaps

- [ ] The first-page benchmark (`first_page_latency_at_100k_messages` in [tests/search.rs](../../../core/domains/search/tests/search.rs), `#[ignore]`) runs at 100,000 messages; the one-million-message p95 on the reference Mac is not yet measured.
- [ ] v1 is English-only ([MVP scope ADR](../../../adrs/2026-11-17-mvp-scope-and-ai-readiness.md)): Japanese and other CJK text is indexed as unbroken runs, so searching for part of a sentence in those languages does not match. Segmentation and short-query support are deferred.

## Interfaces

### Types

```rust
// all derive Clone, Serialize, Deserialize, specta::Type
pub struct SearchRequest {
    pub text: String,                     // the query language, as typed
    pub resolved: Vec<Resolution>,        // the user's choice for each ambiguous from:/in: token
    pub sort: Sort,
    pub time_zone: String,                // IANA name of the displayed time zone, for after:/before:
}
pub struct Resolution { pub token: u16, pub target: FilterTarget }   // token = the parser's token index: 0-based position among the whitespace-separated tokens of `text` (a quoted phrase or quoted filter value is one token), as in FilterChip.token and ParseProblem::Ambiguous.token, which callers echo
pub enum FilterTarget { Participant(ParticipantId), Me, Conversation(ConversationId) }
pub enum Sort { Relevance, Newest, Oldest }

pub struct ParsedQuery { pub chips: Vec<FilterChip>, pub problems: Vec<ParseProblem> }
pub struct FilterChip { pub token: u16, pub label: String }            // e.g. "From Alex Kim", "After Jan 1, 2026"
pub enum ParseProblem {
    Invalid { start: u16, end: u16, reason: InvalidReason },           // UTF-16 offsets into text
    Incomplete { start: u16, end: u16 },                               // e.g. "from:" with nothing after it
    Ambiguous { token: u16, candidates: Vec<Candidate> },              // at most 10
    NoMatch { token: u16 },                                            // from:/in: matches nobody
}
pub enum InvalidReason { UnknownFilter, BadDate, UnclosedQuote, EmptyQuery }
pub struct Candidate { pub target: FilterTarget, pub label: String, pub detail: String }   // detail: address or member list

#[serde(transparent)] pub struct SessionId(pub String);
pub enum DocumentKind { MessageText, Link, AttachmentName }
pub enum MatchedField { Body, Url, LinkTitle, AttachmentName }
pub struct Snippet { pub text: String, pub highlights: Vec<(u16, u16)> }   // UTF-16 ranges in text
pub struct SearchHit {
    pub kind: DocumentKind,
    pub message: MessageId,
    pub conversation: ConversationId,
    pub conversation_title: String,
    pub sender: Option<String>,           // display name or address; None when from the user
    pub from_me: bool,
    pub sent_at: UnixMs,
    pub matched: MatchedField,
    pub snippet: Snippet,
    pub url: Option<String>,              // original URL for link hits
    pub recently_deleted: bool,           // labeled; opens as a read-only preview
}
pub struct ConversationHit { pub conversation: ConversationId, pub title: String, pub members: String }   // members: the member list
pub struct SearchPage { pub session: SessionId, pub total: u64, pub offset: u32, pub next: Option<u32>, pub hits: Vec<SearchHit> }   // next: offset of the following page; None after the last
pub struct Suggestion { pub term: String, pub replacement: String }

pub struct SavedSearch { pub id: i64, pub name: String, pub text: String, pub created_at: UnixMs }

pub enum IndexChange {
    MessageText { message: MessageId, text: Option<String> },          // None removes the document
    Link { link: LinkId, message: MessageId, text: Option<LinkText> },
    AttachmentName { attachment: AttachmentId, message: MessageId, name: Option<String> },
}
pub struct LinkText { pub url: String, pub domain: String, pub title: Option<String>, pub site_name: Option<String> }

#[derive(Clone)]
pub enum SearchEvent { RebuildProgress { kind: DocumentKind, done: u64, total: u64 } }

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    #[error("invalid query")] InvalidQuery(Vec<ParseProblem>),   // search.invalid_query
    #[error("session expired")] SessionExpired,                   // search.session_expired; run the search again
    #[error("name taken")] NameTaken,                             // search.name_taken
    #[error("not found")] NotFound,                               // search.not_found
    #[error("db")] Db(#[from] InfraError),                        // search.db
}
```

Query language: words, `prefix*`, `"quoted phrases"`, `from:<name, address, or me>`, `in:<conversation title>`, `after:<YYYY-MM-DD>`, `before:<YYYY-MM-DD>`, `has:link`, `has:attachment`, `domain:<host>`. Filters combine with AND; words combine with AND.

- An unquoted word also matches the words it starts (`monit` finds `monitor`), and a document with the whole word ranks above one with only longer words; a single character matches only itself unless written `x*`, since the prefix indexes start at 2. A quoted phrase matches exactly.
- Tokens split on whitespace; a `"` starts a phrase that runs to the next `"`, and a filter value may be quoted (`from:"Alex Kim"`). Every word and phrase reaches FTS5 only as a quoted string, so `OR`, `NEAR(`, `-`, `*` inside a word, and `column:` are literal text; a word with no letters or digits is ignored.
- `<letters>:<value>` with any other key is `UnknownFilter`; `Re:` (nothing after the colon), `10:30`, and `https://…` are words.
- `after:` is inclusive and `before:` exclusive, each at the start of that day in `time_zone`; an unknown time zone makes the date `BadDate`.
- `has:` and `domain:` hold for the document's message; `domain:` compares the link's stored domain exactly, after dropping a leading `www.`.
- A query with no words and no filters is `EmptyQuery`. A query of filters alone matches every document of the matching messages.

### Rust API

```rust
impl Search {
    pub fn new(db: Db) -> Search;
    pub fn start(&self) -> Worker<()>;
}
```

`start` spawns `search-rebuild`. At launch it inserts a `search_index_state` row for any kind without one: at the current version and complete when there are no messages (an empty index is complete), else at version 0, so the messages that exist are indexed. For each kind whose `version` is older than the code's, it re-indexes that kind from message-store tables in batches of 1000 messages, one write transaction each, emitting `RebuildProgress`, then sets `completed_at`. A failed step is retried with doubling backoff (1 s up to 60 s) from the last committed batch until it succeeds or the worker stops.

```rust
pub fn index(&self, tx: &rusqlite::Transaction, changes: &[IndexChange]) -> Result<(), SearchError>;
```

Called only by message-store, inside its write transaction. For each change: `Some` text upserts the document (one per message text, link, or attachment) and its `search_text` row (and `search_url` row for links), normalized; `None` deletes the document. Message text of an unsent message is `None`; a `recently_deleted` message keeps its text. An unsent message has no documents at all: any change for a message whose `state` is `unsent` deletes every document of that message, including its links and attachment names. Test: edit, unsend, link change, and attachment rename each leave exactly the new text searchable.

```rust
pub fn parse(&self, text: &str, resolved: &[Resolution], time_zone: &str) -> ParsedQuery;
```

Pure parse plus resolution of `from:` and `in:` against participant names and addresses and conversation titles (case-insensitive prefix match; `in:` candidates newest conversation first). Never errors; problems are listed. Test: valid, incomplete, ambiguous, and invalid inputs.

```rust
pub fn retrieve(&self, request: &SearchRequest, limit: u16) -> Result<SearchPage, SearchError>;
pub fn page(&self, session: &SessionId, offset: u32, limit: u16) -> Result<SearchPage, SearchError>;
```

- `retrieve`: `InvalidQuery` if `parse` reports any problem. Otherwise runs one query that collects every matching document id in order (`Relevance`: bm25 with field weights body > link title > URL > attachment name and a small recency boost, or newest first when there are no words; `Newest`/`Oldest`: `sent_at`; ties by document id), stores it as a session, and returns the first `limit` (clamped to 1..=100) hits. A document matches when every word and phrase matches its `search_text` row, or, for a link, every one is a substring of its URL in `search_url` (skipped when any is shorter than 3 characters). A link hit's `matched` is `LinkTitle` when its title, site name, or domain contains a term, else `Url`. Sessions live 10 minutes after last use, at most 8 at once (least recently used evicted).
- `page`: hits `offset..offset + limit` of the session; `SessionExpired` when gone. A document deleted since the session started is skipped (a session keeps each document's message id, so a reused document id is skipped too), so a page can be shorter than `limit`, even empty, before the end; `total` is unchanged, and `next` is `offset + limit` until it reaches `total`. A hit's conversation is the `in:` conversation when the query has one, else the lowest-id conversation its message appears in, titled as message-store titles conversations.
- Test: pagination visits every match exactly once; first page p95 under 100 ms at one million messages for the fixture query set.

```rust
pub fn suggest(&self, text: &str) -> Vec<Suggestion>;
```

For each unquoted word that starts no vocabulary entry, so matches nothing (words made only of letters; `prefix*` words, phrases, filter values, and words with digits or punctuation are never replaced), up to 3 replacements within edit distance 2 from `search_vocab`, ranked by document frequency, computed within 30 ms; returns what it found when the budget runs out.

```rust
pub fn conversations(&self, text: &str) -> Result<Vec<ConversationHit>, SearchError>;
```

For a query of only words and phrases (any filter, or a problem, returns none), up to 10 conversations, newest first, whose title or member list contains every word (without a trailing `*`) and phrase as a substring, compared folded as highlights are (`aid` finds "Aidan Park", a group with Aidan in it, and "World aiding"). Titles are message-store's. Test: title, member, mid-word, and multi-word matches; a filter matches nothing.

```rust
pub fn saved_searches(&self) -> Result<Vec<SavedSearch>, SearchError>;
pub fn save_search(&self, name: &str, text: &str) -> Result<SavedSearch, SearchError>;
pub fn delete_saved_search(&self, id: i64) -> Result<(), SearchError>;
pub fn events(&self) -> crossbeam_channel::Receiver<SearchEvent>;
```

`save_search` fails with `NameTaken` for a duplicate name; `delete_saved_search` with `NotFound` for an unknown id.

```rust
pub fn clear_sessions(&self);
```

Ends every result session, so later `page` calls fail with `SessionExpired`. Message-store calls it after a wipe commits and before it emits `Reset`: the new generation reuses document and message ids, so an old session would otherwise page through unrelated rows.

### Events

| Event | Tauri name | Emitted when |
| --- | --- | --- |
| `SearchEvent::RebuildProgress` | `search-rebuild-progress` | After each rebuild batch |

### Tauri commands

```rust
pub async fn parse_query(app: State<'_, App>, text: String, resolved: Vec<Resolution>, time_zone: String) -> Result<ParsedQuery, CommandError>;
pub async fn search(app: State<'_, App>, request: SearchRequest) -> Result<SearchPage, CommandError>;      // retrieve, limit 50
pub async fn search_page(app: State<'_, App>, session: SessionId, offset: u32) -> Result<SearchPage, CommandError>;  // limit 50
pub async fn suggest_terms(app: State<'_, App>, text: String) -> Result<Vec<Suggestion>, CommandError>;
pub async fn search_conversations(app: State<'_, App>, text: String) -> Result<Vec<ConversationHit>, CommandError>;
pub async fn list_saved_searches(app: State<'_, App>) -> Result<Vec<SavedSearch>, CommandError>;
pub async fn save_search(app: State<'_, App>, name: String, text: String) -> Result<SavedSearch, CommandError>;
pub async fn delete_saved_search(app: State<'_, App>, id: i64) -> Result<(), CommandError>;
```

### Client

| Query key | Command | Invalidated by |
| --- | --- | --- |
| `['search', 'parse_query', text, resolved, time_zone]` | `parseQuery`, in app-shell's `useTimeZone`, which `SearchRequest.time_zone` and each hit's time also use | `message-store-changed` marks it stale without refetching (`refetchType: 'none'`), so new names resolve on the next keystroke; removed on `message-store-reset` |
| `['search', 'search', request]` | `search` | `message-store-changed` marks it stale without refetching, so re-running a query sees new messages while an open session never changes under the reader; removed on `message-store-reset` |
| `['search', 'search_page', session, offset]` | `searchPage` | `message-store-reset` (removed) |
| `['search', 'suggest_terms', text]` | `suggestTerms` | `message-store-changed` marks it stale without refetching, so the vocabulary is read again on the next keystroke; removed on `message-store-reset` |
| `['search', 'search_conversations', text]` | `searchConversations` | `message-store-changed` marks it stale without refetching; removed on `message-store-reset` |
| `['search', 'list_saved_searches']` | `listSavedSearches` | after `saveSearch` / `deleteSavedSearch` |

The `search` query is infinite: its first page comes from `search` and each later one from `searchPage(session, next)` (cached under its own key) until `next` is `null`, never by counting hits, since a page can be short or empty; an empty page is followed straight on. It is never refetched on window focus, and a `search.session_expired` page re-runs the search. A filter pick is kept with its token's text and dropped for good once an edit changes that token, so a pick never silently applies to a different filter. On `message-store-reset` the palette drops every pick and remounts its results, so no previous-generation hit or preview stays on screen; result rows are keyed by session, so a replaced session's hit is never previewed. The palette uses a 760 px-wide raised surface (clamped to the viewport), a compact 48 px query bar, a 45/55 result/context split and a keyboard-hint footer. Results retain their provenance labels in compact 58 px virtualized rows; highlighted query text uses the theme's yellow match token, and selected rows use blue/white. The palette debounces typing by 50 ms, shows filter chips and problems from `parseQuery`, lets the user pick a candidate for each `Ambiguous` problem, and shows `suggestTerms` results in a separate "Did you mean" group of buttons outside the result list box. With an empty query it lists saved searches; `search.save` names the query, showing `search.name_taken` inline. Conversations from `searchConversations` for the same query come first in the result list, under a "Conversations" heading (each row its title, its members when they differ, and "Conversation"), with the hits under "Messages". The first row is focused and selected as the results arrive, so arrows start from it and Enter opens it; hits wait for the conversations to settle, so none is ever inserted above it. A conversation's row id is unique to its list: React Aria's autocomplete does not move to a row whose id it already holds, so a conversation heading two queries' lists under one id would look selected in the second and not open on Enter. Enter on a conversation calls conversations' `selectConversation` and `focusComposer` and closes the palette, so its composer takes focus. The preview pane renders [conversations](../conversations/README.md#client)' `MessageContext` for the selected hit. Enter on a hit calls conversations' `openAtMessage`, so focus lands on that message in its timeline, selected for Return to open its actions, never back in the conversation searched from; on a `recently_deleted` hit it keeps the read-only preview, labeled "Recently deleted in Messages". Opening a result, a conversation or a hit, ends that search: the palette next opens with an empty query and no picks. Escape closes the palette and restores the previous selection and draft, keeping the query for the next time it opens. Opening the palette first focuses the selected conversation in the sidebar, so closing returns focus there, never to the Search button or other control that opened it. `search.find` opens it scoped to the selected conversation: the query becomes `in:"<title>" ` (the title cut at any `"`, which would end the quoted value; it still matches as a prefix) with that token picked as the conversation itself, so a conversation whose title starts the same way never resolves instead and no candidate is asked for; with no words yet it lists the conversation's messages newest first, and typing after the filter narrows them.

Registered keyboard commands ([app-shell](../app-shell/README.md#client)): `search.open` (/, which a text field with focus takes as text), `search.find` (⌘F, global, disabled until a selected conversation has loaded), `search.save` (⌘S while the palette is open), `search.sort.cycle` (⌘⇧S).

## Db

### Local SQLite

Owns every table in [0002_search_init.sql](../../../core/migrations/0002_search_init.sql); the SQL is the authority.

| Table | Holds |
| --- | --- |
| `search_document` | One searchable unit (message text, link, or attachment name) pointing at its message-store row; its id is the rowid in both indexes |
| `search_text` | FTS5 word index over normalized text, split on Unicode word boundaries; prefix indexes for 2 and 3 characters |
| `search_url` | FTS5 trigram index over URLs only, for fragments such as `pull/123` |
| `search_vocab` | Read-only view of indexed terms, the source of typo suggestions |
| `search_index_state` | Normalization version and completion per document kind |
| `saved_search` | Named query-language strings |

Document text by kind:

| Kind | `search_text.tokens` | `search_url.url` |
| --- | --- | --- |
| `message_text` | The message body | none |
| `link` | Title, site name, and domain | The original URL |
| `attachment_name` | The file name | none |

Reads, owned by [message-store](../message-store/README.md#db):

| Table | Read for |
| --- | --- |
| `message` | `sent_at`, sender, state, and the original body for snippets; `from:` filters |
| `conversation_message`, `conversation`, `chat`, `chat_participant` | `in:` filters, conversation titles and recency, conversation-name matches |
| `participant` | `from:` resolution and sender names |
| `link`, `attachment` | `domain:`, `has:link`, `has:attachment`; original URL and file name |

### `chat.db`

None.
