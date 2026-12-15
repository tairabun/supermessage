use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sm_ids::{ConversationKey, UnixMs};
use sm_infra::{Db, InfraError, Paths, Worker, spawn_worker};
use sm_message_store::{MessageState, MessageStore, SendTarget, Service, StoreError};
pub use sm_messages_automation::AutomationStatus;
use sm_messages_automation::{ActionError, Automation, Messages};

use crate::{
    domain::{self, Intent, Transition},
    service::{self, Inner, now_ms, unknown},
    staging,
    store::{self, Row},
};

/// A UUID v4 the composer generates once per send or retry action: the idempotency key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(transparent)]
pub struct OperationId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum OperationState {
    Queued,
    Attempting,
    Observed,
    Failed,
    Unknown,
    Dismissed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum FailureCode {
    AutomationDenied,
    TargetMissing,
    RecipientsChanged,
    SourceReplaced,
    AutomationFailed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Draft {
    pub conversation: ConversationKey,
    pub body: String,
    pub updated_at: UnixMs,
}

/// Not `Deserialize`: messages-source's `Service` is serialize-only.
#[derive(Clone, Debug, PartialEq, Serialize, specta::Type)]
pub struct Operation {
    pub id: OperationId,
    pub conversation: ConversationKey,
    pub body: String,
    pub state: OperationState,
    pub failure: Option<FailureCode>,
    /// Of the target chat, once chosen.
    pub service: Option<Service>,
    pub retry_of: Option<OperationId>,
    pub created_at: UnixMs,
    pub updated_at: UnixMs,
    /// The staged file it sends instead of text; its body is then empty.
    pub attachment: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SendingEvent {
    OperationChanged {
        id: OperationId,
        conversation: ConversationKey,
        state: OperationState,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SendingError {
    /// `sending.empty_body`
    #[error("empty body")]
    EmptyBody,
    /// `sending.body_too_long`; over 64 KiB of UTF-8.
    #[error("body too long")]
    BodyTooLong,
    /// `sending.not_found`; unknown conversation or operation.
    #[error("not found")]
    NotFound,
    /// `sending.invalid_state`; retry or dismiss from a state that forbids it, or an id reused for
    /// another intent.
    #[error("invalid state")]
    InvalidState,
    /// `sending.busy`; a submission outlived `pause_submissions`' timeout.
    #[error("busy")]
    Busy,
    /// `sending.accessibility_denied`; Supermessage may not control the computer, so it cannot act
    /// on a message in Messages.
    #[error("accessibility denied")]
    AccessibilityDenied,
    /// `sending.message_not_shown`; Messages did not show the message in time; retryable.
    #[error("message not shown")]
    MessageNotShown,
    /// `sending.action_unavailable`; Messages offers no such action for the message.
    #[error("action unavailable")]
    ActionUnavailable,
    /// `sending.reply_unconfirmed`; the reply or the edit may or may not have been sent; check
    /// Messages before sending it again.
    #[error("reply unconfirmed")]
    ReplyUnconfirmed,
    /// `sending.invalid_recipients`; not 1 to 31 phone numbers or email addresses.
    #[error("invalid recipients")]
    InvalidRecipients,
    /// `sending.attachment_unavailable`; the file is not a regular file, could not be copied, or
    /// is not staged.
    #[error("attachment unavailable")]
    AttachmentUnavailable,
    /// `sending.store`
    #[error("store")]
    Store(#[from] StoreError),
    /// `sending.db`
    #[error("db")]
    Db(#[from] InfraError),
}

impl From<io::Error> for SendingError {
    fn from(_: io::Error) -> Self {
        SendingError::AttachmentUnavailable
    }
}

impl From<ActionError> for SendingError {
    fn from(error: ActionError) -> Self {
        match error {
            ActionError::AccessibilityDenied => SendingError::AccessibilityDenied,
            ActionError::NotShown => SendingError::MessageNotShown,
            ActionError::Unavailable => SendingError::ActionUnavailable,
            ActionError::Unconfirmed => SendingError::ReplyUnconfirmed,
        }
    }
}

/// Holds submissions paused; they resume once every guard is dropped.
pub struct PauseGuard(Arc<Inner>);

impl Drop for PauseGuard {
    fn drop(&mut self) {
        self.0.resume();
    }
}

/// Drafts and the durable send queue. A cheap `Clone` handle: clones share one state.
#[derive(Clone)]
pub struct Sending(pub(crate) Arc<Inner>);

impl Sending {
    /// Sends through Messages.app, staging files under `paths.outgoing`.
    pub fn new(db: Db, paths: &Paths, store: MessageStore) -> Sending {
        Sending::with_automation(db, paths.outgoing.clone(), store, Messages)
    }

    pub(crate) fn with_automation(
        db: Db,
        outgoing: PathBuf,
        store: MessageStore,
        automation: impl Automation + 'static,
    ) -> Sending {
        Sending(Arc::new(Inner::new(
            db,
            outgoing,
            store,
            Box::new(automation),
        )))
    }

    /// Spawns the send worker, `sending-worker`, after removing every staged file no operation
    /// can still send: none is being attached yet, since the window opens after this. Only here
    /// are sent files' copies removed, since Messages still reads one after its message appears.
    ///
    /// Panics while a worker from an earlier `start` is still running.
    pub fn start(&self) -> Worker<()> {
        let running = self
            .0
            .running
            .swap(true, std::sync::atomic::Ordering::AcqRel);
        assert!(!running, "sending-worker is already running");
        if let Ok(kept) = self.0.db.read(store::staged) {
            staging::sweep(&self.0.outgoing, &kept);
        }
        let inner = self.0.clone();
        spawn_worker("sending-worker", move |commands, stop| {
            service::run(&inner, &commands, &stop);
        })
    }

    /// Upserts the draft; an empty body deletes it.
    pub fn save_draft(
        &self,
        conversation: &ConversationKey,
        body: &str,
    ) -> Result<(), SendingError> {
        let (conversation, body, now) = (conversation.clone(), body.to_owned(), now_ms());
        Ok(self.0.db.write(move |tx| {
            if body.is_empty() {
                store::delete_draft(tx, &conversation, None)
            } else {
                store::save_draft(tx, &conversation, &body, now)
            }
        })?)
    }

    pub fn draft(&self, conversation: &ConversationKey) -> Result<Option<Draft>, SendingError> {
        Ok(self.0.db.read(|tx| store::draft(tx, conversation))?)
    }

    /// Idempotent.
    pub fn discard_draft(&self, conversation: &ConversationKey) -> Result<(), SendingError> {
        let conversation = conversation.clone();
        Ok(self
            .0
            .db
            .write(move |tx| store::delete_draft(tx, &conversation, None))?)
    }

    /// Queues `body` for `conversation` under the idempotency key `id` and deletes the draft while it
    /// holds exactly `body`.
    pub fn send(
        &self,
        id: &OperationId,
        conversation: &ConversationKey,
        body: &str,
    ) -> Result<(), SendingError> {
        domain::check_body(body)?;
        if let Some(existing) = self.operation(id)? {
            let intent = Intent::Send {
                conversation,
                body,
                attachment: false,
            };
            return domain::replayed(&existing, &intent);
        }
        self.enqueue(id, conversation, (body, None), None)
    }

    /// Records files the reader dropped on the window or chose in its open panel: the only ones
    /// `attach_file` reads.
    pub fn offered(&self, files: &[PathBuf]) {
        self.0.offered(files);
    }

    /// Stages a copy of `file`, offered and not attached since, for the send `id`,
    /// which is not queued yet; returns the copy's path.
    pub fn attach_file(&self, id: &OperationId, file: &Path) -> Result<String, SendingError> {
        self.unqueued(id)?;
        if !self.0.take_offered(file) {
            return Err(SendingError::AttachmentUnavailable);
        }
        staging::copy(&self.0.outgoing, id, file)
    }

    /// Appends `data` to the file `name` staged for the send `id`, which is not queued yet,
    /// creating it; returns its path.
    pub fn attach_data(
        &self,
        id: &OperationId,
        name: &str,
        data: &[u8],
    ) -> Result<String, SendingError> {
        self.unqueued(id)?;
        staging::append(&self.0.outgoing, id, name, data)
    }

    /// Removes the file staged for the send `id`, unless it is queued. Idempotent.
    pub fn discard_attachment(&self, id: &OperationId) -> Result<(), SendingError> {
        match self.operation(id)? {
            Some(_) => Ok(()),
            None => staging::discard(&self.0.outgoing, id),
        }
    }

    /// Queues the file staged under `id` for `conversation`, as a message of its own.
    pub fn send_attachment(
        &self,
        id: &OperationId,
        conversation: &ConversationKey,
    ) -> Result<(), SendingError> {
        // A replay is answered before its file is looked for, which a later start may have removed.
        if let Some(existing) = self.operation(id)? {
            let intent = Intent::Send {
                conversation,
                body: "",
                attachment: true,
            };
            return domain::replayed(&existing, &intent);
        }
        let file = staging::staged(&self.0.outgoing, id)?;
        self.enqueue(id, conversation, ("", Some(&file)), None)
    }

    /// Queues the body of the `failed` or `unknown` operation `of` again as `id`.
    pub fn retry(&self, id: &OperationId, of: &OperationId) -> Result<(), SendingError> {
        if let Some(existing) = self.operation(id)? {
            return domain::replayed(&existing, &Intent::Retry(of));
        }
        let (original, retried) = self.0.db.read(|tx| {
            let original = store::operation(tx, of)?.ok_or(SendingError::NotFound)?;
            Ok::<_, SendingError>((original, store::retried(tx, of)?))
        })?;
        domain::retryable(original.state, retried)?;
        let message = (original.body.as_str(), original.attachment.as_deref());
        self.enqueue(id, &original.conversation, message, Some(of))
    }

    /// Moves a `failed` or `unknown` operation to `dismissed`.
    pub fn dismiss(&self, id: &OperationId) -> Result<(), SendingError> {
        self.operation(id)?.ok_or(SendingError::NotFound)?;
        match self.0.transition(id, Transition::Dismiss, now_ms())? {
            true => Ok(()),
            false => Err(SendingError::InvalidState),
        }
    }

    /// The conversation's operations that are not `observed` or `dismissed`, oldest first.
    pub fn operations(
        &self,
        conversation: &ConversationKey,
    ) -> Result<Vec<Operation>, SendingError> {
        let rows = self.0.db.read(|tx| store::shown(tx, conversation))?;
        let target = match self.0.store.send_target(conversation) {
            Ok(target) => Some(target),
            Err(StoreError::NotFound) => None,
            Err(error) => return Err(error.into()),
        };
        Ok(rows
            .into_iter()
            .map(|row| operation(row, target.as_ref()))
            .collect())
    }

    /// Stops new submissions, then waits up to `timeout` for the current one to record its result.
    pub fn pause_submissions(&self, timeout: Duration) -> Result<PauseGuard, SendingError> {
        self.0.pause(timeout)?;
        Ok(PauseGuard(self.0.clone()))
    }

    /// Never prompts.
    pub fn automation_status(&self) -> AutomationStatus {
        self.0.automation.status()
    }

    /// Shows the system prompt once, blocking until answered.
    pub fn request_automation(&self) -> AutomationStatus {
        self.0.automation.request()
    }

    /// Whether Supermessage may control the computer (Accessibility); never prompts.
    pub fn accessibility(&self) -> bool {
        self.0.automation.accessibility(false)
    }

    /// Whether Supermessage may control the computer, showing the system prompt once when not.
    pub fn request_accessibility(&self) -> bool {
        self.0.automation.accessibility(true)
    }

    /// The actions Messages offers for the message with `guid` (its menu: tapbacks, then items such
    /// as `Reply…` and `Copy`), read from Messages' interface without bringing it forward.
    pub fn message_actions(&self, guid: &str) -> Result<Vec<String>, SendingError> {
        Ok(self.0.automation.message_actions(guid)?)
    }

    /// Performs one of `message_actions` in Messages, with nothing of Messages seen.
    pub fn perform_message_action(&self, guid: &str, action: &str) -> Result<(), SendingError> {
        Ok(self.0.automation.perform_message_action(guid, action)?)
    }

    /// Leaves `emoji` on the message as a tapback, through Messages' emoji picker in the background.
    pub fn tapback_emoji(&self, guid: &str, emoji: &str) -> Result<(), SendingError> {
        Ok(self.0.automation.tapback_emoji(guid, emoji)?)
    }

    /// Sends `body` as an inline reply to the message, through Messages' reply thread in the
    /// background; `Ok` only once Messages took it, and `ReplyUnconfirmed` when it may have.
    /// `mentions` are the `@name`s in `body` that Messages must make mentions of, and no others.
    pub fn reply_to_message(
        &self,
        guid: &str,
        body: &str,
        mentions: &[String],
    ) -> Result<(), SendingError> {
        domain::check_body(body)?;
        let mentions: Vec<&str> = mentions.iter().map(String::as_str).collect();
        let by = now_ms();
        self.0.automation.reply(guid, body, &mentions)?;
        self.read_in_messages(guid, by);
        Ok(())
    }

    /// Sends `body`, which mentions people, into the conversation from Messages' own field in the
    /// background, where Messages makes a mention of each of `mentions`, the `@name`s in it, and
    /// must make no others; `Ok` only once Messages took it, and `ReplyUnconfirmed` when it may
    /// have. Like a reply it has no operation. Messages is shown the conversation by its newest
    /// message that has a bubble.
    pub fn send_mention(
        &self,
        conversation: &ConversationKey,
        body: &str,
        mentions: &[String],
    ) -> Result<(), SendingError> {
        domain::check_body(body)?;
        let store = &self.0.store;
        let id = store.conversation_by_key(conversation).map_err(unknown)?.id;
        let newest = store.timeline(id, None, 50).map_err(unknown)?.messages;
        let mut shown = newest
            .into_iter()
            .filter(|message| message.event.is_none() && message.state == MessageState::Visible);
        let shown = shown.next().ok_or(SendingError::NotFound)?;
        let mentions: Vec<&str> = mentions.iter().map(String::as_str).collect();
        let by = now_ms();
        self.0.automation.mention(&shown.guid, body, &mentions)?;
        self.read_in_messages(&shown.guid, by);
        Ok(())
    }

    /// Marks read in Messages, after a send that went through its interface, the conversation
    /// the message `guid` is in (`service::read_in_messages`), on a thread of its own so the
    /// send's caller is not kept waiting for it.
    fn read_in_messages(&self, guid: &str, by: UnixMs) {
        let (inner, guid) = (self.0.clone(), guid.to_owned());
        let spawned = std::thread::Builder::new()
            .name("sending-read-mark".into())
            .spawn(move || service::read_in_messages(&inner, &guid, by));
        if spawned.is_err() {
            tracing::warn!("conversation left unread in Messages");
        }
    }

    /// Changes the text of one of the user's own messages to `body`, through Messages' editor in
    /// the background; `Ok` only once Messages took it, and `ReplyUnconfirmed` when it may have.
    pub fn edit_message(&self, guid: &str, body: &str) -> Result<(), SendingError> {
        domain::check_body(body)?;
        Ok(self.0.automation.edit(guid, body)?)
    }

    /// Leaves a New Message to `addresses` waiting in Messages, in the background and ahead of
    /// its message, so `start_conversation` sends from it at once. Nothing is sent.
    pub fn prepare_conversation(&self, addresses: &[String]) -> Result<(), SendingError> {
        domain::check_recipients(addresses)?;
        let addresses: Vec<&str> = addresses.iter().map(String::as_str).collect();
        Ok(self.0.automation.prepare_conversation(&addresses)?)
    }

    /// Starts a conversation with `addresses` by sending `body` through a New Message in Messages,
    /// in the background; `Ok` only once Messages took it, and `ReplyUnconfirmed` when it may have.
    /// Like a reply it has no operation: the conversation arrives through the store.
    pub fn start_conversation(&self, addresses: &[String], body: &str) -> Result<(), SendingError> {
        domain::check_body(body)?;
        domain::check_recipients(addresses)?;
        let addresses: Vec<&str> = addresses.iter().map(String::as_str).collect();
        Ok(self.0.automation.start_conversation(&addresses, body)?)
    }

    /// Adds the person at `address` to the conversation's iMessage group, through the Add of its
    /// details in Messages, in the background; `Ok` only once Messages took it, and
    /// `ReplyUnconfirmed` when it may have. Messages shows the group by the newest of its last 50
    /// messages that is on iMessage and drawn as a bubble; `ActionUnavailable` when there is
    /// none, or the conversation is no iMessage group. The new member arrives through the store.
    pub fn add_member(
        &self,
        conversation: &ConversationKey,
        address: &str,
    ) -> Result<(), SendingError> {
        domain::check_recipients(&[address.to_owned()])?;
        let target = self.0.send_target(conversation)?;
        let id = self.0.store.conversation_by_key(conversation)?.id;
        let newest = self.0.store.timeline(id, None, 50)?.messages;
        let shown = newest.iter().find(|message| {
            message.event.is_none()
                && message.state == MessageState::Visible
                && message.service == Service::IMessage
        });
        match shown {
            Some(message) if target.is_group && target.service == Service::IMessage => {
                Ok(self.0.automation.add_member(&message.guid, address)?)
            }
            _ => Err(SendingError::ActionUnavailable),
        }
    }

    pub fn events(&self) -> crossbeam_channel::Receiver<SendingEvent> {
        self.0.bus.subscribe()
    }

    fn operation(&self, id: &OperationId) -> Result<Option<Row>, SendingError> {
        Ok(self.0.db.read(|tx| store::operation(tx, id))?)
    }

    /// `InvalidState` once an operation has `id`: what it sends no longer changes.
    fn unqueued(&self, id: &OperationId) -> Result<(), SendingError> {
        match self.operation(id)? {
            Some(_) => Err(SendingError::InvalidState),
            None => Ok(()),
        }
    }

    /// Inserts a `queued` operation against the current send target; `message` is its body and,
    /// for a file, its staged path. The id and, for a retry, the original's state are checked
    /// again inside the transaction, so a concurrent call with the same id never queues a second
    /// send.
    fn enqueue(
        &self,
        id: &OperationId,
        conversation: &ConversationKey,
        (body, attachment): (&str, Option<&str>),
        retry_of: Option<&OperationId>,
    ) -> Result<(), SendingError> {
        let target = self.0.send_target(conversation)?;
        let (id, conversation, body) = (id.clone(), conversation.clone(), body.to_owned());
        let (attachment, retry_of) = (attachment.map(str::to_owned), retry_of.cloned());
        let now = now_ms();
        let queued = self.0.db.write(move |tx| {
            if let Some(existing) = store::operation(tx, &id)? {
                let intent = match &retry_of {
                    Some(of) => Intent::Retry(of),
                    None => Intent::Send {
                        conversation: &conversation,
                        body: &body,
                        attachment: attachment.is_some(),
                    },
                };
                return domain::replayed(&existing, &intent).map(|()| None);
            }
            match &retry_of {
                Some(of) => {
                    let original = store::operation(tx, of)?.ok_or(SendingError::NotFound)?;
                    domain::retryable(original.state, store::retried(tx, of)?)?;
                }
                // A newer draft typed while this send was on its way stays.
                None => store::delete_draft(tx, &conversation, Some(&body))?,
            }
            store::insert(
                tx,
                &id,
                &conversation,
                (&body, attachment.as_deref()),
                &target,
                retry_of.as_ref(),
                now,
            )?;
            Ok::<_, SendingError>(Some((id, conversation)))
        })?;
        if let Some((id, conversation)) = queued {
            self.0.emit(id, conversation, OperationState::Queued);
            self.0.wake();
        }
        Ok(())
    }
}

/// The service is known while the conversation still sends into the chat the attempt chose.
fn operation(row: Row, target: Option<&SendTarget>) -> Operation {
    let service = target
        .filter(|target| row.target_chat_guid.as_deref() == Some(target.chat_guid.as_str()))
        .map(|target| target.service.clone());
    Operation {
        id: row.id,
        conversation: row.conversation,
        body: row.body,
        state: row.state,
        failure: row.failure,
        service,
        retry_of: row.retry_of,
        created_at: row.created_at,
        updated_at: row.updated_at,
        attachment: row.attachment,
    }
}
