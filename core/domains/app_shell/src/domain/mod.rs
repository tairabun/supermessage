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

#[cfg(test)]
mod tests {
    use super::*;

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
