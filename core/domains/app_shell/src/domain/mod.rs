//! Pure rules: defaults, validation, and the shortcut grammar.

use crate::{SendShortcut, SettingKey, SettingUpdate, Settings, ShellError};

/// Allowed modifiers, in the only order a shortcut may list them, so equal shortcuts are equal strings.
const MODIFIERS: [&str; 4] = ["mod", "shift", "alt", "ctrl"];
const NAMED_KEYS: [&str; 8] = [
    "enter", "escape", "up", "down", "left", "right", "space", "tab",
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            send_shortcut: SendShortcut::default(),
            keyboard_overrides: Default::default(),
            favorite_emoji: Default::default(),
            open_at_login: false,
            crash_reports: true,
            onboarding_completed: false,
        }
    }
}

pub fn key(update: &SettingUpdate) -> SettingKey {
    match update {
        SettingUpdate::SendShortcut(_) => SettingKey::SendShortcut,
        SettingUpdate::KeyboardOverrides(_) => SettingKey::KeyboardOverrides,
        SettingUpdate::FavoriteEmoji(_) => SettingKey::FavoriteEmoji,
        SettingUpdate::OpenAtLogin(_) => SettingKey::OpenAtLogin,
        SettingUpdate::CrashReports(_) => SettingKey::CrashReports,
        SettingUpdate::OnboardingCompleted(_) => SettingKey::OnboardingCompleted,
    }
}

/// The longest favorite emoji, in bytes: more than any emoji sequence takes.
const MAX_EMOJI_BYTES: usize = 64;

/// Rejects the first keyboard override, in command order, whose shortcut breaks the grammar, and any
/// favorite emoji that cannot be one.
pub fn validate(update: &SettingUpdate) -> Result<(), ShellError> {
    match update {
        SettingUpdate::KeyboardOverrides(overrides) => {
            match overrides
                .iter()
                .find(|(_, shortcut)| !is_shortcut(shortcut))
            {
                Some((command, _)) => Err(ShellError::InvalidShortcut {
                    command: command.clone(),
                }),
                None => Ok(()),
            }
        }
        SettingUpdate::FavoriteEmoji(slots)
            if slots.iter().flatten().any(|emoji| !is_emoji(emoji)) =>
        {
            Err(ShellError::InvalidEmoji)
        }
        _ => Ok(()),
    }
}

/// Non-empty, no longer than [`MAX_EMOJI_BYTES`], and without whitespace or control characters.
fn is_emoji(emoji: &str) -> bool {
    !emoji.is_empty()
        && emoji.len() <= MAX_EMOJI_BYTES
        && !emoji.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// Distinct modifiers in [`MODIFIERS`] order joined with `+`, then one key.
fn is_shortcut(shortcut: &str) -> bool {
    let mut parts: Vec<&str> = shortcut.split('+').collect();
    let key = parts.pop().unwrap_or_default();
    let mut allowed = MODIFIERS.iter();
    let is_key = matches!(
        key.as_bytes(),
        [b'a'..=b'z' | b'0'..=b'9' | b',' | b'[' | b']' | b'/']
    ) || NAMED_KEYS.contains(&key);
    is_key && parts.iter().all(|modifier| allowed.any(|m| m == modifier))
}

/// The IANA name of the zone a `/etc/localtime` link points at: what follows its `zoneinfo/`
/// ("/var/db/timezone/zoneinfo/America/New_York" is "America/New_York"). Only letters, digits,
/// `_`, `-`, and `+` make up each part, so no link names a path outside the zone database.
pub fn time_zone_name(link: &std::path::Path) -> Option<String> {
    let (_, name) = link.to_str()?.split_once("zoneinfo/")?;
    let part = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+'))
    };
    name.split('/').all(part).then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_zone_is_named_by_what_its_link_points_at_in_the_zone_database() {
        let name = |link: &str| time_zone_name(std::path::Path::new(link));
        assert_eq!(
            name("/var/db/timezone/zoneinfo/America/New_York").as_deref(),
            Some("America/New_York")
        );
        assert_eq!(
            name("/usr/share/zoneinfo/America/Los_Angeles").as_deref(),
            Some("America/Los_Angeles")
        );
        assert_eq!(name("/usr/share/zoneinfo/UTC").as_deref(), Some("UTC"));
        assert_eq!(
            name("/usr/share/zoneinfo/Etc/GMT+5").as_deref(),
            Some("Etc/GMT+5")
        );
        for none in [
            "/etc/localtime.bak",
            "/usr/share/zoneinfo/",
            "/usr/share/zoneinfo/America/",
            "/usr/share/zoneinfo/../../etc/passwd",
            "/usr/share/zoneinfo/America/New York",
        ] {
            assert_eq!(name(none), None, "{none}");
        }
    }

    #[test]
    fn the_shortcut_grammar() {
        for valid in [
            "k",
            ",",
            "[",
            "]",
            "/",
            "0",
            "escape",
            "space",
            "mod+,",
            "mod+shift+f",
            "mod+ctrl+s",
            "mod+shift+alt+ctrl+enter",
            "shift+up",
            "shift+ctrl+tab",
        ] {
            assert!(is_shortcut(valid), "{valid}");
        }
        for invalid in [
            "",
            "+",
            "mod",
            "mod+",
            "+k",
            "mod++",
            "K",
            "mod+delete",
            "f1",
            "cmd+k",
            "ctrl+mod+s",
            "shift+shift+k",
            "mod +k",
            "mod+k+shift",
        ] {
            assert!(!is_shortcut(invalid), "{invalid}");
        }
    }
}
