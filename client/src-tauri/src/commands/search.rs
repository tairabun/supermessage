use serde::Serialize;
use sm_search::{
    ConversationHit, DocumentKind, ParsedQuery, Resolution, SavedSearch, SearchError, SearchPage,
    SearchRequest, SessionId, Suggestion,
};
use tauri::State;

use crate::{App, CommandError};

const LIMIT: u16 = 50;

#[tauri::command]
#[specta::specta]
pub async fn parse_query(
    app: State<'_, App>,
    text: String,
    resolved: Vec<Resolution>,
    time_zone: String,
) -> Result<ParsedQuery, CommandError> {
    Ok(app.search.parse(&text, &resolved, &time_zone))
}

#[tauri::command]
#[specta::specta]
pub async fn search(
    app: State<'_, App>,
    request: SearchRequest,
) -> Result<SearchPage, CommandError> {
    Ok(app.search.retrieve(&request, LIMIT)?)
}

#[tauri::command]
#[specta::specta]
pub async fn search_page(
    app: State<'_, App>,
    session: SessionId,
    offset: u32,
) -> Result<SearchPage, CommandError> {
    Ok(app.search.page(&session, offset, LIMIT)?)
}

#[tauri::command]
#[specta::specta]
pub async fn suggest_terms(
    app: State<'_, App>,
    text: String,
) -> Result<Vec<Suggestion>, CommandError> {
    Ok(app.search.suggest(&text))
}

#[tauri::command]
#[specta::specta]
pub async fn search_conversations(
    app: State<'_, App>,
    text: String,
) -> Result<Vec<ConversationHit>, CommandError> {
    Ok(app.search.conversations(&text)?)
}

#[tauri::command]
#[specta::specta]
pub async fn list_saved_searches(app: State<'_, App>) -> Result<Vec<SavedSearch>, CommandError> {
    Ok(app.search.saved_searches()?)
}

#[tauri::command]
#[specta::specta]
pub async fn save_search(
    app: State<'_, App>,
    name: String,
    text: String,
) -> Result<SavedSearch, CommandError> {
    Ok(app.search.save_search(&name, &text)?)
}

#[tauri::command]
#[specta::specta]
pub async fn delete_saved_search(app: State<'_, App>, id: i64) -> Result<(), CommandError> {
    Ok(app.search.delete_saved_search(id)?)
}

/// `SearchEvent::RebuildProgress`, after each rebuild batch.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
#[tauri_specta(event_name = "search-rebuild-progress")]
pub struct SearchRebuildProgress {
    pub kind: DocumentKind,
    pub done: u64,
    pub total: u64,
}

impl From<SearchError> for CommandError {
    #[track_caller]
    fn from(error: SearchError) -> Self {
        let code = match error {
            SearchError::InvalidQuery(_) => "search.invalid_query",
            SearchError::SessionExpired => "search.session_expired",
            SearchError::NameTaken => "search.name_taken",
            SearchError::NotFound => "search.not_found",
            SearchError::Db(_) => "search.db",
        };
        match &error {
            // The problems name the contacts a filter could mean, so only their number is logged.
            SearchError::InvalidQuery(problems) => CommandError::new(code, false, &problems.len()),
            error => CommandError::new(code, false, error),
        }
    }
}
