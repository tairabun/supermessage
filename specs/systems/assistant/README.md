Status: target

# Assistant

The assistant the reader chats with, which can read every conversation on the Mac to answer. It is an agent loop that runs on the Mac: it keeps the whole chat, with everything it read, in the local database, and sends that context, one model step at a time, to the model the reader chose, through any HTTPS service that speaks OpenAI's Chat Completions. It is the only part of Supermessage that sends message content off the Mac, and it sends it nowhere but there ([assistant ADR](../../../adrs/2026-12-13-the-assistant-calls-the-readers-own-model.md)).

## Ownership

### Owns

- The loop: building each step's request from the stored chat, running the tools the model calls, and summarizing the context when it nears what a model holds.
- What the model is given: the system prompt, each tool's description and input schema, and the chat as Chat Completions messages.
- The reader's model: its base URL and name in `assistant_model`, and its API key in the Keychain.
- The `assistant_item` table in [0010_assistant_init.sql](../../../core/migrations/0010_assistant_init.sql), and `assistant_model` in [0013_assistant_model.sql](../../../core/migrations/0013_assistant_model.sql).
- `sm-assistant` (`core/domains/assistant/`), `sm-model-api` (`core/integrations/model_api/`), `client/src-tauri/src/commands/assistant.rs`, and `client/src/features/assistant/`.

### Does not own

| Concern | Owner |
| --- | --- |
| Finding messages | [search](../search/README.md) (`retrieve`) |
| Conversations, transcripts, and context | [message-store](../message-store/README.md) (`conversations`, `conversation`, `transcript`, `context`, `generation`) |
| Sending anything | [sending](../sending/README.md); the assistant never calls it |
| The conversation list its chat is a row of, the header over it, the tab that keeps it, and whether it is what is shown | [conversations](../conversations/README.md#client) (`listAssistant`, `showAssistant`) |
| The message field itself, and its commands (`composer.focus`, `composer.send`, `composer.retry_last`) | [sending](../sending/README.md#client) (`MessageField`, `registerComposerCommands`) |
| How a message is drawn | [conversations](../conversations/README.md#client) (`MessageBubble`) |
| The Settings window its section sits in, and Delete Local Data | [app-shell](../app-shell/README.md) |
| Which model, at which service, and what that service keeps | the reader |

### Invariants

- **AI never sends.** The assistant reads; nothing it produces enters a conversation. Enforced by Cargo: `sm-assistant` does not depend on `sm-sending`.
- **One client carries content off the Mac, to one place.** Only the loop's worker calls `ModelApi::complete`, and only with the endpoint the reader chose ([ARCHITECTURE.md](../../ARCHITECTURE.md#the-laws)). `sm-model-api` is the only crate that sends message content, and it sends it only over HTTPS. Enforced by `only_https_is_an_endpoint` and `a_model_is_https_with_a_key_and_the_key_stays_in_the_keychain`.
- **Nothing is sent without the reader's message.** A step is requested only by `ask` or `retry`; no timer, import, or event starts one. Enforced by `nothing_is_requested_without_the_readers_message`, `without_a_model_a_question_waits_for_one_and_nothing_is_sent`, and by the worker waking for nothing else.
- **Everything sent is kept.** A request holds the system prompt and exactly the chat's stored items, so everything the assistant read, and so sent, is on the Mac with the chat. The chat shows the messages and the answers only; what was read to give an answer is reached through its citations. Enforced by `a_request_holds_exactly_the_stored_items_and_the_tools`.
- **A step is stored whole or not at all.** The tools run first, since they only read the local index; then the model's text, its calls, and their results are written in one transaction, so the context is never half a turn and never holds a call without its answer. A step that fails or is stopped stores nothing. Enforced by `a_stopped_step_leaves_the_chat_as_it_was` and `a_failed_run_says_why_and_can_be_retried`.
- **A model's output is untrusted.** A tool call is run only when it names one of the four tools and its input deserializes into that tool's `ToolInput`; any other ends the step as `assistant.model`. Enforced by `a_failed_run_says_why_and_can_be_retried`.
- **Ids from a replaced history are never sent or opened.** Each item records message-store's generation; an item from another one stays visible, is left out of requests, and its citations do not open. Enforced by `items_from_an_earlier_generation_are_not_sent`.
- **The key never leaves the Keychain and memory,** except as the bearer token of a request to its own endpoint. It is not written to the database or a log, nor returned to the webview: `ModelSettings` says only whether there is one.

### Depends on

- [search](../search/README.md#rust-api): `retrieve`.
- [message-store](../message-store/README.md#rust-api): `conversations`, `conversation`, `transcript`, `context`, and `generation`.
- [conversations](../conversations/README.md#client): `showAssistant`, `listAssistant`, `focusComposer`, `useSelection`, `resumed`, `timelineActions`, `focusSelectedConversation`, `selectLatestMessage`, `scrollTimeline`, `openAtMessage`, and `MessageBubble`. [sending](../sending/README.md#client): `MessageField`, `registerComposerCommands`.
- [app-shell](../app-shell/README.md#client): `registerCommand`, `runCommand` (`shell.settings`), `useCommand`, `settingsQuery` (the send shortcut), the layout that lists the chat and places it, and the Settings section that holds `AssistantSettings`.
- [infra](../../ARCHITECTURE.md#infra): `Db`, `Bus`, `spawn_worker`.
- `jiff` (message times and today's date in the reader's time zone), `schemars` (each tool's input schema), `security-framework` (the Keychain); in `sm-model-api`, `ureq` over macOS's own TLS and `url`.

### Code

```text
core/migrations/0010_assistant_init.sql
core/migrations/0011_assistant_suggestions.sql      the table of the removed plan suggestions
core/migrations/0012_assistant_drop_suggestions.sql drops it
core/migrations/0013_assistant_model.sql
core/integrations/model_api/           sm-model-api
└── src/
    ├── lib.rs                         ModelApi and its Backend: one streamed completion at an HTTPS endpoint
    └── sse.rs                         Completion: the server-sent events of a stream, read as text, then calls, why it stopped, and its usage
core/domains/assistant/                sm-assistant
└── src/
    ├── api.rs                         types and Assistant: chat, ask, retry, stop, the model and its key, events
    ├── service.rs                     the worker: one run, one model step at a time
    ├── prompt.rs                      the system prompts, each tool as the model is given it, the chat as messages, a call read back
    ├── items.rs                       Item and the tools' inputs and outputs
    ├── domain.rs                      pure rules: where a turn stands, local time, a tool's limits
    ├── tools.rs                       each ToolInput run against search and message-store
    ├── keychain.rs                    KeyStore, and Keychain: the only reader and writer of the key
    └── store.rs                       the only SQL against assistant_item and assistant_model
client/src-tauri/src/commands/assistant.rs
client/src/features/assistant/
├── index.ts                           AssistantChat, AssistantComposer, AssistantSettings, useAssistantRow, registerAssistantCommands
├── queries.ts                         the chat query, the model query, the chat as the conversation list rows it, the text being written, their event handlers
├── commands.ts                        showAssistant, assistant.open
└── components/                        AssistantChat, AssistantComposer, AssistantSettings
```

### Current gaps

- [ ] The loop has not run against a real service since the model moved to the Mac: `sm-model-api`'s tests and the loop's run against scripted streams in the format OpenAI documents, including what other services do differently (a `stop` after a call, a call with no id or index, thinking beside the text or before it in `<think>` tags, an error as a chunk).
- [ ] When to summarize is one number for every model (`SUMMARIZE_AT_TOKENS`, 100,000 tokens). A model that holds less fails its step (`assistant.model`) before the chat is summarized; the reader cannot say how much their model holds.
- [ ] A step names no output limit, so each service's default applies: `max_tokens` and `max_completion_tokens` are each refused by some services.
- [ ] Settings checks the base URL's form, not that it answers: a wrong URL, model, or key shows only once the reader asks something (`assistant.not_found`, `assistant.unauthorized`).
- [ ] The chat's row is never unread: an answer that arrives while another conversation shows leaves no dot. It cannot be pinned either, and search finds neither it nor its messages.
- [ ] A message of the chat has no menu: Return on one does nothing, and its text is copied by selecting it.
- [ ] The message field's attach button is off: the Assistant reads text only. What is typed in the field is kept until the app quits, not stored as a draft.
- [ ] No button leads back to the newest message while the reader is scrolled away from it, as a timeline has; ⌘J does.

## Interfaces

### Types

```rust
// sm-assistant, items.rs (all derive Clone, Serialize, Deserialize, specta::Type, schemars::JsonSchema)
pub enum ToolName { SearchMessages, ListConversations, ReadConversation, ReadAround }
pub enum ToolInput {
    SearchMessages { query: String, newest_first: bool, limit: u8 },             // query: search's query language
    ListConversations { limit: u8 },                                             // most recent first
    ReadConversation { conversation: ConversationId, from: String, to: String }, // local dates, both inclusive: "2026-11-24"
    ReadAround { message: MessageId, before: u8, after: u8 },
}
pub struct ToolCall { pub id: String, pub input: ToolInput }                     // id: the model's own

pub struct ToolMessage {
    pub id: MessageId,
    pub conversation: ConversationId,
    pub sent_at: String,              // local time with its offset: "2026-11-24T19:02:00-08:00"
    pub from: String,                 // "me", else the sender's name or address
    pub text: Option<String>,         // None for an unsent message or one with no text
    pub attachments: Vec<String>,     // names
    pub links: Vec<String>,           // URLs
}
pub struct ToolHit { pub message: MessageId, pub conversation: ConversationId, pub conversation_title: String, pub from: String, pub sent_at: String, pub snippet: String }
pub struct ToolConversation { pub id: ConversationId, pub title: String, pub members: Vec<String>, pub last_message_at: Option<String> }
pub enum ToolFailure { InvalidQuery, NotFound, InvalidInput }
pub enum ToolOutput {
    Hits { hits: Vec<ToolHit>, total: u64 },
    Conversations { conversations: Vec<ToolConversation> },
    Messages { title: String, messages: Vec<ToolMessage>, more: bool },          // oldest first; more: the range held more than the limit
    Failed { reason: ToolFailure },
}
pub struct ToolResult { pub call: String, pub output: ToolOutput }               // call: the ToolCall's id

pub enum Item {
    User { text: String },
    Assistant { text: String, calls: Vec<ToolCall> },
    Results { results: Vec<ToolResult> },     // one per call of the Assistant item before it, in order
    Summary { text: String },                 // stands for every item before it
}
```

A tool input's doc comments in `items.rs` are its schema's descriptions, which the model reads. Items are stored as their JSON, tagged by `type` in snake case.

```rust
// sm-assistant
// all derive Clone, Serialize, specta::Type
pub struct ChatItem { pub id: i64, pub created_at: UnixMs, pub stale: bool, pub item: Item }   // stale: from another generation
pub enum RunState {
    Idle,
    Running,
    Unfinished { code: Option<String> },      // the chat ends in a turn with no answer; code: why, when this run failed
}
pub struct Chat { pub state: RunState, pub items: Vec<ChatItem>, pub older: Option<i64> }   // oldest first
pub struct ModelSettings { pub base_url: String, pub model: String, pub has_key: bool }      // the key itself is never here

#[derive(Clone)]
pub enum AssistantEvent { Changed, Delta { text: String }, ModelChanged }

pub trait KeyStore: Send + Sync {             // the Keychain, or a test double
    fn load(&self) -> Option<String>;
    fn save(&self, key: &str) -> bool;        // false when it could not be saved
    fn clear(&self);
}

#[derive(Debug, thiserror::Error)]
pub enum AssistantError {
    #[error("busy")] Busy,                                // assistant.busy; a run is in progress
    #[error("invalid argument")] InvalidArgument,         // assistant.invalid_argument; empty text, over 8,000 characters, a limit out of range, nothing to retry, or a model setting that is not one
    #[error("not configured")] NotConfigured,             // assistant.not_configured; no model chosen, or no key for it
    #[error("offline")] Offline,                          // assistant.offline; no connection, or no answer in time; retryable
    #[error("unauthorized")] Unauthorized,                // assistant.unauthorized; 401 or 403
    #[error("not found")] NotFound,                       // assistant.not_found; 404: no such URL or model
    #[error("rate limited")] RateLimited,                 // assistant.rate_limited; 429; retryable
    #[error("model")] Model,                              // assistant.model; another status, a response that is not a completion, one cut short, or a call that fits no tool; retryable
    #[error("keychain")] Keychain,                        // assistant.keychain; the key could not be saved
    #[error("store")] Store(#[from] StoreError),          // the message-store code, unchanged
    #[error("db")] Db(#[from] InfraError),                // assistant.db
}
impl AssistantError {
    pub fn code(&self) -> &'static str;       // the code above; commands and logs report only it
    pub fn retryable(&self) -> bool;
}
```

```rust
// sm-model-api
pub struct Endpoint { pub base_url: String, pub model: String, pub api_key: String }   // base_url ends before /chat/completions
pub enum Message {                            // serialized as Chat Completions takes it, tagged by `role`
    System { content: String },
    User { content: String },
    Assistant { content: Option<String>, tool_calls: Vec<Call> },   // content None when the model only called tools
    Tool { tool_call_id: String, content: String },
}
pub struct Call { pub id: String, pub name: String, pub arguments: String }   // arguments: JSON text, unchecked
pub struct Tool { pub name: String, pub description: String, pub parameters: serde_json::Value }
pub enum Stop { End, Tools, Length }
pub struct Usage { pub prompt: u64, pub completion: u64 }
pub enum Event {
    Text(String),
    Done { stop: Stop, calls: Vec<Call>, usage: Option<Usage> },   // calls are given at the end, since an input comes in pieces
}
#[derive(Debug, thiserror::Error)]
pub enum ModelError { InvalidEndpoint, Offline, Unauthorized, NotFound, RateLimited, Status(u16), Malformed }
pub trait Backend: Send + Sync {              // HTTPS, or a test double
    fn post(&self, url: &str, api_key: &str, body: String) -> Result<Response, ModelError>;
}
```

The model cites a message as `[m<id>]`, with the `id` a tool gave it. That marker is the one thing the prompt and the client agree on outside the types.

### Rust API

```rust
impl ModelApi {
    pub fn system() -> ModelApi;
    pub fn new(backend: impl Backend + 'static) -> ModelApi;
    pub fn complete(&self, endpoint: &Endpoint, messages: &[Message], tools: &[Tool]) -> Result<Completion, ModelError>;
}
impl Iterator for Completion { type Item = Result<Event, ModelError>; }
pub fn base_url(url: &str) -> Result<String, ModelError>;
```

- `complete`: posts `{model, messages, tools, stream: true, stream_options: {include_usage: true}}` to `<base_url>/chat/completions` with `Authorization: Bearer <api_key>`, leaving out `tools` when there are none, since some services refuse an empty list. 401 and 403 are `Unauthorized`, 404 `NotFound`, 429 `RateLimited`, any other status outside 2xx `Status`. Test: `a_request_names_the_model_streams_and_carries_the_chat_and_tools`, `a_refusal_is_its_status`.
- `Completion` reads the response's server-sent events: each `data:` line a chunk, until `data: [DONE]`. It yields each piece of `delta.content` as `Text`, gathers each call by its `index` (or, with none, by its id), and yields `Done` last. A call with no id is given `call_<index>`; the stop is `Tools` whenever there are calls, unless the model ran out of room (`length`), since some services say `stop` after calling tools. Only `content` is read, so a model's thinking sent beside the text (`reasoning`, `reasoning_content`) is never part of an answer. A chunk holding `error`, one that is not JSON, or a stream that ends before the model said why it stopped is `Malformed`; a connection lost part way is `Offline`. Dropping the `Completion` closes the connection. Tests: `a_completion_is_its_text_then_its_calls_why_it_stopped_and_what_it_used`, `a_server_that_says_stop_after_a_call_or_gives_no_id_or_index_still_waits_for_its_result`, `a_completion_cut_off_or_failed_part_way_says_so`.
- `base_url`: the URL trimmed of space and trailing slashes, when it is HTTPS with a host and no query, fragment, or credentials; else `InvalidEndpoint`. `complete` checks it before anything is sent. Test: `only_https_is_an_endpoint`.
- `system` is HTTPS only, over macOS's own TLS and trust store: it connects within 10 s, waits up to 300 s for a response to start and 600 s for it to end. Nothing is retried and nothing is logged.

```rust
impl Assistant {
    pub fn new(db: Db, search: Search, store: MessageStore, api: ModelApi) -> Assistant;   // the key in the Keychain
    pub fn with_keys(db: Db, search: Search, store: MessageStore, api: ModelApi, keys: impl KeyStore + 'static) -> Assistant;
    pub fn start(&self) -> Worker<()>;
    pub fn events(&self) -> crossbeam_channel::Receiver<AssistantEvent>;
    pub fn chat(&self, before: Option<i64>, limit: u16) -> Result<Chat, AssistantError>;
}
```

- `chat`: the `limit` (1..=200) newest items with an id below `before`, oldest first, with `older` the cursor for the page before them. `state` is `Running` when a run was in progress as the read began; else `Unfinished` when the generation's newest item, summaries aside, is not an `Assistant` item without calls; else `Idle`. Test: `the_chat_pages_from_its_newest_items`.

```rust
pub fn model(&self) -> Result<Option<ModelSettings>, AssistantError>;
pub fn set_model(&self, base_url: &str, model: &str, api_key: Option<&str>) -> Result<(), AssistantError>;
pub fn forget_api_key(&self);
```

- `model`: the stored base URL and model, and whether a key is kept; `None` until one is chosen. The key is read from the `KeyStore` once, when first needed, and kept in memory.
- `set_model`: `InvalidArgument`, changing nothing, for a base URL `base_url` refuses, a model empty once trimmed, a given key empty once trimmed, or no key given while none is kept. Otherwise a given key is saved first (`Keychain` when it cannot be, changing nothing more), the trimmed URL and model are stored, and `ModelChanged` is emitted. A key not given keeps the stored one. Tests: `a_model_is_https_with_a_key_and_the_key_stays_in_the_keychain`, `without_a_model_a_question_waits_for_one_and_nothing_is_sent`.
- `forget_api_key`: clears the key and emits `ModelChanged`; the next run ends `assistant.not_configured`. app-shell's Delete Local Data calls it, since the model the key belongs to goes with the database.

```rust
pub fn ask(&self, text: String) -> Result<(), AssistantError>;
pub fn retry(&self) -> Result<(), AssistantError>;
pub fn stop(&self);
```

- `ask`: `InvalidArgument` or `Busy` change nothing. Otherwise it stores the trimmed text as a `User` item, emits `Changed`, and wakes the worker. It asks no model to be chosen first: a run without one ends `assistant.not_configured`, and Try Again runs it once one is.
- `retry`: the same checks; `InvalidArgument` unless the state is `Unfinished`. Wakes the worker without storing anything.
- `stop`: the worker sees it between two events of a completion, closes the connection, stores nothing of that step, and emits `Changed`.

One run, on the worker:

1. The endpoint: the stored model and the key (`NotConfigured` without either).
2. Read message-store's generation and the request's items ([store](#local-sqlite)): the generation's items from its newest `Summary` on.
3. `ModelApi::complete` with the answering system prompt, then the items as messages, and the four tools. Each `Text` emits `Delta` with the answer so far, less any thinking before it in `<think>` tags.
4. On `Done`, read each call back as a `ToolCall` (`Model` for one that fits no tool), run each in order ([Tools](#tools)), then store the `Assistant` item, its text less any `<think>` part, and, when it has calls, their `Results` item, in one transaction, and emit `Changed`.
5. When the step's tokens (the usage the service reports, or, with none, the request's JSON and the answer at four characters a token) reach `SUMMARIZE_AT_TOKENS` (100,000), run a `Summarize` step over the items as they now stand and store its text as a `Summary` item. A summary that fails or is empty stores nothing, and the next step that reaches the limit asks for one again.
6. With `Stop::Tools` and at least one call, go to 2. Otherwise the run is over. A run also ends after 24 steps.

Any error ends the run with `Unfinished { code }` and `Changed`. Nothing is retried on its own. Tests: `a_question_runs_tools_until_the_model_ends`, `a_models_thinking_is_never_part_of_its_answer`, `a_stopped_step_leaves_the_chat_as_it_was`, `a_long_context_is_summarized_before_the_next_step`, `a_server_that_counts_no_tokens_is_summarized_by_the_length_of_the_chat`, `a_failed_run_says_why_and_can_be_retried`.

#### What the model is given

- **System prompt.** For an answer: Supermessage's assistant, answering the reader's questions about their own messages; read with the tools before answering and never guess; a message from "me" is the reader's; cite each fact from a message right after it as `[m<id>]`; plain text, brief, no Markdown; it can only read; and today's date in the reader's time zone ("Saturday, December 13, 2026 (America/Los_Angeles)"). For a summary: summarize the chat for later use in plain text, keeping what was asked, found, answered, and unfinished, and every message id that may be cited again.
- **Tools.** Each of the four by its snake-case name, with a sentence on what it is for and, as `parameters`, the JSON Schema `schemars` generates for its `ToolInput` variant, less the `type` tag and every `format`, which some services refuse (`uint8`).
- **The chat.** A `User` item is a user message; a `Summary` a user message beginning "Summary of the conversation so far:"; an `Assistant` item an assistant message with its text (none when it only called tools) and its calls, each input as JSON text without its tag; a `Results` item one tool message per result, its output as JSON.
- **A summary** is asked of the chat as text: one user message holding each item's JSON on a line, with no tools, since a model given tool calls must also be given the tools, and could call them.

Tests: `a_request_holds_exactly_the_stored_items_and_the_tools`, `a_long_context_is_summarized_before_the_next_step`.

#### Tools

Every tool reads through another system's API and never fails the run: a failure is the output the model sees.

| Input | Call | Output and limits |
| --- | --- | --- |
| `SearchMessages` | `Search::retrieve` with `query` as the text, nothing resolved, `Newest` or `Relevance`, the system time zone | `Hits`, at most `limit` clamped to 1..=50; `InvalidQuery` when the query has a problem |
| `ListConversations` | `MessageStore::conversations(None, limit)` | `Conversations`, `limit` clamped to 1..=100 |
| `ReadConversation` | `MessageStore::conversation`, then `transcript` over the two dates' local days | `Messages` with the newest 200 of the range and `more` when it held more; `NotFound`; `InvalidInput` for a date that is not one |
| `ReadAround` | `MessageStore::context`, each count capped at 50 | `Messages`; `NotFound` |

A message's text is cut at 4,000 characters. Tests: `each_tool_reads_through_its_owner_and_a_failure_is_its_output`, `a_range_over_the_limit_reports_more`.

### Events

| Event | Tauri name | Emitted when |
| --- | --- | --- |
| `AssistantEvent::Changed` | `assistant-changed` | An item is stored, or a run starts, ends, or is stopped |
| `AssistantEvent::Delta { text }` | `assistant-delta` | Text of an answer arrives; `text` is the answer so far |
| `AssistantEvent::ModelChanged` | `assistant-model-changed` | `set_model` stored a model, or the key was forgotten |

The bridge logs that the chat or the model changed and nothing of `assistant-delta` ([ARCHITECTURE.md](../../ARCHITECTURE.md#telemetry)).

### Tauri commands

```rust
pub async fn get_chat(app: State<'_, App>, before: Option<i64>) -> Result<Chat, CommandError>;   // chat(before, 100)
pub async fn ask_assistant(app: State<'_, App>, text: String) -> Result<(), CommandError>;
pub async fn retry_assistant(app: State<'_, App>) -> Result<(), CommandError>;
pub async fn stop_assistant(app: State<'_, App>) -> Result<(), CommandError>;
pub async fn get_model(app: State<'_, App>) -> Result<Option<ModelSettings>, CommandError>;     // model
pub async fn set_model(app: State<'_, App>, base_url: String, model: String, api_key: Option<String>) -> Result<(), CommandError>;
```

Each calls the method of its name and adds nothing. `CommandError.retryable` is `AssistantError::retryable`.

### Client

| Query key | Command | Invalidated by |
| --- | --- | --- |
| `['assistant', 'get_chat']` (infinite; each further page is the one before) | `getChat` | `assistant-changed` |
| `['assistant', 'delta']` | none: client state, the text being written | `assistant-delta` sets it; `assistant-changed` clears it |
| `['assistant', 'get_model']` | `getModel` | `assistant-model-changed`; a save sets it at once |

| Component | Behavior |
| --- | --- |
| `useAssistantRow` | The chat as the conversation list rows it (`Listed`), once the chat has loaded, else `null`: the time of its newest item (`null` before the first) and the first 140 characters of its latest message, the reader's or the assistant's, without its citations ("Ask about your messages" before any). The shell hands it to conversations' `listAssistant`, so the chat is a row among the conversations, placed by that time as a conversation is by its latest message, whether or not a model is chosen yet |
| `AssistantComposer` | The chat's message field, where a conversation's composer is (`data-region="composer"`): sending's `MessageField`, so a conversation's field and buttons, with the attach button off, since the Assistant reads text only, the send arrow, which is Stop (`stopAssistant`) while a run is in progress, and the emoji button. What was typed and not sent is there again after another conversation was shown |
| `AssistantChat` | The chat's messages, where a conversation's timeline is (`data-region="timeline"`) and read as one, under the conversation header, which shows the Assistant's picture and name: each message conversations' `MessageBubble`, so a conversation's bubble with its tail and its times (above the oldest message and after an hour's gap), the reader's right in the accent color and the assistant's left in gray, newest at the bottom and kept in view; a message just sent grows into place from the field's corner, as a conversation's does, unless motion is reduced; with Show Earlier above them while there is an older page. Answers are plain text. `[m<id>]` becomes a button that calls `openAtMessage` with the conversation of the message a tool returned under that id; it stays text on a `stale` item or for an id no tool returned |
| `AssistantSettings` | The content of Settings' Assistant section: a sentence saying what is sent where; Service, a list of hosted services that speak Chat Completions (OpenAI, Anthropic, Google Gemini, OpenRouter, Groq, DeepSeek, and Other), which fills in the base URL and a model it serves; Base URL; Model; API key, a password field that is always empty, its placeholder saying when a key is kept ("Saved in the Keychain"); and Save (`setModel`, with the key only when one was typed), enabled once something was changed. A save says "Saved."; `assistant.invalid_argument` says to enter the service's HTTPS URL, a model name, and an API key, and `assistant.keychain` that the key could not be saved |

Inside `AssistantChat`: a tool call and what it read are not shown, so an `Assistant` item with no text draws nothing, and the reader sees the assistant's text alone. A `Summary` item shows as "Earlier messages were summarized"; everything before it stays readable. While `Running`, the text being written shows as a bubble and the field's button is Stop. `Unfinished` shows a line saying why (each `assistant.*` code above in words, or "Stopped." for none) with Try Again (`retryAssistant`), and, for `not_configured`, `unauthorized`, and `not_found`, Settings… (`shell.settings`). With no model chosen and no run unfinished, the chat says to choose a model in Settings, with Settings….

The chat is moved through as a conversation is ([conversations](../conversations/README.md#client)). Its row answers the list's keys: ↑ and ↓ select it and keep the keyboard in the list, Return or → goes to its message field, and a click types there at once (`focusComposer`). The field registers sending's composer commands while it shows, so `composer.focus` (⌘R) focuses it, `composer.send` sends, following `send_shortcut`, and `composer.retry_last` (⇧⌘R) is Try Again. In the field, Escape ends a run, as Stop does, and otherwise, like ← at its start, goes back to the row; ↑ selects the newest message and ↓ scrolls, unless the draft has more than one line. The chat sets `timelineActions` while it shows, so the timeline's commands act on it: ↑ and ↓ move over its messages, each taking focus and a shade; ↓ past the newest goes to the field; Return does nothing, since a message of the chat has no menu; ⌘↑, ⌘↓, and ⌘J scroll it. Escape there goes to the field, and ← to the row. ⌥↑ and ⌥↓ pass through its row in the list's order; a tab on it is named "Assistant" and gives the keyboard back to where it was; a New Message cancelled from it shows it again.

Commands: `assistant.open` ("Ask the Assistant", ⇧⌘K, `global`): it shows the chat (`showAssistant`) and asks its field for the keyboard (`focusComposer`).

Tests: `chats with the Assistant from its row: a question, its cited answer with nothing of what it read, stopping, and retrying`, `lists the Assistant's chat as a conversation: placed by its latest message, moved through with the same keys, and kept by its tab`, `chooses the Assistant's model in Settings: a hosted service fills in its URL, the key goes to the Keychain unseen, and a refusal says why`, and `lists the Assistant before a model is chosen, and leads to Settings to choose one` in `Shell.test.tsx`. Focus, layout in light and dark, the citation's jump, every key above, the chat's place in the list before and after a message, that its field, buttons, and bubbles measure as a conversation's, the emoji picker, and Stop were also checked in WebKit, since jsdom lays nothing out; `AssistantSettings` has not been.

## Db

### Local SQLite

Owns `assistant_item` in [0010_assistant_init.sql](../../../core/migrations/0010_assistant_init.sql) and `assistant_model` in [0013_assistant_model.sql](../../../core/migrations/0013_assistant_model.sql). The `assistant_suggestion` table of the removed plan suggestions ([0011](../../../core/migrations/0011_assistant_suggestions.sql)) is dropped by [0012_assistant_drop_suggestions.sql](../../../core/migrations/0012_assistant_drop_suggestions.sql).

| Table | Columns | Meaning |
| --- | --- | --- |
| `assistant_item` | `id` INTEGER PRIMARY KEY, `generation` INTEGER, `created_at` INTEGER, `item` TEXT | The chat, in order: one row per `Item`, as its JSON, with message-store's generation when it was stored (NULL before any import). Rows are only ever added |
| `assistant_model` | `id` INTEGER PRIMARY KEY (always 1), `base_url` TEXT, `model` TEXT | The reader's model, once chosen: its endpoint without a trailing slash, and its name there |

Reads no other owner's tables; everything else comes through search's and message-store's APIs. Delete Local Data removes both tables with the database, and app-shell calls `forget_api_key` with it.

### Keychain

One generic password: service `app.supermessage.mac`, account `model-api-key`, holding the key as UTF-8.

### `chat.db`

None.
