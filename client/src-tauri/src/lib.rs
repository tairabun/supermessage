mod commands;
mod error;
mod telemetry;

use std::{
    path::PathBuf,
    sync::{Mutex, PoisonError},
    thread,
};

use commands::{
    app_shell::{self, MenuCommandSelected, SettingsChanged, UpdateAvailable},
    assistant::{self, AssistantChanged, AssistantDelta, AssistantModelChanged},
    conversations::{self, ThumbnailReady},
    message_store::{
        self, MessageStoreChanged, MessageStoreCoverageChanged, MessageStoreReady,
        MessageStoreReset,
    },
    search::{self, SearchRebuildProgress},
    sending::{self, SendingOperationChanged},
    source::{self, SourceStatusChanged},
};
use sm_app_shell::{AppShell, ShellEvent};
use sm_assistant::{Assistant, AssistantEvent};
use sm_contacts::Contacts;
use sm_conversations::{Conversations, ConversationsEvent};
use sm_infra::{CrashReports, Db, InfraError, Paths, Worker, init_logging};
use sm_message_store::{ImportCommand, MessageStore, StoreEvent};
use sm_model_api::ModelApi;
use sm_search::{Search, SearchEvent};
use sm_sending::{Sending, SendingEvent};
use sm_source::{Source, SourceEvent};
use tauri::{DragDropEvent, Manager, RunEvent, WindowEvent, Wry};
use tauri_plugin_autostart::MacosLauncher;
use tauri_specta::{Casing, ErrorHandlingMode, Event};

pub use error::CommandError;

const RELEASE: &str = concat!("supermessage@", env!("CARGO_PKG_VERSION"));
const BINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/bindings.ts");

/// Managed state every command reaches; present only when the database opened.
pub struct App {
    pub paths: Paths,
    /// `~/Library/Messages`, which holds `chat.db`.
    pub messages: PathBuf,
    pub db: Db,
    pub app_shell: AppShell,
    /// Serializes `set_setting`, so its side effects apply in the order its writes commit.
    pub settings_writes: Mutex<()>,
    pub crash_reports: CrashReports,
    pub search: Search,
    pub source: Source,
    pub message_store: MessageStore,
    pub sending: Sending,
    pub conversations: Conversations,
    pub assistant: Assistant,
    /// Every domain worker, until the first of quit, `install_update`, and `delete_local_data`.
    workers: Mutex<Option<Workers>>,
}

struct Workers {
    assistant: Worker<()>,
    conversations: Worker<()>,
    sending: Worker<()>,
    message_store: Worker<ImportCommand>,
    search: Worker<()>,
}

impl App {
    /// Constructs every domain over the open database, its workers not yet started.
    fn new(paths: Paths, db: Db, messages: PathBuf, contacts: Contacts, api: ModelApi) -> App {
        let app_shell = AppShell::new(db.clone());
        let crash_reports = CrashReports::init(crash_reports_setting(&app_shell), RELEASE);
        let search = Search::new(db.clone());
        let source = Source::open(messages.join("chat.db"));
        let message_store = MessageStore::new(db.clone(), source.clone(), search.clone(), contacts);
        let sending = Sending::new(db.clone(), &paths, message_store.clone());
        let conversations = Conversations::new(db.clone(), &paths, message_store.clone());
        let assistant = Assistant::new(db.clone(), search.clone(), message_store.clone(), api);
        App {
            paths,
            messages,
            db,
            app_shell,
            settings_writes: Mutex::default(),
            crash_reports,
            search,
            source,
            message_store,
            sending,
            conversations,
            assistant,
            workers: Mutex::default(),
        }
    }

    /// Starts every domain worker. Subscribe to their events first, so no event is missed.
    fn start_workers(&self) {
        *self.workers.lock().unwrap_or_else(PoisonError::into_inner) = Some(Workers {
            search: self.search.start(),
            message_store: self.message_store.start(),
            sending: self.sending.start(),
            conversations: self.conversations.start(),
            assistant: self.assistant.start(),
        });
    }

    /// Stops every domain worker, dependents first, then closes the database. The lock is held
    /// throughout, so a concurrent caller returns only once everything is stopped and closed.
    pub fn shut_down(&self) {
        let mut workers = self.workers.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(Workers {
            assistant,
            conversations,
            sending,
            message_store,
            search,
        }) = workers.take()
        else {
            return;
        };
        assistant.stop();
        conversations.stop();
        sending.stop();
        message_store.stop();
        search.stop();
        if let Err(error) = self.db.clone().close() {
            tracing::error!(?error, "database did not close");
        }
    }
}

/// Managed instead of [`App`] when the database cannot open (for example `NewerSchema`),
/// so app-shell can show its recovery screen.
pub struct Recovery {
    pub paths: Paths,
    pub error: InfraError,
}

fn bindings() -> tauri_specta::Builder<Wry> {
    tauri_specta::Builder::new()
        .commands(tauri_specta::collect_commands![
            app_shell::get_startup_state,
            app_shell::restore_recovery_copy,
            app_shell::get_settings,
            app_shell::set_setting,
            app_shell::get_time_zone,
            app_shell::open_system_settings,
            assistant::get_chat,
            assistant::ask_assistant,
            assistant::retry_assistant,
            assistant::stop_assistant,
            assistant::get_model,
            assistant::set_model,
            conversations::list_conversations,
            conversations::get_conversation,
            conversations::find_conversation,
            conversations::load_timeline,
            conversations::load_timeline_newer,
            conversations::load_shared,
            conversations::load_thread,
            conversations::message_context,
            conversations::pin_conversation,
            conversations::unpin_conversation,
            conversations::mark_conversation_read,
            conversations::get_thumbnail,
            conversations::read_audio_message,
            conversations::open_attachment,
            conversations::open_link,
            app_shell::check_for_update,
            app_shell::install_update,
            app_shell::delete_local_data,
            app_shell::preview_diagnostics,
            app_shell::save_diagnostics,
            app_shell::set_menu,
            message_store::get_coverage,
            message_store::get_contacts_access,
            message_store::get_contact_details,
            message_store::request_contacts_access,
            message_store::suggest_recipients,
            search::parse_query,
            search::search,
            search::search_page,
            search::suggest_terms,
            search::search_conversations,
            search::list_saved_searches,
            search::save_search,
            search::delete_saved_search,
            sending::get_draft,
            sending::save_draft,
            sending::discard_draft,
            sending::send_message,
            sending::choose_files,
            sending::attach_file,
            sending::attach_data,
            sending::discard_attachment,
            sending::send_attachment,
            sending::retry_send,
            sending::dismiss_send,
            sending::list_operations,
            sending::get_automation_status,
            sending::request_automation,
            sending::get_accessibility,
            sending::request_accessibility,
            sending::get_message_actions,
            sending::perform_message_action,
            sending::tapback_emoji,
            sending::reply_to_message,
            sending::send_mention,
            sending::edit_message,
            sending::prepare_conversation,
            sending::start_conversation,
            sending::add_member,
            source::get_source_status,
            telemetry::log_client_error,
        ])
        .events(tauri_specta::collect_events![
            AssistantChanged,
            AssistantDelta,
            AssistantModelChanged,
            SettingsChanged,
            ThumbnailReady,
            UpdateAvailable,
            MenuCommandSelected,
            MessageStoreReady,
            MessageStoreChanged,
            MessageStoreCoverageChanged,
            MessageStoreReset,
            SearchRebuildProgress,
            SendingOperationChanged,
            SourceStatusChanged
        ])
        .typ::<CommandError>()
        .error_handling(ErrorHandlingMode::Throw)
        .function_casing(Casing::CamelCase)
        .dangerously_cast_bigints_to_number()
}

/// A model no test reaches: the bridge's tests send nothing.
#[cfg(test)]
struct NoModel;

#[cfg(test)]
impl sm_model_api::Backend for NoModel {
    fn post(
        &self,
        _url: &str,
        _api_key: &str,
        _body: String,
    ) -> Result<sm_model_api::Response, sm_model_api::ModelError> {
        Err(sm_model_api::ModelError::Offline)
    }
}

#[cfg(test)]
impl App {
    /// An app over a temporary home, with fake contacts and no Messages database.
    pub(crate) fn in_home(home: &std::path::Path) -> App {
        let paths = Paths::resolve_in(home, "app.test").unwrap();
        let db = Db::open(&paths).unwrap();
        let contacts = Contacts::new(sm_contacts::fake::FakeContacts::default());
        let api = ModelApi::new(NoModel);
        App::new(paths, db, home.join("Library/Messages"), contacts, api)
    }
}

/// app-shell's `crash_reports` setting. An unreadable setting reports nothing, as in recovery.
fn crash_reports_setting(app_shell: &AppShell) -> bool {
    app_shell
        .settings()
        .map(|settings| settings.crash_reports)
        .unwrap_or_else(|error| {
            tracing::error!(?error, "settings did not load");
            false
        })
}

pub fn run() {
    let context = tauri::generate_context!();
    let paths =
        Paths::resolve(&context.config().identifier).expect("resolve the app's directories");
    let messages = std::env::home_dir()
        .expect("the user has a home directory")
        .join("Library/Messages");
    let verbose = cfg!(debug_assertions);
    let log = init_logging(&paths, verbose).expect("start logging");
    tracing::info!(release = RELEASE, verbose, "started");
    let startup = match Db::open(&paths) {
        Ok(db) => Ok(App::new(
            paths,
            db,
            messages,
            Contacts::system(),
            ModelApi::system(),
        )),
        Err(error) => {
            tracing::error!(?error, "database did not open");
            Err(Recovery { paths, error })
        }
    };
    let shell_events = startup.as_ref().ok().map(|app| app.app_shell.events());
    let search_events = startup.as_ref().ok().map(|app| app.search.events());
    let source_events = startup.as_ref().ok().map(|app| app.source.events());
    let store_events = startup.as_ref().ok().map(|app| app.message_store.events());
    let sending_events = startup.as_ref().ok().map(|app| app.sending.events());
    let thumbnail_events = startup.as_ref().ok().map(|app| app.conversations.events());
    let assistant_events = startup.as_ref().ok().map(|app| app.assistant.events());
    if let Ok(app) = &startup {
        app.start_workers();
    }
    let ready = startup.is_ok();

    let bindings = bindings();
    #[cfg(debug_assertions)]
    bindings
        .export(specta_typescript::Typescript::default(), BINDINGS)
        .expect("export bindings.ts");

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(telemetry::trace_commands(bindings.invoke_handler()))
        .setup(move |app| {
            bindings.mount_events(app);
            if ready {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-app-shell-updates".into())
                    .spawn(move || app_shell::watch_for_updates(&handle))?;
            }
            if let Some(events) = assistant_events {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-assistant-events".into())
                    .spawn(move || {
                        for event in events {
                            let _ = match event {
                                AssistantEvent::Changed => {
                                    tracing::debug!("assistant changed");
                                    AssistantChanged.emit(&handle)
                                }
                                // The answer being written is content: never logged.
                                AssistantEvent::Delta { text } => {
                                    AssistantDelta(text).emit(&handle)
                                }
                                AssistantEvent::ModelChanged => {
                                    tracing::debug!("assistant model changed");
                                    AssistantModelChanged.emit(&handle)
                                }
                            };
                        }
                    })?;
            }
            if let Some(events) = shell_events {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-app-shell-events".into())
                    .spawn(move || {
                        for ShellEvent::SettingsChanged { key } in events {
                            tracing::debug!(?key, "settings changed");
                            let _ = SettingsChanged { key }.emit(&handle);
                        }
                    })?;
            }
            if let Some(events) = search_events {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-search-events".into())
                    .spawn(move || {
                        for SearchEvent::RebuildProgress { kind, done, total } in events {
                            tracing::debug!(?kind, done, total, "search rebuild progress");
                            let _ = SearchRebuildProgress { kind, done, total }.emit(&handle);
                        }
                    })?;
            }
            if let Some(events) = source_events {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-source-events".into())
                    .spawn(move || {
                        for event in events {
                            if let SourceEvent::StatusChanged(status) = event {
                                tracing::info!(?status, "source status changed");
                                let _ = SourceStatusChanged(status).emit(&handle);
                            }
                        }
                    })?;
            }
            if let Some(events) = store_events {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-message-store-events".into())
                    .spawn(move || {
                        for event in events {
                            tracing::debug!(?event, "message store event");
                            let _ = match event {
                                StoreEvent::Ready => MessageStoreReady.emit(&handle),
                                StoreEvent::Changed { conversations } => {
                                    MessageStoreChanged { conversations }.emit(&handle)
                                }
                                StoreEvent::CoverageChanged => {
                                    MessageStoreCoverageChanged.emit(&handle)
                                }
                                StoreEvent::Reset => MessageStoreReset.emit(&handle),
                            };
                        }
                    })?;
            }
            if let Some(events) = sending_events {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-sending-events".into())
                    .spawn(move || {
                        for event in events {
                            let SendingEvent::OperationChanged {
                                id,
                                conversation,
                                state,
                            } = event;
                            tracing::debug!(?state, "sending operation changed");
                            let _ = SendingOperationChanged {
                                id,
                                conversation,
                                state,
                            }
                            .emit(&handle);
                        }
                    })?;
            }
            if let Some(events) = thumbnail_events {
                let handle = app.handle().clone();
                thread::Builder::new()
                    .name("sm-conversations-events".into())
                    .spawn(move || {
                        for ConversationsEvent::ThumbnailReady { attachment, size } in events {
                            let _ = ThumbnailReady { attachment, size }.emit(&handle);
                        }
                    })?;
            }
            Ok(())
        })
        .on_menu_event(|handle, event| {
            let _ = MenuCommandSelected(event.id().0.clone()).emit(handle);
        })
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                let _ = window.hide();
            }
            // In the turn of the main thread that tells the webview of the drop, so before any
            // command of the webview's can ask for one of its files.
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                if let Some(app) = window.try_state::<App>() {
                    app.sending.offered(paths);
                }
            }
            _ => {}
        });
    let builder = match startup {
        Ok(app) => builder.manage(app),
        Err(recovery) => builder.manage(recovery),
    };

    let mut log = Some(log);
    builder
        .build(context)
        .expect("build the Tauri app")
        .run(move |handle, event| match event {
            RunEvent::Reopen {
                has_visible_windows: false,
                ..
            } => {
                if let Some(window) = handle.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            RunEvent::Exit => {
                if let Some(app) = handle.try_state::<App>() {
                    app.shut_down();
                }
                tracing::info!("stopped");
                // Flushes buffered log lines.
                drop(log.take());
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use std::fs;

    use sm_app_shell::SettingUpdate;

    use super::*;

    #[test]
    fn startup_reads_the_crash_reports_setting() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        let db = Db::open(&paths).unwrap();
        let app_shell = AppShell::new(db.clone());
        assert!(crash_reports_setting(&app_shell));
        app_shell.set(SettingUpdate::CrashReports(false)).unwrap();
        assert!(!crash_reports_setting(&app_shell));
        app_shell.set(SettingUpdate::CrashReports(true)).unwrap();
        db.close().unwrap();
        assert!(!crash_reports_setting(&app_shell), "unreadable means off");
    }

    /// Tauri's `$APPDATA` on macOS is `~/Library/Application Support/<identifier>`, which is
    /// `Paths::data_dir`, and its `$TEMP` is `std::env::temp_dir()`, so the webview can load
    /// exactly the thumbnails and the files staged for sending.
    #[test]
    fn the_asset_scope_is_the_thumbnails_and_the_staged_files() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let identifier = config["identifier"].as_str().unwrap();
        assert_eq!(
            config["app"]["security"]["assetProtocol"]["scope"],
            serde_json::json!([
                "$APPDATA/thumbnails/**",
                format!("$TEMP/{identifier}/outgoing/**")
            ])
        );
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), identifier).unwrap();
        let app_data = home
            .path()
            .join("Library/Application Support")
            .join(identifier);
        assert_eq!(paths.thumbnails, app_data.join("thumbnails"));
        let staged = std::env::temp_dir().join(identifier).join("outgoing");
        assert!(paths.outgoing.starts_with(staged));
    }

    /// Regenerate with `SM_UPDATE_BINDINGS=1 cargo test -p sm-app` or by running a debug build.
    #[test]
    fn committed_bindings_match_the_commands() {
        let dir = tempfile::tempdir().unwrap();
        let generated = dir.path().join("bindings.ts");
        bindings()
            .export(specta_typescript::Typescript::default(), &generated)
            .unwrap();
        let generated = fs::read_to_string(generated).unwrap();
        if std::env::var_os("SM_UPDATE_BINDINGS").is_some() {
            fs::write(BINDINGS, &generated).unwrap();
        }
        assert!(
            generated == fs::read_to_string(BINDINGS).unwrap_or_default(),
            "client/src/bindings.ts is stale"
        );
    }
}
