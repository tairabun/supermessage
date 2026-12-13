use serde::{Deserialize, Serialize};

macro_rules! row_ids {
    ($($name:ident),+) => {$(
        /// A message-store row id; valid only within one import generation.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
        #[serde(transparent)]
        pub struct $name(pub i64);
    )+};
}

row_ids!(
    ConversationId,
    MessageId,
    AttachmentId,
    LinkId,
    ParticipantId
);

/// `"dm:<address>"` or `"group:<chat guid>"`; stable across re-imports.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(transparent)]
pub struct ConversationKey(pub String);

pub type UnixMs = i64;
