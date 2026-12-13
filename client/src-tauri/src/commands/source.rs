use serde::Serialize;
use sm_source::SourceStatus;
use tauri::State;

use crate::{App, CommandError};

#[tauri::command]
#[specta::specta]
pub async fn get_source_status(app: State<'_, App>) -> Result<SourceStatus, CommandError> {
    Ok(app.source.status())
}

/// `source-status-changed`: messages-source saw a different status than it last reported.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct SourceStatusChanged(pub SourceStatus);
