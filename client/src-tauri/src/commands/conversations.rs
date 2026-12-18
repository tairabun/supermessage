use serde::Serialize;
use sm_conversations::{ConversationsError, ThumbSize, Thumbnail};
use sm_ids::{AttachmentId, ConversationId, ConversationKey, LinkId, MessageId, UnixMs};
use sm_infra::InfraError;
use sm_message_store::{
    ContextView, ConversationSummary, MessageView, Shared, SidebarCursor, SidebarFilter,
    SidebarPage, StoreError, TimelineCursor, TimelinePage,
};
use tauri::{AppHandle, State, Url};
use tauri_plugin_opener::OpenerExt as _;

use super::message_store;
use crate::{App, CommandError};

#[tauri::command]
#[specta::specta]
pub async fn list_conversations(
    app: State<'_, App>,
    after: Option<SidebarCursor>,
    limit: u16,
    filter: SidebarFilter,
) -> Result<SidebarPage, CommandError> {
    Ok(app.message_store.conversations(after, limit, filter)?)
}

/// The conversation a new message to `addresses` belongs in, when one exists.
#[tauri::command]
#[specta::specta]
pub async fn find_conversation(
    app: State<'_, App>,
    addresses: Vec<String>,
) -> Result<Option<ConversationSummary>, CommandError> {
    Ok(app.message_store.conversation_with(&addresses)?)
}

#[tauri::command]
#[specta::specta]
pub async fn get_conversation(
    app: State<'_, App>,
    id: ConversationId,
) -> Result<ConversationSummary, CommandError> {
    Ok(app.message_store.conversation(id)?)
}

#[tauri::command]
#[specta::specta]
pub async fn load_timeline(
    app: State<'_, App>,
    id: ConversationId,
    before: Option<TimelineCursor>,
    limit: u16,
) -> Result<TimelinePage, CommandError> {
    Ok(app.message_store.timeline(id, before, limit)?)
}

#[tauri::command]
#[specta::specta]
pub async fn load_timeline_newer(
    app: State<'_, App>,
    id: ConversationId,
    after: TimelineCursor,
    limit: u16,
) -> Result<TimelinePage, CommandError> {
    Ok(app.message_store.timeline_newer(id, after, limit)?)
}

#[tauri::command]
#[specta::specta]
pub async fn load_shared(
    app: State<'_, App>,
    id: ConversationId,
    kind: Shared,
    before: Option<TimelineCursor>,
    limit: u16,
) -> Result<TimelinePage, CommandError> {
    Ok(app.message_store.shared(id, kind, before, limit)?)
}

#[tauri::command]
#[specta::specta]
pub async fn load_thread(
    app: State<'_, App>,
    id: ConversationId,
    guid: String,
) -> Result<Vec<MessageView>, CommandError> {
    Ok(app.message_store.thread(id, &guid)?)
}

#[tauri::command]
#[specta::specta]
pub async fn message_context(
    app: State<'_, App>,
    message: MessageId,
    before: u16,
    after: u16,
) -> Result<ContextView, CommandError> {
    Ok(app.message_store.context(message, before, after)?)
}

#[tauri::command]
#[specta::specta]
pub async fn pin_conversation(
    app: State<'_, App>,
    key: ConversationKey,
) -> Result<(), CommandError> {
    Ok(app.message_store.pin(&key)?)
}

#[tauri::command]
#[specta::specta]
pub async fn unpin_conversation(
    app: State<'_, App>,
    key: ConversationKey,
) -> Result<(), CommandError> {
    Ok(app.message_store.unpin(&key)?)
}

#[tauri::command]
#[specta::specta]
pub async fn mark_conversation_read(
    app: State<'_, App>,
    key: ConversationKey,
    through: UnixMs,
) -> Result<(), CommandError> {
    Ok(app.message_store.mark_read(&key, through)?)
}

#[tauri::command]
#[specta::specta]
pub async fn get_thumbnail(
    app: State<'_, App>,
    attachment: AttachmentId,
    size: ThumbSize,
) -> Result<Thumbnail, CommandError> {
    Ok(app.conversations.thumbnail(attachment, size)?)
}

#[tauri::command]
#[specta::specta]
pub async fn read_audio_message(
    app: State<'_, App>,
    attachment: AttachmentId,
) -> Result<Vec<u8>, CommandError> {
    Ok(app.conversations.audio_message(attachment)?)
}

/// Opens the original file with its default app, through the opener's Rust API (no webview
/// permission).
#[tauri::command]
#[specta::specta]
pub async fn open_attachment(
    app: State<'_, App>,
    handle: AppHandle,
    attachment: AttachmentId,
) -> Result<(), CommandError> {
    let path = app.conversations.attachment_path(attachment)?;
    handle
        .opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|_| InfraError::Io(std::io::ErrorKind::Other))?;
    Ok(())
}

/// Opens a shared link in the default browser, through the opener's Rust API (no webview
/// permission). Only `http` and `https` links open; any other is `message_store.invalid_argument`.
#[tauri::command]
#[specta::specta]
pub async fn open_link(
    app: State<'_, App>,
    handle: AppHandle,
    link: LinkId,
) -> Result<(), CommandError> {
    let url = web_url(&app.message_store.link_url(link)?).ok_or(StoreError::InvalidArgument)?;
    handle
        .opener()
        .open_url(url.as_str(), None::<&str>)
        .map_err(|_| InfraError::Io(std::io::ErrorKind::Other))?;
    Ok(())
}

/// The URL when it is a web address; a shared `file:`, app, or script URL never opens.
fn web_url(url: &str) -> Option<Url> {
    Url::parse(url)
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

/// `thumbnail-ready`: a thumbnail file and row committed.
#[derive(Serialize, Clone, specta::Type, tauri_specta::Event)]
pub struct ThumbnailReady {
    pub attachment: AttachmentId,
    pub size: ThumbSize,
}

impl From<ConversationsError> for CommandError {
    #[track_caller]
    fn from(error: ConversationsError) -> Self {
        let (code, retryable) = match &error {
            ConversationsError::AttachmentUnavailable => {
                ("conversations.attachment_unavailable", false)
            }
            ConversationsError::Store(error) => {
                ("conversations.store", message_store::retryable(error))
            }
            ConversationsError::Db(_) => ("conversations.db", false),
        };
        CommandError::new(code, retryable, &error)
    }
}

#[cfg(test)]
mod tests {
    use sm_message_store::StoreError;
    use sm_source::SourceError;

    use super::*;

    #[test]
    fn only_web_links_open() {
        assert!(web_url("HTTPS://example.com/a").is_some());
        assert!(web_url("http://example.com").is_some());
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "x-apple-helpviewer://a",
            "example.com",
        ] {
            assert!(web_url(url).is_none(), "{url}");
        }
    }

    #[test]
    fn errors_map_to_conversations_codes() {
        let mapped = |error: ConversationsError| {
            let error = CommandError::from(error);
            (error.code, error.retryable)
        };
        assert_eq!(
            mapped(ConversationsError::AttachmentUnavailable),
            ("conversations.attachment_unavailable".into(), false)
        );
        assert_eq!(
            mapped(StoreError::NotFound.into()),
            ("conversations.store".into(), false)
        );
        assert_eq!(
            mapped(StoreError::Source(SourceError::Busy).into()),
            ("conversations.store".into(), true)
        );
        assert_eq!(
            mapped(InfraError::Closed.into()),
            ("conversations.db".into(), false)
        );
    }
}
