use serde::Serialize;
use sm_ids::{ConversationId, ParticipantId};
use sm_message_store::{ContactDetails, ContactsAccess, Coverage, RecipientSuggestion, StoreError};
use tauri::State;

use crate::{App, CommandError};

#[tauri::command]
#[specta::specta]
pub async fn get_coverage(app: State<'_, App>) -> Result<Coverage, CommandError> {
    Ok(app.message_store.coverage()?)
}

#[tauri::command]
#[specta::specta]
pub async fn get_contacts_access(app: State<'_, App>) -> Result<ContactsAccess, CommandError> {
    Ok(app.message_store.contacts_access())
}

#[tauri::command]
#[specta::specta]
pub async fn get_contact_details(
    app: State<'_, App>,
    participant: ParticipantId,
) -> Result<Option<ContactDetails>, CommandError> {
    Ok(app.message_store.contact_details(participant)?)
}

#[tauri::command]
#[specta::specta]
pub async fn suggest_recipients(
    app: State<'_, App>,
    query: String,
    limit: u16,
) -> Result<Vec<RecipientSuggestion>, CommandError> {
    Ok(app.message_store.suggestions(&query, limit)?)
}

/// Blocks until the user answers the system prompt.
#[tauri::command]
#[specta::specta]
pub async fn request_contacts_access(app: State<'_, App>) -> Result<ContactsAccess, CommandError> {
    Ok(app.message_store.request_contacts_access())
}

/// `message-store-ready`: the launch replacement check passed, or a new generation exists.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct MessageStoreReady;

/// `message-store-changed`: a commit touched these conversations.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct MessageStoreChanged {
    pub conversations: Vec<ConversationId>,
}

/// `message-store-coverage-changed`: counts or progress changed; at most once per second.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct MessageStoreCoverageChanged;

/// `message-store-reset`: a replaced chat.db emptied the store; every id is stale.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct MessageStoreReset;

impl From<StoreError> for CommandError {
    #[track_caller]
    fn from(error: StoreError) -> Self {
        CommandError::new(error.code(), retryable(&error), &error)
    }
}

pub(crate) fn retryable(error: &StoreError) -> bool {
    matches!(error, StoreError::Source(_) | StoreError::Contacts(_))
}
