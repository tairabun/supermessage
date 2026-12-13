use std::{fs, path::PathBuf, sync::Arc};

use serde::{Deserialize, Serialize};
use sm_ids::AttachmentId;
use sm_infra::{Db, InfraError, Paths, Worker, spawn_worker};
use sm_message_store::{AUDIO_MESSAGE_UTI, Availability, MessageStore, StoreError};

use crate::{
    quicklook::QuickLook,
    service::{self, Inner, Job, Renderer, now_ms},
    store,
};

/// 128 px and 512 px on the longest side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub enum ThumbSize {
    Small,
    Large,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub enum Thumbnail {
    Ready { path: PathBuf },
    Pending,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConversationsEvent {
    ThumbnailReady {
        attachment: AttachmentId,
        size: ThumbSize,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum ConversationsError {
    /// `conversations.attachment_unavailable`; not downloaded or missing.
    #[error("attachment unavailable")]
    AttachmentUnavailable,
    /// `conversations.store`; `NotFound` when an id is stale.
    #[error("store")]
    Store(#[from] StoreError),
    /// `conversations.db`
    #[error("db")]
    Db(#[from] InfraError),
}

/// The largest audio message read for the webview: over half an hour as Messages records.
const AUDIO_MESSAGE_CAP: u64 = 8_000_000;

/// Attachment thumbnails. A cheap `Clone` handle: clones share one state.
#[derive(Clone)]
pub struct Conversations(pub(crate) Arc<Inner>);

impl Conversations {
    pub fn new(db: Db, paths: &Paths, store: MessageStore) -> Conversations {
        Conversations::with_renderer(db, paths, store, QuickLook)
    }

    pub(crate) fn with_renderer(
        db: Db,
        paths: &Paths,
        store: MessageStore,
        renderer: impl Renderer + 'static,
    ) -> Conversations {
        Conversations(Arc::new(Inner::new(
            db,
            paths.thumbnails.clone(),
            store,
            Box::new(renderer),
        )))
    }

    /// Spawns the thumbnail worker, `conversations-thumbnails`.
    pub fn start(&self) -> Worker<()> {
        let inner = self.0.clone();
        spawn_worker("conversations-thumbnails", move |commands, stop| {
            service::run(&inner, &commands, &stop);
        })
    }

    /// `Ready` when cached, `Unavailable` when the attachment is not `Available` or cannot be
    /// rendered, otherwise queues a render and returns `Pending`. Never blocks on rendering.
    pub fn thumbnail(
        &self,
        attachment: AttachmentId,
        size: ThumbSize,
    ) -> Result<Thumbnail, ConversationsError> {
        let inner = &self.0;
        let file = inner.store.attachment_file(attachment)?;
        if let Some(name) = inner.db.read(|tx| store::file_name(tx, &file.guid, size))? {
            inner.used(file.guid, size, now_ms());
            return Ok(Thumbnail::Ready {
                path: inner.dir.join(name),
            });
        }
        match file.path {
            Some(path)
                if file.availability == Availability::Available
                    && inner.renderable(&file.guid, size) =>
            {
                inner.queue(Job {
                    attachment,
                    guid: file.guid,
                    size,
                    path,
                });
                Ok(Thumbnail::Pending)
            }
            _ => Ok(Thumbnail::Unavailable),
        }
    }

    /// Re-checks the attachment's availability; its original file when `Available`.
    pub fn attachment_path(&self, attachment: AttachmentId) -> Result<PathBuf, ConversationsError> {
        let store = &self.0.store;
        if store.refresh_attachment(attachment)? != Availability::Available {
            return Err(ConversationsError::AttachmentUnavailable);
        }
        (store.attachment_file(attachment)?.path).ok_or(ConversationsError::AttachmentUnavailable)
    }

    /// Re-checks the attachment's availability; an audio message's recording, for the webview to
    /// play. No other attachment is read, nor a recording over [`AUDIO_MESSAGE_CAP`].
    pub fn audio_message(&self, attachment: AttachmentId) -> Result<Vec<u8>, ConversationsError> {
        let path = self.attachment_path(attachment)?;
        let audio =
            self.0.store.attachment_file(attachment)?.uti.as_deref() == Some(AUDIO_MESSAGE_UTI);
        if audio && fs::metadata(&path).is_ok_and(|file| file.len() <= AUDIO_MESSAGE_CAP) {
            fs::read(path).map_err(|_| ConversationsError::AttachmentUnavailable)
        } else {
            Err(ConversationsError::AttachmentUnavailable)
        }
    }

    pub fn events(&self) -> crossbeam_channel::Receiver<ConversationsEvent> {
        self.0.bus.subscribe()
    }
}
