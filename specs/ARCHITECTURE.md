# Architecture

The map of every component, the code it lives in, and how components call each other. Each domain's exact interfaces live in its system spec ([README.md](README.md#system-index)); decisions live in [`adrs/`](../adrs). This file is also the spec for the three shared pieces that have no domain: [infra](#infra), the [bridge](#bridge), and the [client shell](#client).

## The plane map

```mermaid
flowchart LR
    M[Apple Messages + iCloud] --> DB[(chat.db, read-only)]
    DB --> SRC[source]
    SRC --> STORE[message_store]
    CNT[Contacts] --> STORE
    STORE --> SEA[search]
    STORE --> CONV[conversations]
    STORE --> SND[sending]
    SND --> AUTO[messages_automation] --> M
    UI[React UI] <-->|commands / events| APP[src-tauri]
    STORE --> AST[assistant]
    SEA --> AST
    AST --> MAPI[model_api]
    MAPI -.->|model steps, after the reader's message| LLM[(the reader's model: any OpenAI-compatible HTTPS API)]
    APP --> SRC & STORE & SEA & CONV & SND & AST & SHELL[app_shell]
    SHELL -.->|update checks| UPD[(update endpoint)]
    APP -.->|crash reports| SEN[(Sentry)]
```

Apple owns the account, transport, and source messages. Supermessage owns its index, drafts, and local organization. Supermessage runs no server. Message content leaves the Mac only in the assistant's model steps, to the model the reader chose with their own API key; all other network traffic (update checks, crash reports) is content-free ([assistant ADR](../adrs/2026-12-13-the-assistant-calls-the-readers-own-model.md)).

## Components and code

```text
Cargo.toml                                    workspace: every crate below, shared lints
core/
├── migrations/NNNN_<owner>_<slug>.sql        every schema change, embedded by sm-infra
├── infra/                     sm-infra                 §Infra below
├── integrations/
│   ├── model_api/             sm-model-api             assistant: sole HTTP client that carries content, to an OpenAI-compatible API
│   ├── imessage_db/           sm-imessage-db           messages-source: sole importer of imessage-database
│   ├── contacts/              sm-contacts              message-store: Contacts framework via objc2-contacts
│   └── messages_automation/   sm-messages-automation   sending: AppleScript into Messages.app
└── domains/
    ├── source/                sm-source                messages-source
    ├── message_store/         sm-message-store         message-store
    │   └── ids/               sm-ids                   message-store: identifiers other crates name
    ├── search/                sm-search                search
    ├── conversations/         sm-conversations         conversations
    ├── sending/               sm-sending               sending
    ├── assistant/             sm-assistant             assistant
    └── app_shell/             sm-app-shell             app-shell
client/
├── package.json, pnpm-lock.yaml, vite.config.ts, tsconfig.json
├── src/
│   ├── bindings.ts            generated from src-tauri by tauri-specta; never edited by hand
│   ├── app/                   §Client below
│   ├── features/
│   │   ├── conversations/     conversations: sidebar, timeline, attachment viewer, message context
│   │   ├── search/            search: the search palette (/)
│   │   ├── composer/          sending: composer, and the sends the timeline shows
│   │   ├── assistant/         assistant: the Assistant's chat, message field, and Settings → Assistant
│   │   └── shell/             app-shell: window layout, keyboard map, command registry, onboarding, Settings
│   └── ui/                    shared React Aria primitives, design tokens, and `marked` (text with ranges of it set in an element); no product logic
└── src-tauri/                 sm-app: §Bridge below; commands/<domain>.rs is owned by that domain's spec
```

Inside each domain crate: `src/api.rs` (the Rust API in its spec) → `src/service.rs` (orchestration and workers) → `src/domain/` (pure rules, no I/O) → `src/store.rs` (the only SQL against its tables).

### Crate dependencies

Cargo enforces the direction: a crate cannot name one it does not depend on.

| Crate | Depends on |
| --- | --- |
| sm-infra, sm-ids | none |
| sm-imessage-db, sm-contacts, sm-messages-automation | sm-infra |
| sm-model-api | none |
| sm-source | sm-infra, sm-imessage-db |
| sm-search | sm-infra, sm-ids |
| sm-message-store | sm-infra, sm-ids, sm-source, sm-search, sm-contacts |
| sm-conversations | sm-infra, sm-ids, sm-message-store |
| sm-sending | sm-infra, sm-ids, sm-message-store, sm-messages-automation |
| sm-assistant | sm-infra, sm-ids, sm-model-api, sm-search, sm-message-store |
| sm-app-shell | sm-infra |
| sm-app | every crate above |

## The laws

- **Apple's database is read-only.** Only `sm-imessage-db`, called by `sm-source`, opens `chat.db`. Writing it corrupts the user's real history and sends nothing.
- **One importer of the decoder.** Only `sm-imessage-db` depends on `imessage-database`, so it can be replaced without touching anything above `sm-source` ([decoder ADR](../adrs/2026-11-17-imessage-database-decoder.md)).
- **One writer per table.** A table is written only by its owner's `store.rs`, named in its migration header. A read of another owner's table is listed in the reader's Db section. `message_store` calls `search`'s `index` inside its own transaction, so changed or unsent text never stays searchable.
- **`sending` never writes `message_store`.** A send is "observed" only when its message appears through import.
- **The UI never touches storage.** It calls Tauri commands; each command converts arguments, calls one domain method, and maps the error. The only exceptions are app-shell's lifecycle commands (startup recovery, settings side effects, install update, delete local data, diagnostics), which coordinate several domains and are specified step by step in [app-shell](systems/app-shell/README.md#tauri-commands). `src-tauri` holds no product logic ([stack ADR](../adrs/2026-11-17-tauri-typescript-rust-stack.md)).
- **One request carries message content off the Mac, to one place.** Only `sm-model-api` holds an HTTP client, and only the assistant's model step calls it, over HTTPS, to the endpoint the reader chose with the reader's own key ([assistant](systems/assistant/README.md#invariants)). The other two egress points are content-free: update checks (app-shell, `tauri-plugin-updater`, to the endpoint a release configures) and crash reports (§Infra, Sentry, on by default, user can turn off). Supermessage runs no server, and nothing else makes a network call. Enforced by Cargo: of the domain and integration crates, only `sm-model-api` depends on an HTTP client.
- **Nothing blocks the main thread.** Every command is `async`; blocking work runs on a domain worker thread or an infra connection.

## Storage

One SQLite file, `supermessage.sqlite`, in the app's Application Support directory, owned by `infra`. All domains share it so `message_store` and `search` can commit in one transaction.

- SQLite is bundled (`rusqlite` with the `bundled` feature, SQLite 3.44 or later, FTS5 enabled), never the system library.
- Every connection sets `PRAGMA foreign_keys = ON`, `journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`.
- The data directory is owner-only (`0700`) and its files `0600`. There is no separate database encryption; FileVault protects it at rest ([docs/architecture.md](../docs/architecture.md) §9).
- Tables are `STRICT`. Times are `INTEGER` Unix milliseconds UTC, booleans are `INTEGER` 0/1 with a `CHECK`, hashes are `BLOB`.
- Migrations are `core/migrations/NNNN_<owner>_<slug>.sql`: forward-only; all pending migrations apply in one transaction that also sets `PRAGMA user_version` to their count, so an interrupted upgrade leaves the database exactly at its starting version. A migration touches only its owner's tables, and its header names the owner. Numbers are claimed in order across open PRs; two PRs never share one.
- A foreign key across owners is declared by the referencing table's owner and points only along the crate dependency direction.

## Infra

### Ownership

#### Owns

`sm-infra` (`core/infra/`): app data paths, the SQLite connections and migration runner, the recovery copy, the event bus and worker primitives, content-free logging, and crash reporting. It knows no product concept.

#### Does not own

| Concern | Owner |
| --- | --- |
| Any table | the domain named in its migration header |
| Deleting local data | [app-shell](systems/app-shell/README.md) |
| The crash-report setting | [app-shell](systems/app-shell/README.md) (`crash_reports`) |

#### Invariants

- **All writes go through one writer thread.** Two write transactions never interleave, so `SQLITE_BUSY` on write is impossible inside the app. Enforced by `Db::write` being the only path to a writable connection.
- **A migration never strands an older binary.** Before applying migrations, the runner writes one recovery copy with the SQLite backup API ([docs/architecture.md](../docs/architecture.md) §9). Enforced by a migration test that opens the copy with the previous schema.
- **Logs and crash reports carry no content.** Fields are codes, counts, durations, versions, and places in the build's code (a source line, a backtrace, a client stack frame); no message text, address, query, path, URL, or name, and no error or panic message, which can quote any of them. Enforced by typed log fields, the logging test, and the crash-report scrubber tests.

#### Depends on

`rusqlite` (bundled), `crossbeam-channel`, `tracing` + `tracing-appender`, `sentry` (panic integration only).

#### Code

```text
core/infra/
├── build.rs        embeds core/migrations/*.sql in number order
└── src/
    ├── paths.rs    Paths
    ├── db.rs       Db: writer thread, read pool, migration runner, recovery copy
    ├── bus.rs      Bus<E>
    ├── worker.rs   Worker
    └── telemetry/  logging and crash reporting (§Telemetry)
        ├── log.rs      init_logging: the log file, its levels, the panic hook
        └── crash.rs    CrashReports and the scrubber
```

#### Current gaps

None.

### Interfaces

#### Types

```rust
pub struct Paths {
    pub data_dir: PathBuf,       // ~/Library/Application Support/<identifier>, mode 0700
    pub db: PathBuf,             // <data_dir>/supermessage.sqlite
    pub recovery_copy: PathBuf,  // <data_dir>/supermessage.recovery.sqlite
    pub thumbnails: PathBuf,     // <data_dir>/thumbnails
    pub outgoing: PathBuf,       // <std::env::temp_dir()>/<identifier>/outgoing/<data_dir, less its leading />; sending's staged files
    pub logs: PathBuf,           // ~/Library/Logs/<identifier>
}

pub struct Migration { pub number: u32, pub name: &'static str, pub sql: &'static str }
pub static MIGRATIONS: &[Migration];   // generated by build.rs from core/migrations

#[derive(Debug, thiserror::Error)]
pub enum InfraError {
    #[error("io")] Io(std::io::ErrorKind),                // code infra.io
    #[error("sqlite")] Sqlite(rusqlite::ErrorCode),       // code infra.sqlite
    #[error("newer schema")] NewerSchema { found: u32, known: u32 },  // code infra.newer_schema
    #[error("closed")] Closed,                            // code infra.closed
}
```

`<identifier>` is the `identifier` in `client/src-tauri/tauri.conf.json`.

#### Rust API

```rust
impl Paths {
    pub fn resolve(identifier: &str) -> Result<Paths, InfraError>;
    pub fn resolve_in(home: &Path, identifier: &str) -> Result<Paths, InfraError>;
}
```

Creates `data_dir`, `thumbnails`, and `logs` (`0700`) if missing, sets `data_dir` to `0700`, and returns the paths. `resolve` uses the user's home directory; `resolve_in` takes it explicitly. `outgoing` is under the temporary directory either way, the one place Messages delivers a file from ([staged files ADR](../adrs/2026-11-25-files-are-sent-from-a-staged-copy.md)), in a directory of its own per `data_dir`, so two libraries never share staged files; sending creates it with its first file. Fails with `Io` when the home directory is not writable. Test: paths and modes on a temporary home.

```rust
impl Db {
    pub fn open(paths: &Paths) -> Result<Db, InfraError>;
    pub fn read<T, E: From<InfraError>>(&self, f: impl FnOnce(&rusqlite::Transaction) -> Result<T, E>) -> Result<T, E>;
    pub fn write<T, E>(&self, f: impl FnOnce(&rusqlite::Transaction) -> Result<T, E> + Send + 'static) -> Result<T, E>
    where T: Send + 'static, E: From<InfraError> + Send + 'static;
    pub fn close(self) -> Result<(), InfraError>;
    pub fn restore_recovery_copy(paths: &Paths) -> Result<(), InfraError>;
}
```

`Db` is a cheap `Clone` handle: clones share the writer thread and the read pool.

- `open`: creates the file `0600` if missing (SQLite gives `-wal` and `-shm` the same mode; the recovery copy is also `0600`); sets the pragmas in [Storage](#storage); compares `user_version` with `MIGRATIONS.len()`. If behind, writes the recovery copy (replacing the previous one; the database is still at its starting version, because upgrades are all-or-nothing) and applies every pending migration plus the new `user_version` in one transaction. If ahead, returns `NewerSchema` and changes nothing; app-shell then offers `restore_recovery_copy` or quit. Starts one writer thread and four read-only connections. Tests: fresh open, upgrade from every prior version, newer schema refused.
- `read`: runs `f` in a deferred read transaction on a pooled read-only connection, so every statement in `f` sees one snapshot. Blocks while all four are busy. WAL lets reads run during a write. Returns `Closed` after `close`.
- `write`: sends `f` to the writer thread, runs it in `BEGIN IMMEDIATE`, commits when `f` returns `Ok` and rolls back on `Err`, and blocks the caller until done. Writes run in arrival order. Returns `Closed` after `close`. A panic in `f` rolls back and resumes in the caller; the writer keeps serving. Test: concurrent writers from several threads never interleave.
- `close`: lets the queued writes finish, waits for running reads, then closes every connection; later calls on any clone return `Closed`. Concurrent `close` calls all return only once everything is closed. Used by app shutdown and by app-shell's delete-local-data.
- `restore_recovery_copy`: replaces `db` with `recovery_copy` (and removes the `-wal` and `-shm` files) while no `Db` is open. It copies the recovery copy to a staging file and passes `PRAGMA quick_check` before touching `db`, so a missing or corrupt copy leaves the database intact; the sidecars are removed before the staged file is renamed over `db`, so the old WAL is never replayed onto the restored file.

```rust
impl<E: Clone + Send + 'static> Bus<E> {
    pub fn new() -> Self;
    pub fn emit(&self, event: E);
    pub fn subscribe(&self) -> crossbeam_channel::Receiver<E>;
}
```

Each domain owns one `Bus` for its events. `emit` never blocks: every subscriber has an unbounded channel and receives events in emit order. A dropped receiver is removed on the next `emit`.

```rust
pub fn spawn_worker<C: Send + 'static>(
    name: &'static str,
    run: impl FnOnce(crossbeam_channel::Receiver<C>, StopToken) + Send + 'static,
) -> Worker<C>;
impl<C> Worker<C> {
    pub fn send(&self, command: C) -> bool;   // false once stopped
    pub fn stop(self);                        // sets the token, waits for the thread to return
}
```

A worker is one named OS thread. `run` checks `StopToken::is_stopped()` between units of work and never stops mid-transaction.

```rust
pub fn init_logging(paths: &Paths, verbose: bool) -> Result<LogGuard, InfraError>;
```

`tracing` to `<logs>/supermessage.<YYYY-MM-DD>.log` as JSON lines without span fields, one file per day, seven files kept. Every crate logs at `info`, but Tauri's asset protocol (`tauri::protocol::asset`), which is off: it names the path of each file it refuses or cannot find, and a staged file's path holds its name. `verbose` adds the `debug` lines of the app's own crates (targets starting `sm_`). Records made through the `log` crate reach the same filter and file. It also installs a panic hook that logs each panic at `error` with its source location and backtrace, never its message, then runs the hook installed before it. The subscriber is a `tracing_subscriber` registry with the file as one layer, so an exporter (Sentry's log layer, for production monitoring) is one more layer over the same events and changes no call site. Hold the `LogGuard` until exit; dropping it flushes. Only typed fields: codes, counts, durations, versions, source locations. Tests: `writes_json_lines_at_info_and_above_and_panics_without_their_message`, `verbose_adds_only_the_apps_own_debug_lines`.

```rust
pub struct CrashReports;
impl CrashReports {
    pub fn init(enabled: bool, release: &'static str) -> CrashReports;
    pub fn set_enabled(&self, enabled: bool);
    pub fn is_enabled(&self) -> bool;
}
```

Starts Sentry with the build's DSN (`SUPERMESSAGE_SENTRY_DSN` at compile time; without one, nothing is reported), `send_default_pii(false)`, `max_breadcrumbs(0)`, and panics as the only capture source (no minidumps, no memory capture; the contexts integration supplies the OS version and Mac model). A `before_send` scrubber (`sm_infra::scrub`) keeps the exception type, stack frames (function, file name, line), release, OS version, and Mac model, plus the event's id, time, level, and platform, and drops everything else, including the panic message. `set_enabled(false)` takes effect immediately: the scrubber drops every event while disabled; `is_enabled` reads the current state. Tests: `set_enabled_switches_the_scrubber_at_once`; a panic whose message contains a phone number produces an event with no message and no string from the panic.

### Db

#### Local SQLite

None owned. Reads and writes `PRAGMA user_version` only.

#### `chat.db`

None.

## Bridge

`sm-app` (`client/src-tauri/`) is the entry point. It wires crates together and owns no product behavior.

- **Startup:** `Paths::resolve` → `init_logging` → `Db::open` → read app-shell settings → `CrashReports::init(settings.crash_reports)` (off when the settings cannot be read) → construct each domain → start each domain's workers → register commands and events → open the window. When `Db::open` fails (a `NewerSchema` error), `sm-app` manages `Recovery { paths, error }` instead of `App`, starts no crash reporter because the setting is unreadable, and app-shell's recovery screen reads it.
- **Commands:** each is a free `pub async fn` in `src/commands/<domain>.rs` with `#[tauri::command]` and `#[specta::specta]`, taking `tauri::State<'_, App>` plus the arguments in its domain spec. Names are globally unique; each domain spec lists its own. The one command outside a domain is `log_client_error`, in `src/telemetry.rs` ([Telemetry](#telemetry)).
- **Errors:** every command returns `Result<T, CommandError>`:

  ```rust
  #[derive(Serialize, specta::Type)]
  pub struct CommandError { pub code: String, pub retryable: bool }  // code = "<domain>.<variant>"
  ```

  Each domain spec lists its error variants and codes; `sm-app` maps them with one `From` impl per domain, each building its value with `CommandError::new`, which logs the failure ([Telemetry](#telemetry)).
- **Events:** `sm-app` subscribes to every domain `Bus` and re-emits each event to the webview through a `#[derive(tauri_specta::Event)]` newtype whose name the domain spec gives, logging it first ([Telemetry](#telemetry)).
- **Bindings:** `tauri_specta::Builder` with `ErrorHandlingMode::Throw`, `function_casing(CamelCase)`, and `dangerously_cast_bigints_to_number()` (every exported integer is a row id, count, or Unix millisecond value below 2^53). Debug builds write `client/src/bindings.ts`; `cargo test -p sm-app` fails when the committed file differs, and `SM_UPDATE_BINDINGS=1 cargo test -p sm-app` rewrites it. `tauri-specta` is pinned to an exact version (`=2.0.0-rc.29` at the time of writing).
- **The model:** `sm-app` gives the assistant `ModelApi::system()`; which endpoint and model it calls is the reader's choice, stored by the assistant ([assistant](systems/assistant/README.md#rust-api)). Nothing about a model is compiled in.
- **Privacy prompts:** `client/src-tauri/Info.plist` holds the usage descriptions macOS shows with a permission prompt (`NSContactsUsageDescription`, `NSAppleEventsUsageDescription`); Tauri merges it into the bundle and embeds it in debug builds.
- **Window:** closing the window hides it and the app stays in the Dock; clicking the Dock icon shows it again; Cmd-Q quits.
- **Shutdown:** on quit (`RunEvent::Exit`), `App::shut_down` stops every worker, then calls `Db::close`; app-shell's `install_update` and `delete_local_data` call the same method. Only the first call does the work, and it holds a lock throughout, so every caller returns only once the workers are stopped and the database is closed.

## Client

React, TypeScript (strict), Vite, and pnpm; versions are pinned in `client/package.json`.

- **Components:** React Aria Components for every interactive primitive (list, grid, combobox, menu, dialog), so keyboard and VoiceOver behavior come from one library. Styling is CSS Modules; design tokens are CSS variables in `client/src/ui/tokens.css`. The Claude canvas palette maps to these semantic names, including raised surfaces, overlay scrims/shadows, selection, six avatar tones and geometry; it does not create a parallel token system. Active blue row selection uses `#0060df` with white primary text and 88%-white secondary text; both text treatments keep at least 4.5:1 contrast against the selection background in either theme. Shared dialogs support optional presentation classes and a visually hidden accessible title for compact palettes.
- **Data:** TanStack Query caches every command result with `staleTime: Infinity`; data changes only when an event invalidates it. Query keys are `[domain, command, ...args]`. Long lists use TanStack Virtual, except a React Aria collection whose keyboard navigation must reach unmounted rows, which uses React Aria's `Virtualizer` ([conversations](systems/conversations/README.md#depends-on)' sidebar).
- **Events:** `client/src/app/events.ts` listens to every Tauri event once and calls the invalidation handlers each feature registers at module load with `onEvent(events.<name>, handler)`, which returns its unsubscribe function. `main.tsx` renders only after `eventsReady()` resolves, so no query fetches before its event listener is attached; a listener that failed to attach is retried by the next `eventsReady()`.
- **Features:** a feature folder exports its public surface from `index.ts`. A feature imports only `ui/`, `bindings.ts`, and other features' `index.ts`.
- **Crash reports:** `client/src/app/telemetry.ts` starts `@sentry/react` with the same DSN and the same scrubber rules (no breadcrumbs, no error messages, stack frames only; a frame keeps only its path inside the app's own bundle, and frames from any other location are dropped), enabled from the `crash_reports` setting.
- **Error log:** `main.tsx` passes the window's `error` and `unhandledrejection` events to `telemetry.ts`'s `logUncaught`, which sends [`log_client_error`](#telemetry) the error's type, or a rejected command's code, and the app's own stack frames, throw site first, under the scrubber's rules; a type or code holding anything but letters, `_`, and `.` is replaced by the thrown value's JavaScript type. The line stays in the local log, so it is written without a DSN and whatever the `crash_reports` setting. A debug build (`TAURI_ENV_DEBUG`) is not minified, so the frames point at readable code. Test: `logs an uncaught error as its type and app frames, and a rejected command as its code`.

```text
client/src/app/
├── main.tsx        mounts <App/> in the Tauri window
├── App.tsx         renders app-shell's Shell, handing it the client crash-report switch
├── providers.tsx   QueryClientProvider, event bridge
├── events.ts       one listener per Tauri event → feature invalidation handlers
└── telemetry.ts    @sentry/react with the scrubber, and the uncaught-error log
```

## Telemetry

What the app records about itself, in one pipeline: every crate logs through `tracing`, [infra](#infra)'s `init_logging` writes those events to the local log file, and crashes go to Sentry through `CrashReports` and the client's `@sentry/react`. A log line is written where its event happens; only the machinery is shared, and it lives in the three places under Code. Nothing recorded carries content ([Infra](#invariants)'s law), and only crash reports leave the Mac.

| Record | Level | Written by |
| --- | --- | --- |
| A domain's failure or pause, with its error code | `warn`, `error` | the domain, where it happens |
| A failed command | `warn` | `CommandError::new` |
| A command the webview called | `debug` | `telemetry::trace_commands` |
| An event sent to the webview | `debug`; a source status change `info` | the event threads in `sm-app`'s `run` |
| `started` (with the release) and `stopped` | `info` | `sm-app`'s `run` |
| A panic | `error` | `init_logging`'s hook |
| An uncaught client error | `error` | `logUncaught` through `log_client_error` |
| A crash report | sent to Sentry | `CrashReports`; the client's `initCrashReports` |

`debug` lines are written only by a debug build, which passes `verbose` to `init_logging`.

- **Failed commands:** every `From` impl builds its `CommandError` with `CommandError::new`, which logs `command failed` with the code, `retryable`, the domain error's `Debug` form, and the source line where the command gave up (the `?`, through `#[track_caller]`), so each failed command leaves exactly one line. `SearchError::InvalidQuery`, whose problems name contacts, logs their number instead. Test: `a_failed_command_is_logged_once_with_where_it_gave_up`.
- **Commands:** `trace_commands` wraps the invoke handler and logs each command's name before running it; arguments are never logged.
- **Events:** before re-emitting, the bridge logs a changed setting's key, search rebuild progress, a message-store event, a send's new state, a source status change, and that the assistant's chat or model changed, without what changed; `thumbnail-ready` and `assistant-delta` are not logged.
- **Client errors:**

  ```rust
  pub async fn log_client_error(name: String, stack: Vec<String>) -> Result<(), CommandError>;
  ```

  Logs `client error` with `name` (an error's type, or a rejected command's code) and `stack` (the app's own frames, throw site first), exactly as the client's `logUncaught` scrubbed them ([Client](#client)). It takes no state, so it also works in recovery, and it never fails.
- **A new log line** is a `tracing` macro at the event, with typed fields only: a code, count, duration, or version. A value is logged with `?` only when its type cannot hold content.
- **A new destination** (Sentry's log layer, for production monitoring) is one more layer on `init_logging`'s registry; no call site changes.

```text
core/infra/src/telemetry/         the pipeline: init_logging, CrashReports, the scrubber
client/src-tauri/src/telemetry.rs trace_commands, log_client_error
client/src-tauri/src/error.rs     CommandError::new logs each failed command
client/src/app/telemetry.ts       the client's crash reports, scrubber, and logUncaught
```

## Dependency direction

`source → message_store → search`; `message_store → conversations`; `sending` reads `message_store` and calls `messages_automation`; `assistant` reads `search` and `message_store` and calls `model_api`. Integrations and infra are leaves; nothing imports upward. The [crate table](#crate-dependencies) is the exact form.
