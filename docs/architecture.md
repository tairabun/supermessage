# Supermessage v1 architecture

Status: proposed architecture, November 16, 2026. This document defines the MVP and its release gates; it does not imply that the integrations or performance targets have been validated.

## 1. Product decision

Build a macOS messaging client that feels at home on the Mac, with a familiar Messages-style conversation interface, Superhuman-style keyboard speed, and excellent local search. The first release supports one Apple Messages account already configured on the user's Mac. Apple Messages remains responsible for account authentication, receiving messages, iCloud synchronization, and transport. Supermessage owns its interface, search index, drafts, and local organization.

The differentiator is dependable retrieval: find a remembered phrase, person, shared link, or attachment quickly, understand the surrounding conversation, and act without losing context. A more attractive search box is insufficient if messages are missing or results become stale.

The v1 promise is **complete indexing of supported message content available on this Mac**, with visible coverage and errors. It is not a guarantee that every message or attachment in iCloud has downloaded. Cloud-only history cannot be recovered by making the local index faster. Apple documents that initial Messages synchronization can take time. [Apple: Messages in iCloud](https://support.apple.com/en-gu/guide/icloud/mm0de0d4528d/icloud)

### Must ship

- Conversation list, readable conversation timeline, composer, drafts, text sending in existing one-to-one and group conversations, and reliable incoming updates. Both sending contexts must pass the release gate; new one-to-one composition ships only if separately validated.
- First-class global search, opened with /, with phrase, prefix, person, conversation, date, URL/domain, and attachment-type filters; keyboard selection and previews.
- Full initial import of available history, incremental refresh, and reconciliation of edits, unsends, deletions, and backfilled history.
- Shared-link results that index URLs, available preview titles/site names, and surrounding message context.
- Visible indexing coverage, graceful permission recovery, and no silent loss of results.
- Basic attachment viewing and explicit handling of unavailable files. A file dropped or pasted into a conversation is sent as a message of its own ([staged files ADR](../adrs/2026-11-25-files-are-sent-from-a-staged-copy.md)); a file is never part of an inline reply.
- Local processing and storage of message content; signed direct distribution and updates.

### Defer

iPhone/iPad clients, multiple accounts, Windows/web clients, search and input tuning for languages other than English (§6), cloud message synchronization, shared inboxes, the AI assistant (the program right after v1; §9), semantic/vector search, proactive agents, public APIs, bulk sends, scheduled sends, and full replication of Apple's group-management features are outside v1. OCR and document-content extraction are optional follow-on enrichment, not prerequisites for claiming that message text and available link metadata are indexed.

Read existing replies/reactions accurately. A message's own actions in Messages (tapbacks, Reply…, Forward…, Delete…) run through Messages' interface with Accessibility, finishing in Messages when they open its interface ([message actions ADR](../adrs/2026-11-20-message-actions-through-messages-ui.md)). An edit of one's own message is typed in Supermessage and finishes in Messages' editor, in the background ([edits ADR](../adrs/2026-11-26-edits-finish-in-the-background.md)). A person mentioned with `@` is mentioned by Messages itself, from its own field in the background, and mentions received are shown ([mentions ADR](../adrs/2026-11-28-mentions-are-made-in-messages-own-field.md)). Unsending and synchronizing read state are not in v1. Group creation and management are deferred. Unsupported actions should be absent or clearly handed off to Messages; a polished interface must not imply unsupported behavior.

## 2. Platform integration

There is no Apple-supported API that supplies a third-party client with the user's full personal iMessage inbox and history. Apple's Messages framework serves extensions within Messages; it is not an account-level inbox API. Apple Developer Technical Support explicitly confirms that iOS apps cannot fetch all SMS/iMessage conversations from Messages. TelephonyMessagingKit does not solve historical iMessage access. [Apple DTS](https://developer.apple.com/forums/thread/848299), [Messages framework](https://developer.apple.com/documentation/messages)

The practical macOS route is a local adapter that reads Messages data and invokes supported automation or accessibility operations for sends and other actions. This is an integration with an Apple application, not a stable Apple messaging service contract.

Decode the local database with the **`imessage-database` crate** (the library behind `imessage-exporter`), pinned to version 5.0.1 behind our own interface. Every decoded capability must pass our own tests on supported macOS versions. The crate only reads; sends go through a separate Messages automation integration. It is GPL-3.0-or-later, so the distributed client is too. [imessage-exporter](https://github.com/ReagentX/imessage-exporter)

Define an internal `MessagesAdapter` contract for capabilities, replacement check, history pages, change hints, attachment availability, send requests, and observable send status. UI and search code depend on this contract rather than upstream library types. Keep parsing, transport, and UI automation isolated so an OS change can disable an affected capability without disabling search.

Do not require users to disable SIP. Do not request Apple Account passwords or operate a cloud Mac signed into a user's account. Distribute outside the Mac App Store initially, with signing and notarization. Support macOS 15 Sequoia and later on Apple silicon; these are the macOS versions Apple still ships security updates for. Validate the permission flow on a clean machine of each.

## 3. System overview

```mermaid
flowchart TD
    A[Apple Messages and iCloud sync] --> B[Local Messages database and attachments]
    B --> C[Read-only adapter and decoder]
    C --> D[Background importer and reconciler]
    D --> E[App-owned SQLite data and search index]
    E --> F[TypeScript UI in a Tauri shell]
    F --> G[Durable local send queue]
    G --> H[Messages automation adapter]
    H --> A
    K[Signed updates] --> F
    E --> I[Assistant, after v1]
    I --> J[The reader's chosen model: any OpenAI-compatible HTTPS API]
```

Use a Tauri 2 shell with a React and TypeScript UI over a Rust core, built as a Cargo workspace with one crate per domain, integration, and infra component ([specs/ARCHITECTURE.md](../specs/ARCHITECTURE.md)). The Rust core owns all product logic (adapter, importer, store, search, send queue) and links the decoder in-process; the UI reaches it only through Tauri commands and receives updates as Tauri events, and the shell holds no product logic. macOS APIs without a web equivalent, such as Contacts, are called from Rust. Run parsing and index work off the UI thread. V1 is one application with internal modules and no dedicated daemon. Closing the window keeps the application running in the Dock and indexing; clicking the Dock icon reopens it, and opening at login is opt-in. Fully quitting stops indexing; the next launch catches up and reconciles before reporting freshness.

Core modules are adapter, importer, normalized store, search engine, conversation service, send queue, UI, and update client; the assistant follows v1. Each has a narrow interface and testable failure states. No search request needs a network round trip. Supermessage runs no server: its only network traffic is update downloads, content-free crash reports, and, after v1, the assistant's requests to the model the user chose (§9).

## 4. Local data model and ownership

Maintain an app-owned SQLite database with these logical tables:

| Entity | Essential data and purpose |
| --- | --- |
| Source | Local source generation, schema fingerprint, import checkpoints with the GUID at the newest one, last successful reconciliation |
| Conversation | One thread as Messages.app shows it: a person's one-to-one chats across iMessage, SMS, and RCS merge, and group chats Apple links together merge; title, members, observed activity. Distinct group conversations stay distinct even when membership matches |
| Participant/handle | Phone/email handles and optional contact mappings; do not merge identities using display names alone |
| Message/part | Source generation + message GUID identity, sender, timestamps, current decoded text, reply relationships, edit/unsend state, source hash |
| Message/conversation association | Preserve the source's many-to-many message-to-chat links; do not force a message into one conversation when the source associates several |
| Attachment/link | Message association, source reference, availability, MIME type/name, URL/domain, available preview metadata |
| Search document | Searchable current content plus provenance back to the message, part, link, or attachment |
| Local state | Drafts, local pins, saved searches, preferences, keyboard configuration, and, after v1, the assistant's chat with everything it read |
| Outgoing operation | Local operation UUID, recipient identity, intended payload, state, attempts, timestamps, observed source GUID |
| Index status | Counts, date coverage, decode failures, unavailable media, enrichment queues, schema/index version |

Keep normalized data and derived indexes transactionally consistent. A changed message must not leave its previous text searchable. Default to the current visible message state; do not make retained edit history or unsent content searchable as an accidental archive. A message in Messages' Recently Deleted is hidden from the timeline but stays searchable, labeled, until Messages removes it; if the user recovers it in Messages, it reappears. Preserve enough local provenance to explain a result without retaining unnecessary raw payload copies indefinitely.

Apple owns transport state, actual conversation membership, and source messages. Supermessage owns drafts and local organization. A local pin or dismissal does not claim to change Apple Messages. Reading a conversation in Supermessage does not mark it read in Messages or send a read receipt; v1 does not sync read state. Sending into a conversation does: as replying in Messages would, it marks read there what arrived before the send, through the conversation's own Mark as Read ([read marks ADR](../adrs/2026-12-15-a-send-marks-its-conversation-read-in-messages.md)). Apple Messages remains the incoming-notification source in v1, avoiding duplicate alerts; Supermessage notifications wait for a separately validated notification/read-state policy. Never write directly to Apple's message database.

Use a local storage budget. Index text and metadata; refer to source attachment files and maintain a bounded thumbnail cache instead of copying all media. Missing attachment content remains a visible availability state. Local file access must handle replacement, disappearance, and denied permissions safely.

## 5. Import, indexing, and reconciliation

### Initial import

1. Verify permission, supported schema, and readable data before initializing a new index.
2. Read consistently through SQLite, including its write-ahead log. Keep every read in its own short transaction so Messages' write-ahead-log checkpoint is never blocked, and never copy `chat.db`. [SQLite WAL](https://sqlite.org/wal.html), [backup API](https://www.sqlite.org/backup.html)
3. Import available history in resumable batches, prioritizing recent messages for an early usable interface while continuing the complete historical pass.
4. Decode rich message bodies and relationships. The plain `text` column alone is insufficient for a faithful representation. Decode supported attributed content, multipart messages, replies, reactions, edits, unsends, and preview metadata through the adapter.
5. Commit normalized changes, search documents, and checkpoints atomically. Resume after a crash without duplicate messages.
6. Report coverage honestly: available source rows inspected, messages indexed, date range, failures, and pending attachments/enrichment. Completion refers to a specific successful source scan, not proof of complete iCloud synchronization.

### Ongoing updates

Use source change notifications/file events as hints to refresh, with a periodic fallback. Notifications can be coalesced or missed. A new-row cursor is useful for low-latency additions but does not detect edits to existing rows, old-history backfill, or deletions.

Each refresh reads new rows and re-reads every message sent in the last 24 hours, which catches edits (allowed for 15 minutes), unsends (2 minutes), and almost all delivery and read receipts; older changes wait for full reconciliation. Full reconciliation compares row numbers, GUIDs, and content hashes in row-number chunks, each in its own short read, never a copy of the database. Schedule full inventory reconciliation after initial import, reconnect, or detected inconsistency, and periodically during idle time. Advance checkpoints only after commit. A user-visible refresh should check pending changes without unnecessarily rebuilding the whole index.

Treat permissions errors, unreadable databases, incomplete pages, and decoder failures as failures—not empty histories. A missing record can reflect source eviction or partial access, not necessarily a deliberate user deletion. Only a complete comparison of a row range can delete content in that range; when uncertain, quarantine or mark unavailable rather than silently preserving it as current or mass-deleting the index. Known unsend/deletion signals should remove corresponding searchable content promptly.

Detect a replaced source inside every import batch's own read transaction, from the row at the newest import checkpoint plus a few older sampled rows, and reopen the database whenever its file is replaced, so rows from two files can never be committed together. If the database's highest-ever message row number (its `AUTOINCREMENT` counter) is below the checkpoint, it was restored from an older copy. Otherwise, if any checked row exists with a different GUID, or none of them exists, it was recreated or replaced. If a checked row still has its recorded GUID, the source is unchanged and anything newer sits above the checkpoint, as when messages sync from another device; this also holds when the user deleted the newest message. A falling row count alone is not evidence: deleting the newest message also lowers it. On replacement, stop importing, delete the local index (messages, search documents, and checkpoints) in one transaction, and re-import as on first launch, recent messages first; full reconciliation remains the backstop. Local pins and drafts are keyed by a stable conversation key and survive; queued sends fail instead of being submitted against the old history.

v1 treats an Apple ID change like any other replacement. It is rare, its effect on `chat.db` is unverified, and the re-import already keeps two histories from mixing. A pin or draft can carry over to a conversation with the same address; separating accounts is deferred.

Bound CPU, memory, batch sizes, retries, and work queues. Prioritize interactive search and newly received messages over thumbnails or historical enrichment. Pause expensive work on battery or thermal pressure, support cancellation, and expose a resumable state rather than restarting from zero.

## 6. Search engine and result behavior

Use SQLite FTS5 over normalized search documents, with ordinary SQL indexes for participants, conversations, dates, types, and normalized domains. FTS5 provides phrases, prefixes, Boolean expressions, ranking, snippets, and highlights. It does not automatically implement typo tolerance. [SQLite FTS5](https://www.sqlite.org/fts5.html)

Parse the product's query language into a structured query before generating parameterized SQL/FTS expressions. Support visible filter chips and equivalent syntax such as `from:Alex`, `in:Weekend`, `after:2026-01-01`, `before:2026-02-01`, `has:link`, and `domain:github.com`. Resolve ambiguous people/conversations interactively. Define date boundaries in the user's displayed timezone and make the resulting range visible. Quoted phrases are exact phrase intent; incomplete or invalid syntax must produce actionable feedback.

Search policy:

- Literal/phrase matches and explicit filters are authoritative. Preserve punctuation-sensitive identifiers and URL matching in dedicated fields where ordinary tokenization would lose meaning.
- Prefix search supports typing ahead. Generate typo candidates from the local indexed vocabulary with bounded edit-distance expansion and a fixed candidate/time budget. Return literal results first; offer expansion explicitly in a separately labeled group. Never silently alter quoted phrases, domains, or identifiers.
- Rank exact phrase/body matches strongly, then prefix/expanded matches and available link metadata, with a modest recency preference. Offer explicit newest/oldest sorting. Keep deterministic tie-breaks so results do not jump while navigating.
- Search all matching records with stable pagination. Candidate limits may bound fuzzy suggestions, not silently truncate literal search completeness. Exact counts can be computed asynchronously; do not display a capped count as the total.
- Index URLs, normalized domains, preview titles/site names, and nearby message context. Show which field matched. Keep the original URL for opening/copying. Do not automatically crawl shared URLs: fetching them can disclose activity, consume one-time links, or trigger endpoints.
- Add a dedicated substring/trigram strategy for URL fragments where appropriate. Handle short queries deliberately; FTS5 trigram matching does not cover one- or two-character searches. Do not fall back to an unbounded whole-database scan on every keystroke.
- v1 targets English. Messages in any language display normally and are indexed on Unicode word boundaries, which suits English; word segmentation and one- or two-character queries for Japanese and other CJK text are deferred.

Initially search text and metadata. Later OCR or document extraction should create separately attributed search documents with independent completion status. Semantic search can be added as an optional retrieval path after literal reliability is established; it must not replace exact search.

## 7. Interface and keyboard workflows

The main window has a conversation sidebar, a timeline, and a composer. / opens global search without destroying the current draft or scroll position; ⌘K opens a plain-language search of every command and its shortcut. Results show sender, conversation, timestamp, highlighted match (labeled when the message is in Messages' Recently Deleted; Enter then opens a read-only preview, since it has no place in the timeline), and enough surrounding text to distinguish otherwise identical hits. A preview pane expands context; Enter opens the exact location inside Supermessage, and Escape returns to the previous result/selection.

Users can navigate results, change filters, copy text or a link, and switch conversations without reaching for the mouse. Keep shortcuts discoverable in menus and the command palette. Scope shortcuts carefully around text editing. Make the send shortcut explicit and configurable within a small, documented set.

Virtualize long timelines and load older history in pages. Preserve scroll anchors when earlier messages arrive and avoid forcing a jump to the bottom while someone reads old context. Keep indexing progress compact and actionable. A missing attachment, stale source, or unsupported message type has a useful visible placeholder.

Follow macOS focus conventions; provide accessible labels, VoiceOver navigation, adequate contrast, scalable text, and reduced-motion support. Keyboard completeness and accessibility are acceptance criteria, not later visual polish.

## 8. Dependable sending

Persist a draft-to-send operation before invoking automation. Store an internal idempotency key and explicit states: draft, queued, attempting, observed in source, failed, and outcome unknown. Delivery/read status is a separate observation; successful automation is not proof of delivery.

Serialize operations when the adapter controls shared Messages UI state. Confirm conversation and recipient identity immediately before submission, and stop if focus or target validation fails. Capability-test one-to-one and group contexts separately. Do not infer the recipient from a mutable sidebar selection. In a merged conversation, send into its iMessage chat when one exists, otherwise into the chat with the latest message.

Local idempotency prevents duplicate submission by our own UI, but cannot create exactly-once guarantees in an external automation API. If a timeout occurs after submission may have happened, or no matching message appears in the source within 60 seconds of a successful submission, mark the outcome unknown and keep reconciling with the source; it can still become observed later. Similar text, recipient, and timestamp are only matching evidence, not a guaranteed unique key. When identical text is pending more than once in one conversation, match in order: the oldest pending operation to the oldest matching new message. Never automatically resend an ambiguous operation. Give the user an explicit inspection/retry choice.

Recover queued work after crashes without sending anything unexpectedly. Preserve drafts when permissions fail or the account disconnects. Display pending, observed, failed, and unknown states accurately; avoid a reassuring blue bubble that falsely implies success.

## 9. Privacy, permissions, and distribution

Request only the permissions needed at the current step: Messages-data access for history, optional Contacts access for names, and Automation/Accessibility where needed for messaging operations. Exact requirements vary with macOS and adapter behavior, so verify them against the supported-version matrix. Explain each request in user terms and let search work when optional contact matching is denied.

Message text, search queries, contacts, URLs, attachments, and local indexes remain on the Mac. After v1, the one exception is the assistant, and only after the user sends it a message: what it reads to answer goes, over HTTPS and with the user's own API key, to the OpenAI-compatible service and model the user chose in Settings, and to nothing of Supermessage's. What that service keeps is between the user and it. The assistant's chat, with everything it read, is stored only on the Mac, and each answer cites the messages it used. Nothing is sent in the background ([assistant ADR](../adrs/2026-12-13-the-assistant-calls-the-readers-own-model.md)).

Store the assistant's API key in the Keychain. The local database is not separately encrypted: it relies on FileVault and owner-only file permissions, and the privacy notes say so plainly. Settings → Delete local data removes Supermessage's database, its recovery copy, and thumbnails, and never touches Apple's Messages data. It also forgets the assistant's API key.

Logs use event codes, versions, durations, bounded aggregate counts, and places in the code (a failed command's source line, a panic's backtrace, a client error's type and stack frames). Exclude error and panic message text, payloads, recipient addresses, queries, attachment paths/names, and URLs. Crash reports are on by default and can be turned off during onboarding or in Settings. They go to Sentry with no personal data, no breadcrumbs, no memory or minidumps, and no error message text: only exception types, stack frames, versions, OS version, and Mac model. v1 has no product analytics. Diagnostic bundles are previewable and user initiated, with retention limits.

Ship a signed, notarized application and signed update metadata/artifacts from a static host. Use staged rollouts and a supported macOS/adapter compatibility matrix. Retain the previous signed build and a documented rollback route. Database migrations must be versioned; keep compatibility or a bounded pre-migration recovery copy so binary rollback does not encounter an unreadable index. Rebuild derived indexes when necessary. A remote kill switch may disable a broken integration capability, never collect messages or execute arbitrary code.

## 10. Performance targets, validation, and release gates

The following are engineering targets, not current guarantees, measured with real-world-shaped fixtures on the reference Mac: a base M1 Mac with 8 GB, the slowest Apple-silicon Mac that runs macOS 15. Release gates use its results; day-to-day measurements on the development Mac (M5 Pro, 64 GB) are not a substitute.

| Area | Initial target |
| --- | --- |
| Command palette | Visible and keyboard-ready within 100 ms when app is running |
| Literal/filter search | First useful page at p95 under 100 ms on a warm index of one million messages |
| End-to-end typed query | Updated results at p95 under 200 ms, including intentional debounce |
| New messages | Searchable within five seconds after they become readable in the local source while the app is active |
| Initial import | One million text messages within ten minutes on the reference Mac, excluding Apple sync and optional enrichment |
| Background memory | Target under 500 MB additional working memory during import, with bounded caches and queues |
| Idle work | Near-zero steady idle CPU; measure wakeups and battery impact rather than polling aggressively |

Record p50/p95 and cold/warm behavior separately. Test at 10,000, 100,000, and one million messages, including huge threads, long bodies, repeated words, and many links. Search remains responsive during import. Unsupported scale or failed targets must change release scope or implementation; do not quietly narrow the benchmark.

Release gates:

1. **Adapter feasibility:** clean-machine permissions and real read/send tests on each supported macOS version; no SIP changes. Verify pinned upstream license and behavior.
2. **Retrieval correctness:** a consented/synthetic corpus with known expected messages and links has no unexplained missing literal matches. Pagination visits all matches. Phrase, URL, typo, and timezone cases are covered.
3. **Lifecycle correctness:** restart mid-import/send, missed events, sleep/wake, offline periods, old-history backfill, edits, unsends, deletions, source resets, denied permissions, missing attachments, and database contention converge without data mixing or stale results.
4. **Send safety:** no duplicate sends under UI repeat clicks, crashes, or timeouts; unknown outcomes remain explicit. Recipient validation is exercised against the actual adapter, with dedicated test accounts and explicit test-send authorization.
5. **Interaction quality:** complete search-to-context-to-reply workflow using only the keyboard; preserved drafts/selection; VoiceOver works correctly.
6. **Operational readiness:** signed install/update/rollback path, reversible index migrations, and content-free diagnostics are verified.

Start with the feasibility gate, then build the index and search workflow, then dependable basic messaging, then public distribution. Use external beta testers only after retrieval and sending correctness pass. Instrument success through locally computed timing and opt-in aggregate feedback, not uploaded private search histories.

Throughout, Apple handles the messaging account and transport, Supermessage builds a trustworthy local product around it, and the model service the user chooses answers the assistant.
