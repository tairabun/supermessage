use std::{fmt::Debug, panic::Location};

use serde::Serialize;
use sm_app_shell::ShellError;
use sm_assistant::AssistantError;
use sm_infra::InfraError;

#[derive(Debug, Serialize, specta::Type)]
pub struct CommandError {
    /// `"<domain>.<variant>"`
    pub code: String,
    pub retryable: bool,
}

impl CommandError {
    /// Every failed command is built here, so each is logged once, with where its command gave
    /// up. `error` is the domain's own error, whose `Debug` form holds codes only.
    #[track_caller]
    pub(crate) fn new(code: &str, retryable: bool, error: &dyn Debug) -> CommandError {
        tracing::warn!(code, retryable, ?error, at = %Location::caller(), "command failed");
        CommandError {
            code: code.into(),
            retryable,
        }
    }
}

impl From<InfraError> for CommandError {
    #[track_caller]
    fn from(error: InfraError) -> Self {
        Self::from(&error)
    }
}

impl From<&InfraError> for CommandError {
    #[track_caller]
    fn from(error: &InfraError) -> Self {
        let code = match error {
            InfraError::Io(_) => "infra.io",
            InfraError::Sqlite(_) => "infra.sqlite",
            InfraError::NewerSchema { .. } => "infra.newer_schema",
            InfraError::Closed => "infra.closed",
        };
        CommandError::new(code, false, error)
    }
}

impl From<AssistantError> for CommandError {
    #[track_caller]
    fn from(error: AssistantError) -> Self {
        CommandError::new(error.code(), error.retryable(), &error)
    }
}

impl From<ShellError> for CommandError {
    #[track_caller]
    fn from(error: ShellError) -> Self {
        let (code, retryable) = match error {
            ShellError::InvalidShortcut { .. } => ("app_shell.invalid_shortcut", false),
            ShellError::InvalidEmoji => ("app_shell.invalid_emoji", false),
            ShellError::Update => ("app_shell.update", true),
            ShellError::UpdateBusy => ("app_shell.update_busy", true),
            ShellError::Io => ("app_shell.io", false),
            ShellError::Db(_) => ("app_shell.db", false),
        };
        CommandError::new(code, retryable, &error)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn a_failed_command_is_logged_once_with_where_it_gave_up() {
        let log = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log.reopen().unwrap())
            .finish();
        let failed: Result<(), InfraError> = Err(InfraError::Closed);
        let line = line!() + 1;
        let command = || -> Result<(), CommandError> { Ok(failed?) };
        let error = tracing::subscriber::with_default(subscriber, command).unwrap_err();
        assert_eq!(error.code, "infra.closed");
        let log = fs::read_to_string(log.path()).unwrap();
        assert_eq!(log.matches("command failed").count(), 1, "{log}");
        let at = format!("at={}:{line}:", file!());
        assert!(log.contains("error=Closed") && log.contains(&at), "{log}");
    }
}
