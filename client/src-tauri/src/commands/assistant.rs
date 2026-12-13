use serde::Serialize;
use sm_assistant::{Chat, ModelSettings};
use tauri::State;

use crate::{App, CommandError};

#[tauri::command]
#[specta::specta]
pub async fn get_chat(app: State<'_, App>, before: Option<i64>) -> Result<Chat, CommandError> {
    Ok(app.assistant.chat(before, 100)?)
}

#[tauri::command]
#[specta::specta]
pub async fn ask_assistant(app: State<'_, App>, text: String) -> Result<(), CommandError> {
    Ok(app.assistant.ask(text)?)
}

#[tauri::command]
#[specta::specta]
pub async fn retry_assistant(app: State<'_, App>) -> Result<(), CommandError> {
    Ok(app.assistant.retry()?)
}

#[tauri::command]
#[specta::specta]
pub async fn stop_assistant(app: State<'_, App>) -> Result<(), CommandError> {
    app.assistant.stop();
    Ok(())
}

/// The reader's model; `null` until one is chosen.
#[tauri::command]
#[specta::specta]
pub async fn get_model(app: State<'_, App>) -> Result<Option<ModelSettings>, CommandError> {
    Ok(app.assistant.model()?)
}

/// Chooses the model; `api_key` replaces the stored key when given, and keeps it when `null`.
/// A model needs a key: the first time, it is not `null`.
#[tauri::command]
#[specta::specta]
pub async fn set_model(
    app: State<'_, App>,
    base_url: String,
    model: String,
    api_key: Option<String>,
) -> Result<(), CommandError> {
    Ok(app
        .assistant
        .set_model(&base_url, &model, api_key.as_deref())?)
}

/// `assistant-changed`: an item was stored, or a run started, ended, or was
/// stopped.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct AssistantChanged;

/// `assistant-delta`: the text of the step in progress, so far. Never logged.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct AssistantDelta(pub String);

/// `assistant-model-changed`: the reader chose another model, or its key changed.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct AssistantModelChanged;
