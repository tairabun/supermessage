//! What the bridge adds to the log beyond its own `tracing` lines: every command the webview
//! calls, and the webview's own uncaught errors. `CommandError::new` logs every failed command.
use tauri::{Runtime, ipc::Invoke};

use crate::CommandError;

/// `invoke`, logging each command's name before it runs.
pub fn trace_commands<R: Runtime>(
    invoke: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    move |call| {
        tracing::debug!(command = call.message.command(), "command");
        invoke(call)
    }
}

/// Writes an uncaught client error to the log. `name` is its type, or a rejected command's code,
/// and `stack` the app's own frames, as `client/src/app/telemetry.ts` scrubs them.
#[tauri::command]
#[specta::specta]
pub async fn log_client_error(name: String, stack: Vec<String>) -> Result<(), CommandError> {
    tracing::error!(name, ?stack, "client error");
    Ok(())
}
