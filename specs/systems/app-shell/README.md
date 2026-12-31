Status: target

# App shell

The frame around every other system: the window and its lifecycle, the keyboard map and command registry, permission onboarding, Settings, updates, diagnostics, and deleting local data. It owns no message data. It makes the whole app keyboard-complete and predictable ([docs/architecture.md](../../../docs/architecture.md) §7), gets a new user through the permissions the app needs, and keeps the user's settings.

## Ownership

### Owns

- The `setting` table in [0004_app_shell_init.sql](../../../core/migrations/0004_app_shell_init.sql) and the defaults and validation of every setting.
- Window lifecycle: close hides the window and the app keeps running in the Dock (⌘W closes a [conversations](../conversations/README.md) tab, and the window only on its last tab); clicking the Dock icon shows it; ⌘Q quits.
- Updates through `tauri-plugin-updater`, open at login through `tauri-plugin-autostart`, and applying the crash-report setting to [infra](../../ARCHITECTURE.md#infra)'s `CrashReports`.
- Delete local data, the startup recovery screen for a newer database schema, and diagnostic bundles.
- Tauri command file `client/src-tauri/src/commands/app_shell.rs` and client feature `client/src/features/shell/` (window layout, command registry, keyboard map, onboarding, Settings, coverage indicator).

### Does not own

| Concern | Owner |
| --- | --- |
| Full Disk Access status | [messages-source](../messages-source/README.md) (`get_source_status`) |
| Contacts access and names | [message-store](../message-store/README.md) (`request_contacts_access`) |
| Automation permission | [sending](../sending/README.md) (`get_automation_status`, `request_automation`), asked during onboarding, and at the first send when it was skipped there |
| Accessibility permission | [sending](../sending/README.md) (`get_accessibility`, `request_accessibility`), asked during onboarding |
| Coverage numbers | [message-store](../message-store/README.md) (`get_coverage`) |
| Palette results; sidebar and timeline | [search](../search/README.md); [conversations](../conversations/README.md) |
| Connections, migrations, the recovery copy, crash-report transport | [infra](../../ARCHITECTURE.md#infra) |
| Publishing signed updates | release (engineering, program 6) |
| The Assistant section of Settings: its model and API key | [assistant](../assistant/README.md#client) (`AssistantSettings`) |

### Invariants

- **Absent means default.** Only changed settings are stored and defaults live in code, so a new setting needs no migration.
- **Settings are typed at the boundary.** `set_setting` takes a typed `SettingUpdate`, keyboard overrides are checked for shortcut syntax, and favorite emoji must be non-empty, at most 64 bytes, and free of whitespace and control characters, so no unknown key or invalid value reaches the table. Enforced by unit tests per variant.
- **Open at login is opt-in** ([docs/architecture.md](../../../docs/architecture.md) §3).
- **Crash reports are on by default and turning them off is immediate.** `crash_reports` defaults to `true`; setting it to `false` calls `CrashReports::set_enabled(false)` before returning, and the client stops its reporter in the same render. Enforced by `opting_out_of_crash_reports_stops_the_scrubber_before_returning` and `concurrent_settings_apply_their_effects_in_commit_order` in [commands/app_shell.rs](../../../client/src-tauri/src/commands/app_shell.rs), infra's `set_enabled_switches_the_scrubber_at_once`, and `Shell.test.tsx`.
- **Deleting local data never touches Apple's Messages data** ([docs/architecture.md](../../../docs/architecture.md) §9). Enforced by `deleting_local_data_removes_exactly_the_database_its_copies_and_thumbnails`, which also checks that `~/Library/Messages` and the logs are unchanged.
- **An update never interrupts a send.** `install_update` holds `sending.pause_submissions(60 s)` from before the install until the relaunch; if a submission is still running after 60 s it fails with `UpdateBusy` and installs nothing. Enforced by `a_busy_send_aborts_the_update_before_anything_stops`.
- **Diagnostics are previewed before they leave the app** and contain no content: versions, status codes, counts, and content-free logs. Enforced by `diagnostics_hold_versions_status_codes_and_recent_logs_only`.

### Depends on

- [message-store](../message-store/README.md): `coverage` (diagnostics).
- [sending](../sending/README.md): `pause_submissions` (update gate), `automation_status` (diagnostics).
- [messages-source](../messages-source/README.md): `status` (diagnostics).
- [infra](../../ARCHITECTURE.md#infra): `Db`, `Paths`, `CrashReports`, `Db::close`, `Db::restore_recovery_copy`, every `Worker::stop`.
- `tauri-plugin-updater`, `tauri-plugin-autostart` (`MacosLauncher::LaunchAgent`), `tauri-plugin-opener`, `tauri-plugin-dialog` (the save dialog, from the client; [sending](../sending/README.md#tauri-commands)'s open panel, from Rust), and `zip` (the diagnostics archive).

### Code

```text
core/domains/app_shell/                sm-app-shell
└── src/
    ├── api.rs                         types and AppShell: settings, set, events
    ├── domain/                        pure rules: defaults, validation, shortcut grammar
    └── store.rs                       the only SQL against `setting`
client/src-tauri/src/commands/app_shell.rs   settings side effects, window, menu bar, updates, delete local data, diagnostics, recovery
client/src/features/shell/
├── index.ts                           Shell, registerCommand, useCommand, CoverageIndicator, useTimeZone
├── registry.ts                        command registry, shortcut grammar, and keyboard dispatch
├── queries.ts                         query options and their event handlers, the setting mutation, the Contacts request, useTimeZone
└── components/                        Shell (screen choice, shell commands, menu bar), Layout, SetupScreen, Onboarding, SetupError,
                                       SourceStatusMessage, CoverageIndicator, UpdateBanner, Settings (with diagnostics and
                                       delete local data), KeyboardShortcuts, RecoveryScreen, CommandList
```

### Current gaps

- [ ] Outside onboarding, a failed `get_source_status` command has no visible error or explicit retry in `Screen` or `CoverageIndicator`. The onboarding access step handles this failure; the main window still needs the same recovery path.
- [ ] Local app bundles use ad hoc signing, whose designated requirement is tied to the binary hash. Rebuilding can invalidate Full Disk Access and Contacts grants; after the final build, grant access to that exact bundle again. Release (engineering, program 6) must supply a stable signing identity and validate permission continuity across updates. [Apple: code signing requirements](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/).
- [ ] `plugins.updater.endpoints` and `plugins.updater.pubkey` in [tauri.conf.json](../../../client/src-tauri/tauri.conf.json) are empty, so every update check fails with `Update` and makes no request. Release (engineering, program 6) sets them to the published `latest.json` URL and the updater's public key.

## Interfaces

### Types

```rust
// all derive Clone, Serialize, Deserialize, specta::Type; SendShortcut, SettingUpdate, and SettingKey
// add #[serde(rename_all = "snake_case")], so an update is {"<key>": <value>}, exactly its `setting` row
pub enum SendShortcut { Return, CmdReturn }
pub struct Settings {
    pub send_shortcut: SendShortcut,                       // default Return
    pub keyboard_overrides: BTreeMap<String, String>,      // command id → shortcut, e.g. "search.open" → "mod+shift+f"; default {}
    pub favorite_emoji: [Option<String>; 10],              // each emoji shortcut's emoji (⌃⌘1 … ⌃⌘0); default all None
    pub open_at_login: bool,                               // default false
    pub crash_reports: bool,                               // default true
    pub onboarding_completed: bool,                        // default false
}
pub enum SettingUpdate {
    SendShortcut(SendShortcut),
    KeyboardOverrides(BTreeMap<String, String>),
    FavoriteEmoji(Box<[Option<String>; 10]>),
    OpenAtLogin(bool),
    CrashReports(bool),
    OnboardingCompleted(bool),
}
pub enum SettingKey { SendShortcut, KeyboardOverrides, FavoriteEmoji, OpenAtLogin, CrashReports, OnboardingCompleted }

pub enum StartupState { Ready, NewerSchema { found: u32, known: u32 } }
pub enum SystemSettingsPane { FullDiskAccess, Contacts, Automation, Accessibility }
pub struct UpdateInfo { pub version: String, pub notes: Option<String> }
pub struct DiagnosticsFile { pub name: String, pub content: String }
pub struct MenuCommand { pub id: String, pub title: String }  // title includes the effective shortcut, e.g. "Settings… (⌘,)"

#[derive(Clone)]
pub enum ShellEvent { SettingsChanged { key: SettingKey } }

#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    #[error("invalid shortcut")] InvalidShortcut { command: String },   // app_shell.invalid_shortcut
    #[error("invalid emoji")] InvalidEmoji,                              // app_shell.invalid_emoji
    #[error("update")] Update,                                          // app_shell.update; check, download, or signature failed; retryable
    #[error("update busy")] UpdateBusy,                                 // app_shell.update_busy; a send is still being submitted; retryable
    #[error("io")] Io,                                                  // app_shell.io
    #[error("db")] Db(#[from] InfraError),                              // app_shell.db
}
```

Shortcut grammar: modifiers from `mod` (⌘), `shift`, `alt`, `ctrl`, each at most once and in that order, joined with `+`, then one key (`a`–`z`, `0`–`9`, `enter`, `escape`, `up`, `down`, `left`, `right`, `space`, `tab`, `,`, `[`, `]`, `/`). The fixed order makes equal shortcuts equal strings, so conflicts are string comparisons. The grammar is implemented twice, in `domain/` and in `registry.ts`, and both test the same valid and invalid cases.

### Rust API

```rust
impl AppShell {
    pub fn new(db: Db) -> AppShell;
    pub fn settings(&self) -> Result<Settings, ShellError>;
    pub fn set(&self, update: SettingUpdate) -> Result<Settings, ShellError>;
    pub fn events(&self) -> crossbeam_channel::Receiver<ShellEvent>;
}
```

- `settings`: stored values over defaults, one read. A stored row with an unknown key is ignored; a value that does not fit its setting's type fails with `Db(Sqlite(DatabaseCorrupt))`.
- `set`: validates (`InvalidShortcut` names the first bad entry in command-id order; `InvalidEmoji` for a favorite emoji that breaks the rule above), upserts the key's JSON value and `updated_at` and reads the new settings in one write transaction, emits `SettingsChanged` after it commits, and returns the new settings. A failed write emits nothing. Test: round trip and rejection per variant, the event observed after the commit.

The remaining behavior lives in the command file, because it drives Tauri plugins and other domains' workers; its contracts are under Tauri commands.

### Events

| Event | Tauri name | Emitted when |
| --- | --- | --- |
| `ShellEvent::SettingsChanged { key }` | `settings-changed` | After `set` commits |
| `UpdateInfo` | `update-available` | The update thread's check finds a newer signed version it has not announced (at launch, then every 24 h) |
| `String` (a command id) | `menu-command-selected` | The user chooses that command in the menu bar's Commands menu |

### Tauri commands

```rust
pub async fn get_startup_state(handle: AppHandle) -> Result<StartupState, CommandError>;
pub async fn restore_recovery_copy(recovery: State<'_, Recovery>, handle: AppHandle) -> Result<(), CommandError>;
```

`get_startup_state` reports whether `Db::open` succeeded; it takes the `AppHandle` because `App` is not managed in recovery, and reads `Recovery` when it is managed. An open failure other than `NewerSchema` has no recovery screen and returns that error's infra code (`infra.io`, `infra.sqlite`). `restore_recovery_copy` (only in recovery, where no `Db` is open; Tauri rejects the call when `Recovery` is not managed) calls `Db::restore_recovery_copy` (`app_shell.db` on failure, leaving the database intact) and restarts the app. Test: `startup_state` in both states.

```rust
pub async fn get_settings(app: State<'_, App>) -> Result<Settings, CommandError>;
pub async fn set_setting(app: State<'_, App>, handle: AppHandle, update: SettingUpdate) -> Result<Settings, CommandError>;
```

`set_setting` calls `set`, then applies the side effect before returning: `OpenAtLogin` enables or disables the autostart launch agent; `CrashReports` calls `CrashReports::set_enabled`. Calls are serialized across the write and its side effect, so concurrent calls apply their effects in commit order. A failed launch-agent change returns `Io` after the setting is saved.

```rust
pub async fn get_time_zone() -> Result<Option<String>, CommandError>;
```

The Mac's time zone as it is now, by IANA name (`sm_app_shell::system_time_zone`): the zone `/etc/localtime` links to, read again on every call, which macOS relinks whenever the time zone changes, including when it sets it from the Mac's location. `None` when the link names no zone (`time_zone_name`: what follows its `zoneinfo/`, each part only letters, digits, `_`, `-`, and `+`). The webview's own zone (`Intl`'s default) stays the one the app started in, so a Mac that moved would keep showing times where it was. Test: `a_time_zone_is_named_by_what_its_link_points_at_in_the_zone_database`.

```rust
pub async fn open_system_settings(handle: AppHandle, pane: SystemSettingsPane) -> Result<(), CommandError>;
```

Opens `x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles`, `?Privacy_Contacts`, `?Privacy_Automation`, or `?Privacy_Accessibility` through the opener plugin's Rust API (no webview permission); `Io` when it fails.

```rust
pub async fn check_for_update(handle: AppHandle) -> Result<Option<UpdateInfo>, CommandError>;
pub async fn install_update(app: State<'_, App>, handle: AppHandle) -> Result<(), CommandError>;
```

The updater reads `latest.json` from `plugins.updater.endpoints` in [tauri.conf.json](../../../client/src-tauri/tauri.conf.json) (where a release publishes it) and verifies the update's signature against `plugins.updater.pubkey` there; release supplies both. `check_for_update` returns the newer version's `UpdateInfo` (`version`, and the release notes as `notes`), `None` when there is none, and `Update` when the check fails, including when no endpoint is configured; it emits nothing. A thread (`sm-app-shell-updates`, started only when startup is `Ready`) checks at launch and then every 24 h and emits `update-available` once per version it has not announced (`newly_available`); a failed check logs only the error code. Test: `each_new_version_is_announced_once`.

`install_update` checks again, then downloads and verifies (`Update` on failure, nothing else changed), takes `sending.pause_submissions(60 s)` (`UpdateBusy` on timeout, installing nothing and stopping nothing), stops every worker and closes the database (`App::shut_down`), installs, and relaunches; the pause guard is held until the process exits. Once the database is closed no command works, so an install that fails after it still relaunches, on the current version, and logs only its code. Test: `a_busy_send_aborts_the_update_before_anything_stops`.

```rust
pub async fn delete_local_data(app: State<'_, App>, handle: AppHandle) -> Result<(), CommandError>;
```

Called only after the Settings confirmation dialog. Stops every worker and `Db::close` (`App::shut_down`: conversations, sending, message-store, then search, then the database; stopping the sending worker waits for a submission in progress, and a send requested after that only queues into the database being deleted), deletes `supermessage.sqlite` with its `-wal` and `-shm` files, the recovery copy, and the thumbnails directory (a file already absent is skipped), then restarts into onboarding, because the new database has no settings. Forgets the Assistant's API key in the Keychain (`remove_api_key`), since the model it belongs to is in the database. Leaves logs and `~/Library/Messages` untouched. Once the database is closed no command works, so a deletion that fails part-way still restarts and logs only the error kind; deleting again removes what is left. Test: `deleting_local_data_removes_exactly_the_database_its_copies_and_thumbnails`.

```rust
pub async fn preview_diagnostics(app: State<'_, App>) -> Result<Vec<DiagnosticsFile>, CommandError>;
pub async fn save_diagnostics(app: State<'_, App>, destination: PathBuf) -> Result<(), CommandError>;
```

`preview_diagnostics` assembles, in order: `versions.txt` (`app: <version>`, `macOS: <version>`, `model: <Mac model>`, the last two from `sysctl` `kern.osproductversion` and `hw.model`, `unknown` when unreadable); `status.json` (`source`: `SourceStatus`; `automation`: `AutomationStatus`; `contacts`: `ContactsAccess`; `coverage`: `messages`, `history`, `decode_failures`, and `attachments_unavailable`, or `null` when coverage cannot be read); then every `supermessage.*.log` in `Paths::logs` modified in the last three days, oldest first. `save_diagnostics` assembles the same files again and writes exactly them as a zip to the path the user chose in the save dialog; nothing is kept or sent. Before writing, it resolves the destination's directory and any symlink at the destination (opening nothing) and refuses, with `Io`, a path that resolves inside `~/Library/Messages` or the app's data directory (the database, its sidecars, the recovery copy, the thumbnails) or that cannot be resolved, so a crafted path can never overwrite Apple's or Supermessage's data. Both fail with `Io` when a log cannot be read or the zip cannot be written. Tests: `diagnostics_hold_versions_status_codes_and_recent_logs_only`, `diagnostics_are_never_saved_into_messages_or_the_app_data`.

```rust
pub async fn set_menu(handle: AppHandle, commands: Vec<MenuCommand>) -> Result<(), CommandError>;
```

Replaces the menu bar with Tauri's default macOS menus plus a Commands menu, before Window and Help, holding one item per command in the given order, with the command id as the item id and `title` as its text. Items carry no key equivalent: a menu accelerator and the page's keydown dispatch could both see one press and run a command twice (two sends for ⌘↩), so the page's dispatch is the only keyboard path and the shortcut appears only in the item's text. Choosing an item emits `menu-command-selected` with its id. `Io` when the menu cannot be built. Test: `Shell.test.tsx`.

### Client

| Query key | Command | Invalidated by |
| --- | --- | --- |
| `['app_shell', 'get_startup_state']` | `getStartupState` | never |
| `['app_shell', 'get_settings']` | `getSettings` | `settings-changed`; a failed read is not retried when another component mounts |
| `['source', 'get_source_status']` | `getSourceStatus` | `source-status-changed` |
| `['message_store', 'get_coverage']` | `getCoverage` | `message-store-coverage-changed`, `message-store-reset` |
| `['message_store', 'get_contacts_access']` | `getContactsAccess` | after `requestContactsAccess` |
| `['app_shell', 'check_for_update']` | `checkForUpdate` | never; `update-available` writes its payload into this query with `setQueryData`, so the event cannot trigger another check |
| `['app_shell', 'get_time_zone']` | `getTimeZone` | none; macOS tells the webview of no change, so it is read again every minute and whenever the window becomes active (`refetchOnWindowFocus: 'always'`) |

`useTimeZone()` is the IANA name of the zone every time and day is shown in, across the app: that query's zone, or the webview's own while none is read or `Intl` does not know the one read. Conversations' times and days and search's hit times and `after:`/`before:` days use it, so a Mac that moves shows them in its new zone within a minute, with no relaunch. Test: `timeZone.test.tsx`.

Screens, in priority order: a loading status while startup or settings load; an error screen with Try Again when either read fails; the recovery screen when `NewerSchema`; onboarding until `onboarding_completed`, and again once source status is `NeedsFullDiskAccess` after it (the client then saves `OnboardingCompleted(false)`: macOS withdraws every permission from an updated app, which it takes for a new one, and asks for a relaunch when Full Disk Access is turned on, so setup stays incomplete across that relaunch and each permission is asked for in turn there, not in the middle of use); otherwise the main layout, laid out as Messages.app is, with [assistant](../assistant/README.md#client)'s row at the top of the sidebar and its chat in a conversation's whole place while it shows (the tab bar across the top while two or more tabs are open, then the flush 280 px conversation sidebar | the conversation's header, timeline, and composer, or sending's `NewMessage` in place of the timeline and composer while conversations' `newMessage` is set, with the palette, and sending's `AddPeople` while conversations' `adding` is set, as overlays; the conversation's column is as wide as the window leaves it and no wider, whatever one line in it would take, so a reply's quote or a long word in the field is cut short or wrapped and nothing runs past the window's edge at any size), the update banner above it when there is one, and the coverage indicator as one quiet line below it. The window has no title bar (`titleBarStyle: Overlay` with a hidden title, traffic lights inset over the sidebar, or over the tab bar while it shows, when the sidebar's top shrinks to a margin): the sidebar's top, the conversation header, the tab bar, and a strip across the top of every other screen are drag regions, which is why the main window's capability allows `start-dragging`; it also allows `close`, which `conversations.close_tab` calls on the only tab. A failed startup or settings read never enters the main layout. Every screen other than the main layout is a `SetupScreen`: one raised card (12 px radius, 440 px wide at most) centered on the sidebar's panel color, with an icon tile in the avatar palette, a 20 px semibold title, secondary-color body text, and the design's 24 px, 6 px-radius buttons (accent-filled primary, window-colored secondary with a hairline border); onboarding cards also show "Step n of 5" with progress dots. A permission that is on shows a status row with a green dot, which updates on its own as macOS reports the change. Onboarding asks for every permission Supermessage uses, one a step, each opening with one sentence that says what needs it: (1) Full Disk Access, required to show conversations: the source status explained (`SourceStatusMessage`: for `NeedsFullDiskAccess` an Open System Settings button calling `open_system_settings(FullDiskAccess)` and numbered steps: open System Settings, turn on Supermessage (adding the running app with + if absent, or turning it off and on if it already shows on, as it does for an earlier build), come back since the screen updates on its own, and quit and reopen if macOS requires it; for `MessagesNotSetUp`, `UnsupportedSchema`, and `Unreadable` what is wrong and what fixes it), with an "is on" status row and Continue enabled once `source-status-changed` brings `Ready`; a failed access check shows an error and Try Again; (2) Contacts, optional, for automatic name, photo, and profile updates from all accounts synced to macOS Contacts: while `NotDetermined`, arriving from Full Disk Access shows the macOS Contacts prompt at once (`requestContactsAccess`, once per visit) with a hint to choose Allow, and the user's answer moves on to the next step; after a failed request, Allow Access retries and Not Now skips; when `Denied`, Open System Settings (`open_system_settings(Contacts)`) or Not Now, and the step shows access as on with Continue once `message-store-coverage-changed` reports `Authorized`; a failed status read offers Try Again or skip, and a failed permission request stays on this step with an error and allows retry or skip; permission controls are disabled while the system prompt is pending; (3) Automation of Messages, which sending needs: while `NotAsked`, arriving shows the macOS prompt (`requestAutomation`, once per visit; it starts Messages hidden first, since macOS asks only about a running one) with a hint to choose Allow, and Allow Access asks again; when `Denied`, Open System Settings (`open_system_settings(Automation)`) or Not Now, and the step shows it as on with Continue once `getAutomationStatus` (re-checked every second while `Denied`, since macOS announces no change) reports `Granted`; a failed status read or request offers Try Again or skip; (4) Accessibility, which tapbacks, replies, and starting a conversation need to work through Messages: while off, arriving shows the macOS Accessibility prompt (`requestAccessibility`, once per visit), so it is not first asked mid-use; Open System Settings (`open_system_settings(Accessibility)`, with a hint to turn the switch off and on if it already shows on) or Not Now, and the step shows access as on with Continue once `getAccessibility` (re-checked every second while off, since macOS announces no change) reports it; a failed status read offers Try Again or skip; (5) crash reports, a notice with the saved `crash_reports` value, default on; then Get Started saves `OnboardingCompleted(true)`. Saving the preference or completion disables the controls; failures show a visible error. Completion changes the screen only after the write succeeds, so a rejected write stays on the final step with Get Started available to retry. Tests: `Shell.test.tsx`.

Settings → Review Setup… saves only `OnboardingCompleted(false)`, then returns to the first onboarding step. It keeps the index, drafts, pins, saved searches, and all other preferences. A failed write leaves Settings open with an error and allows retry. Tests: `reviews setup without deleting local data or changing other preferences` in `Shell.test.tsx`.

`CoverageIndicator` shows history import progress while it runs, the source status when it is not `Ready`, and, by Contacts access, a button that asks for it (`NotDetermined`) or opens its System Settings pane (`Denied`). While access is `NotDetermined` (onboarding finished before Contacts was asked, or macOS no longer has an answer for this build), the indicator shows the macOS prompt itself once when the main window opens; the button remains for a failed request. `UpdateBanner` shows the version in `['app_shell', 'check_for_update']` with Install and Relaunch (`installUpdate`), and explains `app_shell.update_busy` and `app_shell.update`. `message-store-coverage-changed` invalidates both coverage and Contacts access, so changing permission in System Settings updates the access button without relaunching. Settings shows [account](../account/README.md#client)'s `AccountSettings` as its Account section while signed in, and adds Preview Diagnostics (`previewDiagnostics`, each file's name and content) then Save… (the dialog plugin's `save()`, then `saveDiagnostics(path)`; nothing when cancelled), and Delete Local Data…, which opens an `alertdialog` that outside clicks do not dismiss and calls `deleteLocalData` only from its Delete button.

Command registry (client-only types):

```ts
export type CommandId = `${string}.${string}`;           // "<feature>.<action>"
export type Scope = 'global' | 'palette' | 'timeline' | 'composer';
export interface Command {
  id: CommandId;
  title: string;                                         // shown in menus and the command list
  scope: Scope;
  defaultShortcut?: string;                              // shortcut grammar above
  enabled?: () => boolean;
  once?: boolean;                                        // runs once a key press, not again while the key is held
  run: () => void;
}
export function registerCommand(command: Command): () => void;   // returns unregister
export function useCommand(id: CommandId): { run: () => void; shortcut?: string };
```

The effective shortcut is `keyboard_overrides[id] ?? defaultShortcut`. `global` overlaps every scope; any other scope overlaps only itself. Registering two commands with the same effective shortcut in overlapping scopes, or a default shortcut outside the grammar, throws in development; Keyboard Shortcuts shows every command's effective shortcut and its conflicts, and changes it. Every command appears in the command list and in the macOS menu bar: while the main layout is shown, `Shell` calls `setMenu` with every registered command's id and its title followed by its formatted effective shortcut (`Settings… (⌘,)`) whenever a command or the overrides change, and a handler registered at module load runs the command named by `menu-command-selected` the way the command list does (`runCommand`).

Keyboard dispatch: one `keydown` listener spells the key press as a shortcut (the typed key when it is in the grammar, else the physical key, so ⇧ and ⌥ never change it), then runs the enabled command with that effective shortcut whose scope is the focused element's `data-region`, else the `global` one. While a text field has focus, only presses with ⌘ or ⌃ dispatch, so typing never runs a command. A held key runs its command again on every repeat, unless the command is `once`.

The client crash reporter starts off and is on only while startup is `Ready` and loaded settings have `crash_reports` true: never while settings load, after a failed read, or in recovery, so a stored opt-out holds from the first moment. A preference change shows in the settings cache before `set_setting` returns, so turning reports off stops the reporter at once; `onboarding_completed` changes only after its write succeeds. While any `set_setting` is in flight, neither its earlier saves' snapshots nor `settings-changed` overwrite the cache; the last save to settle refetches. Tests: `Shell.test.tsx`.

The main layout also registers [assistant](../assistant/README.md#client)'s `assistant.open`. It lists the Assistant's chat among the conversations (assistant's `useAssistantRow`, given to conversations' `listAssistant`), and while that chat shows puts its `AssistantChat` in the timeline's region and its `AssistantComposer` in the composer's. Commands registered here: `shell.settings` (⌘,), `shell.commands` (⌘K, the command list), `shell.shortcuts` (⌘/, Keyboard Shortcuts, as Slack, Discord, and Google Docs open theirs), `shell.emoji_shortcuts` (⇧⌘J, Keyboard Shortcuts with focus on the first emoji shortcut's emoji), `shell.toggle_sidebar` (⌃⌘S).

Keyboard Shortcuts (`KeyboardShortcuts`, also opened from Settings → Keyboard Shortcuts…) is a dialog listing first the ten emoji shortcuts ([conversations](../conversations/README.md#client)' `emojiShortcut`), each with its `favorite_emoji` as a button ("Choose…" when none) that opens conversations' `EmojiPicker` under it, or above it where the picker's 360 px do not fit under it and the room above is larger, whose choice saves `FavoriteEmoji` with that slot set, and a ✕ that saves it cleared; an emoji shortcut's recorded press must hold ⌘ or ⌃, since only those dispatch while a text field has focus, and any other is refused in the `role="alert"`; then every other command by title. Each row has its effective shortcut as a button. Choosing one records the next key press, spelled as dispatch spells it: Escape cancels, a press outside the grammar (a modifier alone) is ignored, and a shortcut another command uses in an overlapping scope is refused in a `role="alert"` naming that command. Otherwise it saves `KeyboardOverrides` with the command's entry set, or removed when the press is its default, and focus returns to the button. The press never reaches the dialog or dispatch, so recording a shortcut such as ⌘W or Return neither closes the dialog nor runs a command. A customized command has Reset (removes its entry), and Restore Defaults saves `{}`. Reset and ✕ remove themselves, so they leave focus on their row's first button, where Escape still closes the dialog. The menu bar, the command list, and every shortcut hint follow the change at once. Tests: `records a new shortcut on ⌘/, refusing one in use, and resets it` and `chooses each emoji shortcut's emoji on ⇧⌘J, beside the other shortcuts` in `Shell.test.tsx`.

The command list (`CommandList`) uses a 640 px modal with a 48 px query bar, accessible hidden dialog title, matching-command section, effective-shortcut keycaps and a navigation footer; constrained windows clamp its width and scroll its list. It lists every command but conversations' emoji shortcuts (which act on the focus the list holds) with its effective shortcut under a search field that takes plain language: each command scores one per query word that starts a word of its title or id, after dropping filler words ("how do I", "the") and mapping everyday words to the commands' own (chat and thread → conversation, find → search, preferences → settings). Matches show best first; a query of only filler words lists everything, and no match shows "No matching commands". Enter or a click closes the list, clears the query, and runs the command. Tests: `Shell.test.tsx`.

## Db

### Local SQLite

Owns `setting` in [0004_app_shell_init.sql](../../../core/migrations/0004_app_shell_init.sql); a row exists only for a setting the user changed.

| Key | Value (JSON) | Default |
| --- | --- | --- |
| `send_shortcut` | `"return"` or `"cmd_return"` | `"return"` |
| `keyboard_overrides` | Object mapping a command id to a shortcut | `{}` |
| `favorite_emoji` | Array of ten, each an emoji or `null` | ten `null` |
| `open_at_login` | Boolean | `false` |
| `crash_reports` | Boolean | `true` |
| `onboarding_completed` | Boolean | `false` |

Reads no other owner's tables.

### `chat.db`

None.
