use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, ErrorKind, Write as _},
    path::{Path, PathBuf},
    process::Command,
    sync::PoisonError,
    thread,
    time::{Duration, SystemTime},
};

use serde::Serialize;
use sm_app_shell::{
    DiagnosticsFile, MenuCommand, SettingKey, SettingUpdate, Settings, ShellError, StartupState,
    SystemSettingsPane, UpdateInfo,
};
use sm_infra::{Db, InfraError, Paths};
use sm_message_store::{ContactsAccess, HistoryProgress};
use sm_sending::{AutomationStatus, SendingError};
use sm_source::SourceStatus;
use tauri::{
    AppHandle, Manager, State, Wry,
    menu::{IsMenuItem, Menu, MenuItem, Submenu},
};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_opener::OpenerExt as _;
use tauri_plugin_updater::{Update, UpdaterExt as _};
use tauri_specta::Event as _;
use zip::{ZipWriter, write::SimpleFileOptions};

use crate::{App, CommandError, Recovery};

/// How long `install_update` waits for a send being submitted.
const UPDATE_PAUSE: Duration = Duration::from_secs(60);
const UPDATE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Log files written within this window go into diagnostics.
const LOG_WINDOW: Duration = Duration::from_secs(3 * 24 * 60 * 60);

#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
#[tauri_specta(event_name = "settings-changed")]
pub struct SettingsChanged {
    pub key: SettingKey,
}

/// `update-available`: a check found a newer signed version; once per version.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct UpdateAvailable(pub UpdateInfo);

/// `menu-command-selected`: the user chose a command's item in the menu bar; carries its id.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct MenuCommandSelected(pub String);

#[tauri::command]
#[specta::specta]
pub async fn get_startup_state(handle: AppHandle) -> Result<StartupState, CommandError> {
    // Not `State<App>`: `App` is not managed in recovery.
    startup_state(handle.try_state::<Recovery>().as_deref())
}

/// Any open failure other than `NewerSchema` has no recovery screen, so it surfaces as its infra code.
fn startup_state(recovery: Option<&Recovery>) -> Result<StartupState, CommandError> {
    match recovery.map(|recovery| &recovery.error) {
        None => Ok(StartupState::Ready),
        Some(&InfraError::NewerSchema { found, known }) => {
            Ok(StartupState::NewerSchema { found, known })
        }
        Some(error) => Err(error.into()),
    }
}

#[tauri::command]
#[specta::specta]
pub async fn restore_recovery_copy(
    recovery: State<'_, Recovery>,
    handle: AppHandle,
) -> Result<(), CommandError> {
    // `State<Recovery>` exists only when no `Db` is open, so this never replaces an open database.
    Db::restore_recovery_copy(&recovery.paths).map_err(ShellError::from)?;
    handle.restart()
}

#[tauri::command]
#[specta::specta]
pub async fn get_settings(app: State<'_, App>) -> Result<Settings, CommandError> {
    Ok(app.app_shell.settings()?)
}

/// The Mac's time zone as it is now. The webview's own stays the one the app started in, so the
/// client formats every time in this one instead.
#[tauri::command]
#[specta::specta]
pub async fn get_time_zone() -> Result<Option<String>, CommandError> {
    Ok(sm_app_shell::system_time_zone())
}

#[tauri::command]
#[specta::specta]
pub async fn set_setting(
    app: State<'_, App>,
    handle: AppHandle,
    update: SettingUpdate,
) -> Result<Settings, CommandError> {
    Ok(apply_setting(&app, update, |enabled| {
        let autostart = handle.autolaunch();
        if enabled {
            autostart.enable()
        } else {
            autostart.disable()
        }
        .map_err(|_| ShellError::Io)
    })?)
}

/// `set`, then the setting's side effect before returning. Calls are serialized across the write
/// and its effect, so concurrent calls apply their effects in commit order.
fn apply_setting(
    app: &App,
    update: SettingUpdate,
    open_at_login: impl FnOnce(bool) -> Result<(), ShellError>,
) -> Result<Settings, ShellError> {
    let _in_order = app
        .settings_writes
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let settings = app.app_shell.set(update.clone())?;
    match update {
        SettingUpdate::OpenAtLogin(enabled) => open_at_login(enabled)?,
        SettingUpdate::CrashReports(enabled) => app.crash_reports.set_enabled(enabled),
        _ => {}
    }
    Ok(settings)
}

#[tauri::command]
#[specta::specta]
pub async fn open_system_settings(
    handle: AppHandle,
    pane: SystemSettingsPane,
) -> Result<(), CommandError> {
    let privacy = match pane {
        SystemSettingsPane::FullDiskAccess => "Privacy_AllFiles",
        SystemSettingsPane::Contacts => "Privacy_Contacts",
        SystemSettingsPane::Automation => "Privacy_Automation",
        SystemSettingsPane::Accessibility => "Privacy_Accessibility",
    };
    let url = format!("x-apple.systempreferences:com.apple.preference.security?{privacy}");
    handle
        .opener()
        .open_url(url, None::<&str>)
        .map_err(|_| ShellError::Io)?;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn check_for_update(handle: AppHandle) -> Result<Option<UpdateInfo>, CommandError> {
    Ok(check(&handle).await?.as_ref().map(info))
}

/// Downloads and verifies, pauses sends, stops every worker, closes the database, installs, and
/// relaunches. Once the database is closed nothing works, so a failed install still relaunches
/// (on the current version).
#[tauri::command]
#[specta::specta]
pub async fn install_update(app: State<'_, App>, handle: AppHandle) -> Result<(), CommandError> {
    let update = check(&handle).await?.ok_or(ShellError::Update)?;
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|_| ShellError::Update)?;
    // Held until the process exits, so no submission starts before the relaunch.
    let _paused = install_paused(
        app.sending.pause_submissions(UPDATE_PAUSE),
        || app.shut_down(),
        || {
            if update.install(&bytes).is_err() {
                tracing::error!(code = "app_shell.update", "update did not install");
            }
        },
    )?;
    handle.restart()
}

/// Called only after the Settings confirmation. Once the database is closed nothing works, so a
/// failed deletion still restarts; the files that remain are deleted by the next attempt.
#[tauri::command]
#[specta::specta]
pub async fn delete_local_data(app: State<'_, App>, handle: AppHandle) -> Result<(), CommandError> {
    // The model's URL is in the database; its key, in the Keychain, goes with it.
    app.assistant.forget_api_key();
    app.shut_down();
    if let Err(error) = delete_local_files(&app.paths) {
        tracing::error!(kind = ?error.kind(), "local data was not fully deleted");
    }
    handle.restart()
}

#[tauri::command]
#[specta::specta]
pub async fn preview_diagnostics(
    app: State<'_, App>,
) -> Result<Vec<DiagnosticsFile>, CommandError> {
    Ok(diagnostics(&app)?)
}

#[tauri::command]
#[specta::specta]
pub async fn save_diagnostics(
    app: State<'_, App>,
    destination: PathBuf,
) -> Result<(), CommandError> {
    let destination = allowed_destination(&destination, &[&app.messages, &app.paths.data_dir])?;
    Ok(write_zip(&diagnostics(&app)?, &destination).map_err(|_| ShellError::Io)?)
}

/// `destination` with its directory and any symlink resolved, or `Io` when it resolves inside one
/// of `forbidden` (or cannot be resolved). Opens nothing, so a refused file is never truncated.
fn allowed_destination(destination: &Path, forbidden: &[&Path]) -> Result<PathBuf, ShellError> {
    let io = |_| ShellError::Io;
    let name = destination.file_name().ok_or(ShellError::Io)?;
    let parent = destination.parent().ok_or(ShellError::Io)?;
    let resolved = parent.canonicalize().map_err(io)?.join(name);
    // An existing file or symlink resolves to its target; a dangling symlink fails here.
    let resolved = match resolved.symlink_metadata() {
        Ok(_) => resolved.canonicalize().map_err(io)?,
        Err(error) if error.kind() == ErrorKind::NotFound => resolved,
        Err(error) => return Err(io(error)),
    };
    let inside = |dir: &&Path| {
        dir.canonicalize()
            .is_ok_and(|dir| resolved.starts_with(dir))
    };
    match forbidden.iter().any(inside) {
        true => Err(ShellError::Io),
        false => Ok(resolved),
    }
}

/// Replaces the menu bar with the default menus plus a Commands menu of `commands`.
#[tauri::command]
#[specta::specta]
pub async fn set_menu(handle: AppHandle, commands: Vec<MenuCommand>) -> Result<(), CommandError> {
    let io = |_| ShellError::Io;
    let menu = Menu::default(&handle).map_err(io)?;
    let items = commands
        .iter()
        // No key equivalents: the page's keydown dispatch is the only keyboard path, so a press
        // never runs a command twice.
        .map(|command| MenuItem::with_id(&handle, &command.id, &command.title, true, None::<&str>))
        .collect::<Result<Vec<_>, _>>()
        .map_err(io)?;
    let items: Vec<&dyn IsMenuItem<Wry>> = items.iter().map(|item| item as _).collect();
    let submenu = Submenu::with_items(&handle, "Commands", true, &items).map_err(io)?;
    // Before the Window and Help menus, where macOS places an app's own menus.
    let position = menu.items().map_err(io)?.len().saturating_sub(2);
    menu.insert(&submenu, position).map_err(io)?;
    handle.set_menu(menu).map_err(io)?;
    Ok(())
}

async fn check(handle: &AppHandle) -> Result<Option<Update>, ShellError> {
    let updater = handle.updater().map_err(|_| ShellError::Update)?;
    updater.check().await.map_err(|_| ShellError::Update)
}

fn info(update: &Update) -> UpdateInfo {
    UpdateInfo {
        version: update.version.clone(),
        notes: update.body.clone(),
    }
}

/// Checks at launch and then every 24 h, emitting `update-available` once per new version.
pub fn watch_for_updates(handle: &AppHandle) {
    let mut announced = None;
    loop {
        match tauri::async_runtime::block_on(check(handle)) {
            Ok(update) => {
                if let Some(info) = newly_available(&mut announced, update.as_ref().map(info)) {
                    let _ = UpdateAvailable(info).emit(handle);
                }
            }
            Err(error) => tracing::warn!(?error, "update check failed"),
        }
        thread::sleep(UPDATE_INTERVAL);
    }
}

/// `found`, unless its version was announced before.
fn newly_available(
    announced: &mut Option<String>,
    found: Option<UpdateInfo>,
) -> Option<UpdateInfo> {
    let found = found.filter(|info| announced.as_ref() != Some(&info.version))?;
    *announced = Some(found.version.clone());
    Some(found)
}

/// After a verified download: keeps sends paused (`paused` is `pause_submissions`' result), then
/// shuts down and installs. A send still being submitted fails with `UpdateBusy` before either.
fn install_paused<G>(
    paused: Result<G, SendingError>,
    shut_down: impl FnOnce(),
    install: impl FnOnce(),
) -> Result<G, ShellError> {
    let paused = paused.map_err(|_| ShellError::UpdateBusy)?;
    shut_down();
    install();
    Ok(paused)
}

/// Removes the database with its `-wal` and `-shm` files, the recovery copy, and the thumbnails
/// directory; anything already absent is skipped. Nothing else under the home directory is touched.
fn delete_local_files(paths: &Paths) -> io::Result<()> {
    let sidecar = |suffix| {
        let mut path = OsString::from(&paths.db);
        path.push(suffix);
        PathBuf::from(path)
    };
    let absent_is_fine = |result: io::Result<()>| match result {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        result => result,
    };
    for file in [
        &paths.db,
        &sidecar("-wal"),
        &sidecar("-shm"),
        &paths.recovery_copy,
    ] {
        absent_is_fine(fs::remove_file(file))?;
    }
    absent_is_fine(fs::remove_dir_all(&paths.thumbnails))
}

/// `status.json`: status codes and counts only.
#[derive(Serialize)]
struct Status {
    source: SourceStatus,
    automation: AutomationStatus,
    contacts: ContactsAccess,
    /// `None` when coverage could not be read.
    coverage: Option<CoverageCounts>,
}

#[derive(Serialize)]
struct CoverageCounts {
    messages: u64,
    history: HistoryProgress,
    decode_failures: u64,
    attachments_unavailable: u64,
}

fn diagnostics(app: &App) -> Result<Vec<DiagnosticsFile>, ShellError> {
    let coverage = app
        .message_store
        .coverage()
        .ok()
        .map(|coverage| CoverageCounts {
            messages: coverage.messages,
            history: coverage.history,
            decode_failures: coverage.decode_failures,
            attachments_unavailable: coverage.attachments_unavailable,
        });
    let status = Status {
        source: app.source.status(),
        automation: app.sending.automation_status(),
        contacts: app.message_store.contacts_access(),
        coverage,
    };
    diagnostics_files(&app.paths.logs, versions(), &status)
}

/// The app version, macOS version, and Mac model.
fn versions() -> String {
    let sysctl = |name| {
        Command::new("/usr/sbin/sysctl")
            .args(["-n", name])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
            .unwrap_or_else(|| "unknown".into())
    };
    format!(
        "app: {}\nmacOS: {}\nmodel: {}\n",
        env!("CARGO_PKG_VERSION"),
        sysctl("kern.osproductversion"),
        sysctl("hw.model")
    )
}

/// `versions.txt`, `status.json`, then the log files written in the last three days, oldest first.
fn diagnostics_files(
    logs: &Path,
    versions: String,
    status: &Status,
) -> Result<Vec<DiagnosticsFile>, ShellError> {
    let io = |_| ShellError::Io;
    let since = SystemTime::now() - LOG_WINDOW;
    let mut names = Vec::new();
    for entry in fs::read_dir(logs).map_err(io)? {
        let entry = entry.map_err(io)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let modified = entry.metadata().and_then(|metadata| metadata.modified());
        if name.starts_with("supermessage.")
            && name.ends_with(".log")
            && modified.map_err(io)? >= since
        {
            names.push(name);
        }
    }
    names.sort();
    let mut files = vec![
        DiagnosticsFile {
            name: "versions.txt".into(),
            content: versions,
        },
        DiagnosticsFile {
            name: "status.json".into(),
            content: serde_json::to_string_pretty(status).expect("status serializes"),
        },
    ];
    for name in names {
        let content = fs::read(logs.join(&name)).map_err(io)?;
        files.push(DiagnosticsFile {
            name,
            content: String::from_utf8_lossy(&content).into_owned(),
        });
    }
    Ok(files)
}

fn write_zip(files: &[DiagnosticsFile], destination: &Path) -> zip::result::ZipResult<()> {
    let mut zip = ZipWriter::new(File::create(destination)?);
    for file in files {
        zip.start_file(&file.name, SimpleFileOptions::default())?;
        zip.write_all(file.content.as_bytes())?;
    }
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, sync::Arc};

    use super::*;

    #[test]
    fn startup_state_reports_both_states() {
        assert_eq!(startup_state(None).unwrap(), StartupState::Ready);
        let home = tempfile::tempdir().unwrap();
        let recovery = |error| Recovery {
            paths: Paths::resolve_in(home.path(), "app.test").unwrap(),
            error,
        };
        let newer = recovery(InfraError::NewerSchema { found: 9, known: 5 });
        assert_eq!(
            startup_state(Some(&newer)).unwrap(),
            StartupState::NewerSchema { found: 9, known: 5 }
        );
        let closed = recovery(InfraError::Closed);
        assert_eq!(
            startup_state(Some(&closed)).unwrap_err().code,
            "infra.closed"
        );
    }

    #[test]
    fn opting_out_of_crash_reports_stops_the_scrubber_before_returning() {
        let home = tempfile::tempdir().unwrap();
        let app = App::in_home(home.path());
        assert!(app.crash_reports.is_enabled());
        apply_setting(&app, SettingUpdate::CrashReports(false), |_| unreachable!()).unwrap();
        assert!(!app.crash_reports.is_enabled());
    }

    #[test]
    fn concurrent_settings_apply_their_effects_in_commit_order() {
        let home = tempfile::tempdir().unwrap();
        let app = Arc::new(App::in_home(home.path()));
        let writers: Vec<_> = (0..16)
            .map(|i| {
                let app = app.clone();
                thread::spawn(move || {
                    apply_setting(&app, SettingUpdate::CrashReports(i % 2 == 0), |_| Ok(()))
                        .unwrap();
                })
            })
            .collect();
        writers
            .into_iter()
            .for_each(|writer| writer.join().unwrap());
        let stored = app.app_shell.settings().unwrap().crash_reports;
        assert_eq!(app.crash_reports.is_enabled(), stored);
    }

    #[test]
    fn a_failed_launch_agent_change_is_io_after_the_setting_is_saved() {
        let home = tempfile::tempdir().unwrap();
        let app = App::in_home(home.path());
        let result = apply_setting(&app, SettingUpdate::OpenAtLogin(true), |_| {
            Err(ShellError::Io)
        });
        assert!(matches!(result, Err(ShellError::Io)));
        assert!(app.app_shell.settings().unwrap().open_at_login);
    }

    /// Every file and directory under `root`, relative to it.
    fn tree(root: &Path) -> BTreeSet<PathBuf> {
        let mut found = BTreeSet::new();
        let mut pending = vec![root.to_owned()];
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path.clone());
                }
                found.insert(path.strip_prefix(root).unwrap().to_owned());
            }
        }
        found
    }

    #[test]
    fn deleting_local_data_removes_exactly_the_database_its_copies_and_thumbnails() {
        let home = tempfile::tempdir().unwrap();
        let messages = home.path().join("Library/Messages");
        fs::create_dir_all(&messages).unwrap();
        fs::write(messages.join("chat.db"), "apple's").unwrap();
        let app = App::in_home(home.path());
        app.start_workers();
        let paths = app.paths.clone();
        fs::write(paths.thumbnails.join("1.jpg"), "thumbnail").unwrap();
        fs::write(paths.logs.join("supermessage.2026-11-18.log"), "{}").unwrap();
        app.shut_down();
        assert!(matches!(
            app.app_shell.settings(),
            Err(ShellError::Db(InfraError::Closed))
        ));
        // As a crash would leave them.
        fs::write(paths.data_dir.join("supermessage.sqlite-wal"), "").unwrap();
        fs::write(paths.data_dir.join("supermessage.sqlite-shm"), "").unwrap();
        let before = tree(home.path());

        delete_local_files(&paths).unwrap();

        let data = |name: &str| paths.data_dir.join(name);
        let removed: BTreeSet<PathBuf> = [
            data("supermessage.sqlite"),
            data("supermessage.sqlite-wal"),
            data("supermessage.sqlite-shm"),
            data("supermessage.recovery.sqlite"),
            paths.thumbnails.clone(),
            paths.thumbnails.join("1.jpg"),
        ]
        .iter()
        .map(|path| path.strip_prefix(home.path()).unwrap().to_owned())
        .collect();
        assert!(removed.is_subset(&before), "{before:?}");
        assert_eq!(tree(home.path()), &before - &removed);
        assert_eq!(
            fs::read_to_string(messages.join("chat.db")).unwrap(),
            "apple's"
        );
        delete_local_files(&paths).unwrap();
    }

    #[test]
    fn concurrent_shut_downs_return_only_once_everything_is_closed() {
        let home = tempfile::tempdir().unwrap();
        let app = Arc::new(App::in_home(home.path()));
        app.start_workers();
        let callers: Vec<_> = (0..4)
            .map(|_| {
                let app = app.clone();
                thread::spawn(move || {
                    app.shut_down();
                    matches!(
                        app.app_shell.settings(),
                        Err(ShellError::Db(InfraError::Closed))
                    )
                })
            })
            .collect();
        for caller in callers {
            assert!(
                caller.join().unwrap(),
                "returned before the database closed"
            );
        }
    }

    #[test]
    fn diagnostics_are_never_saved_into_messages_or_the_app_data() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        let messages = home.path().join("Library/Messages");
        fs::create_dir_all(&messages).unwrap();
        fs::write(messages.join("chat.db"), "apple's").unwrap();
        let desktop = home.path().join("Desktop");
        fs::create_dir_all(&desktop).unwrap();
        std::os::unix::fs::symlink(messages.join("chat.db"), desktop.join("chat.zip")).unwrap();
        std::os::unix::fs::symlink(&paths.data_dir, desktop.join("data")).unwrap();
        std::os::unix::fs::symlink(desktop.join("missing"), desktop.join("dangling.zip")).unwrap();
        let forbidden: [&Path; 2] = [&messages, &paths.data_dir];
        for refused in [
            messages.join("chat.db"),
            messages.join("new.zip"),
            paths.db.clone(),
            paths.recovery_copy.clone(),
            paths.thumbnails.join("1.zip"),
            desktop.join("chat.zip"),
            desktop.join("data/supermessage.sqlite-wal"),
            desktop.join("../Library/Messages/x.zip"),
            desktop.join("dangling.zip"),
            desktop.join("no-such-dir/x.zip"),
        ] {
            assert!(
                matches!(
                    allowed_destination(&refused, &forbidden),
                    Err(ShellError::Io)
                ),
                "{refused:?}"
            );
        }
        assert_eq!(
            fs::read_to_string(messages.join("chat.db")).unwrap(),
            "apple's"
        );
        let allowed = allowed_destination(&desktop.join("diagnostics.zip"), &forbidden).unwrap();
        assert_eq!(
            allowed,
            desktop.canonicalize().unwrap().join("diagnostics.zip")
        );
    }

    #[test]
    fn a_busy_send_aborts_the_update_before_anything_stops() {
        let home = tempfile::tempdir().unwrap();
        let app = App::in_home(home.path());
        app.start_workers();
        let busy = install_paused(
            Err::<(), _>(SendingError::Busy),
            || app.shut_down(),
            || panic!("installed while a send was being submitted"),
        );
        assert!(matches!(busy, Err(ShellError::UpdateBusy)));
        assert!(
            app.app_shell.settings().is_ok(),
            "the database is still open"
        );

        let steps = std::cell::RefCell::new(Vec::new());
        install_paused(
            Ok::<_, SendingError>("guard"),
            || {
                app.shut_down();
                steps.borrow_mut().push("shut down");
            },
            || steps.borrow_mut().push("install"),
        )
        .unwrap();
        assert_eq!(steps.into_inner(), ["shut down", "install"]);
        assert!(app.app_shell.settings().is_err());
    }

    #[test]
    fn each_new_version_is_announced_once() {
        let found = |version: &str| {
            Some(UpdateInfo {
                version: version.into(),
                notes: None,
            })
        };
        let mut announced = None;
        assert_eq!(newly_available(&mut announced, None), None);
        assert_eq!(
            newly_available(&mut announced, found("1.1.0")),
            found("1.1.0")
        );
        assert_eq!(newly_available(&mut announced, found("1.1.0")), None);
        assert_eq!(newly_available(&mut announced, None), None);
        assert_eq!(
            newly_available(&mut announced, found("1.2.0")),
            found("1.2.0")
        );
    }

    #[test]
    fn diagnostics_hold_versions_status_codes_and_recent_logs_only() {
        let logs = tempfile::tempdir().unwrap();
        let log = |name: &str, age_days: u64| {
            let path = logs.path().join(name);
            fs::write(&path, format!("{name}\n")).unwrap();
            File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(SystemTime::now() - Duration::from_secs(age_days * 24 * 60 * 60))
                .unwrap();
        };
        log("supermessage.2026-11-18.log", 0);
        log("supermessage.2026-11-16.log", 2);
        log("supermessage.2026-11-14.log", 4);
        log("notes.txt", 0);
        let status = Status {
            source: SourceStatus::NeedsFullDiskAccess,
            automation: AutomationStatus::NotAsked,
            contacts: ContactsAccess::Denied,
            coverage: Some(CoverageCounts {
                messages: 12,
                history: HistoryProgress::Running {
                    done_rows: 3,
                    total_rows: 9,
                },
                decode_failures: 1,
                attachments_unavailable: 2,
            }),
        };
        let files = diagnostics_files(logs.path(), versions(), &status).unwrap();

        let names: Vec<&str> = files.iter().map(|file| file.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "versions.txt",
                "status.json",
                "supermessage.2026-11-16.log",
                "supermessage.2026-11-18.log"
            ]
        );
        let versions: Vec<&str> = files[0].content.lines().collect();
        assert!(versions[0] == concat!("app: ", env!("CARGO_PKG_VERSION")));
        assert!(versions[1].starts_with("macOS: ") && versions[2].starts_with("model: "));
        assert!(
            !files[0].content.contains("unknown"),
            "{}",
            files[0].content
        );
        let status: serde_json::Value = serde_json::from_str(&files[1].content).unwrap();
        assert_eq!(
            status,
            serde_json::json!({
                "source": "NeedsFullDiskAccess",
                "automation": "NotAsked",
                "contacts": "Denied",
                "coverage": {
                    "messages": 12,
                    "history": { "Running": { "done_rows": 3, "total_rows": 9 } },
                    "decode_failures": 1,
                    "attachments_unavailable": 2
                }
            })
        );
        assert_eq!(files[3].content, "supermessage.2026-11-18.log\n");

        let zip = logs.path().join("diagnostics.zip");
        write_zip(&files, &zip).unwrap();
        let mut archive = zip::ZipArchive::new(File::open(&zip).unwrap()).unwrap();
        let zipped: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
            .collect();
        assert_eq!(zipped, names);
        let mut stored = String::new();
        io::Read::read_to_string(&mut archive.by_name("status.json").unwrap(), &mut stored)
            .unwrap();
        assert_eq!(stored, files[1].content);
    }
}
