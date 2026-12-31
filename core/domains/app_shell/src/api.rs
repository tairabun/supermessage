use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sm_infra::{Bus, Db, InfraError};

use crate::{domain, store};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SendShortcut {
    #[default]
    Return,
    CmdReturn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Settings {
    pub send_shortcut: SendShortcut,
    /// Command id → shortcut, e.g. `"search.open"` → `"mod+shift+f"`.
    pub keyboard_overrides: BTreeMap<String, String>,
    /// The emoji of each emoji shortcut, ⌃⌘1 to ⌃⌘9 then ⌃⌘0; `None` for a slot with none.
    pub favorite_emoji: [Option<String>; 10],
    pub open_at_login: bool,
    pub crash_reports: bool,
    pub onboarding_completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SettingUpdate {
    SendShortcut(SendShortcut),
    KeyboardOverrides(BTreeMap<String, String>),
    FavoriteEmoji(Box<[Option<String>; 10]>),
    OpenAtLogin(bool),
    CrashReports(bool),
    OnboardingCompleted(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum SettingKey {
    SendShortcut,
    KeyboardOverrides,
    FavoriteEmoji,
    OpenAtLogin,
    CrashReports,
    OnboardingCompleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum StartupState {
    Ready,
    NewerSchema { found: u32, known: u32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum SystemSettingsPane {
    FullDiskAccess,
    Contacts,
    Automation,
    Accessibility,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct DiagnosticsFile {
    pub name: String,
    pub content: String,
}

/// A registered client command as the macOS menu bar shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct MenuCommand {
    pub id: String,
    /// The item's text, its effective shortcut included, e.g. `"Settings… (⌘,)"`.
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellEvent {
    SettingsChanged { key: SettingKey },
}

#[derive(Debug, thiserror::Error)]
pub enum ShellError {
    #[error("invalid shortcut")]
    InvalidShortcut { command: String },
    /// A favorite emoji that is empty, longer than any emoji, or holds a space or a control character.
    #[error("invalid emoji")]
    InvalidEmoji,
    /// The update's download or signature check failed.
    #[error("update")]
    Update,
    /// A send was still being submitted when the update's pause timed out.
    #[error("update busy")]
    UpdateBusy,
    #[error("io")]
    Io,
    #[error("db")]
    Db(#[from] InfraError),
}

pub struct AppShell {
    db: Db,
    events: Bus<ShellEvent>,
}

impl AppShell {
    pub fn new(db: Db) -> AppShell {
        AppShell {
            db,
            events: Bus::new(),
        }
    }

    /// Stored values over defaults, in one read.
    pub fn settings(&self) -> Result<Settings, ShellError> {
        Ok(self.db.read(store::load)?)
    }

    /// Validates, upserts the key's value in one transaction, then emits `SettingsChanged`.
    pub fn set(&self, update: SettingUpdate) -> Result<Settings, ShellError> {
        domain::validate(&update)?;
        let key = domain::key(&update);
        let settings = self.db.write(move |tx| {
            store::upsert(tx, &update)?;
            store::load(tx)
        })?;
        self.events.emit(ShellEvent::SettingsChanged { key });
        Ok(settings)
    }

    pub fn events(&self) -> crossbeam_channel::Receiver<ShellEvent> {
        self.events.subscribe()
    }
}

/// Where macOS links the Mac's current time zone.
const LOCALTIME: &str = "/etc/localtime";

/// The Mac's time zone as it is now, by IANA name ("America/New_York"), read again on every call:
/// the zone `/etc/localtime` links to, which macOS relinks when the time zone changes, including
/// when it sets the zone from the Mac's location. `None` when the link names no zone.
pub fn system_time_zone() -> Option<String> {
    domain::time_zone_name(&std::fs::read_link(LOCALTIME).ok()?)
}

#[cfg(test)]
mod tests {
    use std::thread;

    use sm_infra::Paths;
    use tempfile::TempDir;

    use super::*;

    fn shell() -> (TempDir, AppShell) {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        (home, AppShell::new(Db::open(&paths).unwrap()))
    }

    #[test]
    fn absent_settings_are_the_defaults() {
        let (_home, shell) = shell();
        assert_eq!(
            shell.settings().unwrap(),
            Settings {
                send_shortcut: SendShortcut::Return,
                keyboard_overrides: BTreeMap::new(),
                favorite_emoji: Default::default(),
                open_at_login: false,
                crash_reports: true,
                onboarding_completed: false,
            }
        );
    }

    #[test]
    fn every_update_round_trips_as_its_json_row() {
        let (_home, shell) = shell();
        let overrides = BTreeMap::from([("search.open".into(), "mod+shift+f".into())]);
        let mut favorite_emoji: [Option<String>; 10] = Default::default();
        favorite_emoji[0] = Some("😂".into());
        favorite_emoji[9] = Some("👍🏽".into());
        let updates = [
            (
                SettingUpdate::SendShortcut(SendShortcut::CmdReturn),
                "send_shortcut",
                r#""cmd_return""#,
            ),
            (
                SettingUpdate::KeyboardOverrides(overrides.clone()),
                "keyboard_overrides",
                r#"{"search.open":"mod+shift+f"}"#,
            ),
            (
                SettingUpdate::FavoriteEmoji(Box::new(favorite_emoji.clone())),
                "favorite_emoji",
                r#"["😂",null,null,null,null,null,null,null,null,"👍🏽"]"#,
            ),
            (SettingUpdate::OpenAtLogin(true), "open_at_login", "true"),
            (SettingUpdate::CrashReports(false), "crash_reports", "false"),
            (
                SettingUpdate::OnboardingCompleted(true),
                "onboarding_completed",
                "true",
            ),
        ];
        for (update, key, value) in updates {
            assert_eq!(shell.set(update).unwrap(), shell.settings().unwrap());
            let stored = shell.db.read(|tx| {
                Ok::<String, InfraError>(tx.query_row(
                    "SELECT value_json FROM setting WHERE key = ?1",
                    [key],
                    |row| row.get(0),
                )?)
            });
            assert_eq!(stored.unwrap(), value);
        }
        assert_eq!(
            shell.settings().unwrap(),
            Settings {
                send_shortcut: SendShortcut::CmdReturn,
                keyboard_overrides: overrides,
                favorite_emoji,
                open_at_login: true,
                crash_reports: false,
                onboarding_completed: true,
            }
        );
    }

    #[test]
    fn unknown_keys_are_skipped_and_mistyped_values_are_corrupt() {
        let (_home, shell) = shell();
        let insert = |key: &'static str, value: &'static str| {
            shell.db.write(move |tx| {
                tx.execute(
                    "INSERT INTO setting (key, value_json, updated_at) VALUES (?1, ?2, 0)",
                    (key, value),
                )
                .map_err(InfraError::from)
            })
        };
        insert("future_setting", r#"{"any":"shape"}"#).unwrap();
        assert_eq!(shell.settings().unwrap(), Settings::default());
        insert("crash_reports", r#""yes""#).unwrap();
        assert!(matches!(
            shell.settings(),
            Err(ShellError::Db(InfraError::Sqlite(
                rusqlite::ErrorCode::DatabaseCorrupt
            )))
        ));
    }

    #[test]
    fn an_invalid_shortcut_names_the_first_bad_command_and_writes_nothing() {
        let (_home, shell) = shell();
        let events = shell.events();
        for shortcut in [
            "",
            "mod+",
            "cmd+k",
            "shift+mod+k",
            "mod+mod+k",
            "mod+F",
            "mod+kk",
            "mod+delete",
        ] {
            let overrides = BTreeMap::from([
                ("b.second".to_owned(), "mod+1".to_owned()),
                ("a.first".to_owned(), shortcut.to_owned()),
                ("c.third".to_owned(), "nonsense".to_owned()),
            ]);
            let result = shell.set(SettingUpdate::KeyboardOverrides(overrides));
            assert!(
                matches!(result, Err(ShellError::InvalidShortcut { ref command }) if command == "a.first"),
                "{shortcut:?}: {result:?}"
            );
        }
        assert!(shell.settings().unwrap().keyboard_overrides.is_empty());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn an_invalid_favorite_emoji_writes_nothing() {
        let (_home, shell) = shell();
        let events = shell.events();
        for emoji in ["", "a b", "😂\n", &"😂".repeat(17)] {
            let mut favorite_emoji: [Option<String>; 10] = Default::default();
            favorite_emoji[3] = Some(emoji.to_owned());
            let result = shell.set(SettingUpdate::FavoriteEmoji(Box::new(favorite_emoji)));
            assert!(
                matches!(result, Err(ShellError::InvalidEmoji)),
                "{emoji:?}: {result:?}"
            );
        }
        assert_eq!(shell.settings().unwrap(), Settings::default());
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn settings_changed_follows_the_commit() {
        let (_home, shell) = shell();
        let events = shell.events();
        let reader = shell.db.clone();
        let observed = thread::spawn(move || {
            let event = events.recv().unwrap();
            (event, reader.read(store::load).unwrap().crash_reports)
        });
        shell.set(SettingUpdate::CrashReports(false)).unwrap();
        assert_eq!(
            observed.join().unwrap(),
            (
                ShellEvent::SettingsChanged {
                    key: SettingKey::CrashReports
                },
                false
            )
        );
    }

    #[test]
    fn a_failed_write_emits_nothing() {
        let (_home, shell) = shell();
        let events = shell.events();
        shell.db.clone().close().unwrap();
        assert!(matches!(
            shell.set(SettingUpdate::OpenAtLogin(true)),
            Err(ShellError::Db(InfraError::Closed))
        ));
        assert!(events.try_recv().is_err());
    }
}
