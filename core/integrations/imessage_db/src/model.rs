//! The decoded row model: plain values converted from `chat.db`, re-exported as `sm_source::model`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A `chat.db` message `ROWID`.
pub type RowId = i64;
pub type UnixMs = i64;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub enum Service {
    IMessage,
    Sms,
    Rcs,
    Satellite,
    Other(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    pub rows: Vec<DecodedRow>,
    pub failures: Vec<DecodeFailure>,
    /// Every chat any row in `rows` belongs to.
    pub chats: Vec<ChatRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DecodedRow {
    pub rowid: RowId,
    pub guid: String,
    pub membership: Membership,
    pub sender: Sender,
    pub service: Service,
    pub sent_at: UnixMs,
    pub delivered_at: Option<UnixMs>,
    pub read_at: Option<UnixMs>,
    pub edited_at: Option<UnixMs>,
    pub content: Content,
    /// SHA-256 over every field above except `rowid`.
    pub hash: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Membership {
    /// Chat GUIDs from `chat_message_join`.
    Chats(Vec<String>),
    /// Chat GUIDs from `chat_recoverable_message_join`.
    RecentlyDeleted(Vec<String>),
    /// In no chat; treated as deleted.
    Orphaned,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Sender {
    Me,
    Handle { address: String, service: Service },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Content {
    Message {
        /// Decoded visible text; `None` when unsent or attachment-only.
        body: Option<String>,
        unsent: bool,
        /// Thread originator GUID.
        reply_to: Option<String>,
        attachments: Vec<DecodedAttachment>,
        links: Vec<DecodedLink>,
        /// Skipped when empty, so a row that mentions no one hashes as it did before mentions
        /// were read.
        #[serde(skip_serializing_if = "Vec::is_empty")]
        mentions: Vec<Mention>,
    },
    Reaction {
        target_guid: String,
        target_part: u16,
        kind: ReactionKind,
        /// `Some` only for [`ReactionKind::Emoji`].
        emoji: Option<String>,
        /// `true` for a removal row.
        removed: bool,
    },
    GroupEvent(GroupEvent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub enum ReactionKind {
    Love,
    Like,
    Dislike,
    Laugh,
    Emphasize,
    Question,
    Emoji,
    Sticker,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum GroupEvent {
    Renamed { name: Option<String> },
    MemberAdded { address: String },
    MemberRemoved { address: String },
    MemberLeft { address: String },
    PhotoChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub enum Availability {
    Available,
    NotDownloaded,
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecodedAttachment {
    pub guid: String,
    pub part: u16,
    /// Transfer name shown to the user.
    pub name: Option<String>,
    pub mime_type: Option<String>,
    pub uti: Option<String>,
    pub total_bytes: Option<u64>,
    /// Absolute, under `~/Library/Messages/Attachments`.
    pub path: Option<PathBuf>,
    pub availability: Availability,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DecodedLink {
    pub part: u16,
    pub url: String,
    pub title: Option<String>,
    pub site_name: Option<String>,
}

/// A person a message's body mentions, as Messages marks one: `start..end` of the body in UTF-16
/// code units, and the address Messages mentions them by.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct Mention {
    pub start: u32,
    pub end: u32,
    pub address: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatRow {
    pub guid: String,
    pub service: Service,
    /// `chat_identifier`.
    pub identifier: String,
    /// User-set group name.
    pub display_name: Option<String>,
    pub is_group: bool,
    /// Excluding the user.
    pub members: Vec<Handle>,
    /// Chats Apple's `chat_lookup` links into one conversation share this value.
    pub lookup_group: Option<String>,
    /// SHA-256 over every field above.
    pub hash: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Handle {
    pub address: String,
    pub service: Service,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeFailure {
    pub rowid: RowId,
    pub guid: Option<String>,
    pub code: DecodeErrorCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeErrorCode {
    AttributedBody,
    Typedstream,
    PayloadData,
    MissingColumnValue,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryEntry {
    pub rowid: RowId,
    pub guid: String,
    pub hash: [u8; 32],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inventory {
    pub entries: Vec<InventoryEntry>,
    pub failures: Vec<DecodeFailure>,
}
