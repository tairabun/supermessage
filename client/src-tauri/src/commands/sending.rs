use std::path::{Path, PathBuf};

use serde::Serialize;
use sm_ids::ConversationKey;
use sm_message_store::StoreError;
use sm_sending::{AutomationStatus, Draft, Operation, OperationId, OperationState, SendingError};
use tauri::{State, Window};
use tauri_plugin_dialog::DialogExt;

use crate::{App, CommandError};

#[tauri::command]
#[specta::specta]
pub async fn get_draft(
    app: State<'_, App>,
    conversation: ConversationKey,
) -> Result<Option<Draft>, CommandError> {
    Ok(app.sending.draft(&conversation)?)
}

#[tauri::command]
#[specta::specta]
pub async fn save_draft(
    app: State<'_, App>,
    conversation: ConversationKey,
    body: String,
) -> Result<(), CommandError> {
    Ok(app.sending.save_draft(&conversation, &body)?)
}

#[tauri::command]
#[specta::specta]
pub async fn discard_draft(
    app: State<'_, App>,
    conversation: ConversationKey,
) -> Result<(), CommandError> {
    Ok(app.sending.discard_draft(&conversation)?)
}

#[tauri::command]
#[specta::specta]
pub async fn send_message(
    app: State<'_, App>,
    id: OperationId,
    conversation: ConversationKey,
    body: String,
) -> Result<(), CommandError> {
    Ok(app.sending.send(&id, &conversation, &body)?)
}

/// Shows the open panel on the window and returns the files chosen there, which `attach_file`
/// then reads. The panel is Rust's, so the webview holds no dialog permission for it and nothing
/// joins the asset protocol's scope.
#[tauri::command]
#[specta::specta]
pub async fn choose_files(
    app: State<'_, App>,
    window: Window,
) -> Result<Vec<String>, CommandError> {
    let chosen = window.dialog().file().set_parent(&window);
    let files: Vec<PathBuf> = chosen
        .blocking_pick_files()
        .into_iter()
        .flatten()
        .filter_map(|file| file.into_path().ok())
        .collect();
    app.sending.offered(&files);
    Ok(files
        .iter()
        .filter_map(|file| file.to_str().map(str::to_owned))
        .collect())
}

/// Stages a copy of the offered file `path` for the send `id`; returns the copy's path.
#[tauri::command]
#[specta::specta]
pub async fn attach_file(
    app: State<'_, App>,
    id: OperationId,
    path: String,
) -> Result<String, CommandError> {
    Ok(app.sending.attach_file(&id, Path::new(&path))?)
}

/// Appends a piece of the pasted file `name` to the one staged for the send `id`; returns its path.
#[tauri::command]
#[specta::specta]
pub async fn attach_data(
    app: State<'_, App>,
    id: OperationId,
    name: String,
    data: Vec<u8>,
) -> Result<String, CommandError> {
    Ok(app.sending.attach_data(&id, &name, &data)?)
}

#[tauri::command]
#[specta::specta]
pub async fn discard_attachment(app: State<'_, App>, id: OperationId) -> Result<(), CommandError> {
    Ok(app.sending.discard_attachment(&id)?)
}

#[tauri::command]
#[specta::specta]
pub async fn send_attachment(
    app: State<'_, App>,
    id: OperationId,
    conversation: ConversationKey,
) -> Result<(), CommandError> {
    Ok(app.sending.send_attachment(&id, &conversation)?)
}

#[tauri::command]
#[specta::specta]
pub async fn retry_send(
    app: State<'_, App>,
    id: OperationId,
    of: OperationId,
) -> Result<(), CommandError> {
    Ok(app.sending.retry(&id, &of)?)
}

#[tauri::command]
#[specta::specta]
pub async fn dismiss_send(app: State<'_, App>, id: OperationId) -> Result<(), CommandError> {
    Ok(app.sending.dismiss(&id)?)
}

#[tauri::command]
#[specta::specta]
pub async fn list_operations(
    app: State<'_, App>,
    conversation: ConversationKey,
) -> Result<Vec<Operation>, CommandError> {
    Ok(app.sending.operations(&conversation)?)
}

#[tauri::command]
#[specta::specta]
pub async fn get_automation_status(app: State<'_, App>) -> Result<AutomationStatus, CommandError> {
    Ok(app.sending.automation_status())
}

/// Blocks until the user answers the system prompt.
#[tauri::command]
#[specta::specta]
pub async fn request_automation(app: State<'_, App>) -> Result<AutomationStatus, CommandError> {
    Ok(app.sending.request_automation())
}

/// Whether Accessibility is on; never prompts.
#[tauri::command]
#[specta::specta]
pub async fn get_accessibility(app: State<'_, App>) -> Result<bool, CommandError> {
    Ok(app.sending.accessibility())
}

/// Shows the system's Accessibility prompt once while access is off; returns whether it is on.
#[tauri::command]
#[specta::specta]
pub async fn request_accessibility(app: State<'_, App>) -> Result<bool, CommandError> {
    Ok(app.sending.request_accessibility())
}

/// Blocks while Messages opens the message, up to a few seconds.
#[tauri::command]
#[specta::specta]
pub async fn get_message_actions(
    app: State<'_, App>,
    guid: String,
) -> Result<Vec<String>, CommandError> {
    Ok(app.sending.message_actions(&guid)?)
}

#[tauri::command]
#[specta::specta]
pub async fn perform_message_action(
    app: State<'_, App>,
    guid: String,
    action: String,
) -> Result<(), CommandError> {
    Ok(app.sending.perform_message_action(&guid, &action)?)
}

/// Blocks while Messages opens its emoji picker on the message, up to a few seconds.
#[tauri::command]
#[specta::specta]
pub async fn tapback_emoji(
    app: State<'_, App>,
    guid: String,
    emoji: String,
) -> Result<(), CommandError> {
    Ok(app.sending.tapback_emoji(&guid, &emoji)?)
}

/// Blocks while Messages sends the reply, up to a few seconds.
#[tauri::command]
#[specta::specta]
pub async fn reply_to_message(
    app: State<'_, App>,
    guid: String,
    body: String,
    mentions: Vec<String>,
) -> Result<(), CommandError> {
    Ok(app.sending.reply_to_message(&guid, &body, &mentions)?)
}

/// Blocks while Messages sends the message, up to a few seconds.
#[tauri::command]
#[specta::specta]
pub async fn send_mention(
    app: State<'_, App>,
    conversation: ConversationKey,
    body: String,
    mentions: Vec<String>,
) -> Result<(), CommandError> {
    Ok(app.sending.send_mention(&conversation, &body, &mentions)?)
}

/// Blocks while Messages sends the edit, up to a few seconds.
#[tauri::command]
#[specta::specta]
pub async fn edit_message(
    app: State<'_, App>,
    guid: String,
    body: String,
) -> Result<(), CommandError> {
    Ok(app.sending.edit_message(&guid, &body)?)
}

/// Blocks while Messages shows the New Message, about two seconds.
#[tauri::command]
#[specta::specta]
pub async fn prepare_conversation(
    app: State<'_, App>,
    addresses: Vec<String>,
) -> Result<(), CommandError> {
    Ok(app.sending.prepare_conversation(&addresses)?)
}

#[tauri::command]
#[specta::specta]
pub async fn start_conversation(
    app: State<'_, App>,
    addresses: Vec<String>,
    body: String,
) -> Result<(), CommandError> {
    Ok(app.sending.start_conversation(&addresses, &body)?)
}

/// Blocks while Messages adds the person, up to several seconds.
#[tauri::command]
#[specta::specta]
pub async fn add_member(
    app: State<'_, App>,
    conversation: ConversationKey,
    address: String,
) -> Result<(), CommandError> {
    Ok(app.sending.add_member(&conversation, &address)?)
}

/// `sending-operation-changed`: after every committed state change.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct SendingOperationChanged {
    pub id: OperationId,
    pub conversation: ConversationKey,
    pub state: OperationState,
}

impl From<SendingError> for CommandError {
    #[track_caller]
    fn from(error: SendingError) -> Self {
        let (code, retryable) = match &error {
            SendingError::EmptyBody => ("sending.empty_body", false),
            SendingError::BodyTooLong => ("sending.body_too_long", false),
            SendingError::NotFound => ("sending.not_found", false),
            SendingError::InvalidState => ("sending.invalid_state", false),
            SendingError::Busy => ("sending.busy", true),
            SendingError::AccessibilityDenied => ("sending.accessibility_denied", false),
            SendingError::MessageNotShown => ("sending.message_not_shown", true),
            SendingError::ActionUnavailable => ("sending.action_unavailable", false),
            SendingError::ReplyUnconfirmed => ("sending.reply_unconfirmed", false),
            SendingError::InvalidRecipients => ("sending.invalid_recipients", false),
            SendingError::AttachmentUnavailable => ("sending.attachment_unavailable", false),
            SendingError::Store(error) => ("sending.store", matches!(error, StoreError::Source(_))),
            SendingError::Db(_) => ("sending.db", false),
        };
        CommandError::new(code, retryable, &error)
    }
}
