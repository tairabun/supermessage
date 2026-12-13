//! The chat's items and the tools' inputs and outputs (specs/systems/assistant/README.md#types).
//! An item is stored as its JSON and sent to the model in Chat Completions' form. A tool input's
//! doc comments are its schema's descriptions, which the model reads.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sm_ids::{ConversationId, MessageId};
use specta::Type;
use specta_typescript::Number;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolName {
    SearchMessages,
    ListConversations,
    ReadConversation,
    ReadAround,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolInput {
    SearchMessages {
        /// Words and quoted phrases every result must contain. Filters: `from:Name`, `in:Conversation`,
        /// `after:2026-01-31`, `before:2026-02-28`, `has:link`, `domain:example.com`.
        query: String,
        /// True for the newest results first; false for the best matches first.
        newest_first: bool,
        /// How many results to return, at most 50.
        limit: u8,
    },
    ListConversations {
        /// How many conversations to return, most recent first, at most 100.
        limit: u8,
    },
    ReadConversation {
        /// A conversation's id, from another tool's output.
        #[specta(type = Number)]
        #[schemars(with = "i64")]
        conversation: ConversationId,
        /// The first local day to read, as `2026-01-31`.
        from: String,
        /// The last local day to read, as `2026-01-31`.
        to: String,
    },
    ReadAround {
        /// A message's id, from another tool's output.
        #[specta(type = Number)]
        #[schemars(with = "i64")]
        message: MessageId,
        /// How many messages before it to read, at most 50.
        before: u8,
        /// How many messages after it to read, at most 50.
        after: u8,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
pub struct ToolCall {
    /// The model's own id for the call.
    pub id: String,
    pub input: ToolInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
pub struct ToolMessage {
    #[specta(type = Number)]
    #[schemars(with = "i64")]
    pub id: MessageId,
    #[specta(type = Number)]
    #[schemars(with = "i64")]
    pub conversation: ConversationId,
    /// Local time with its offset: `2026-11-24T19:02:00-08:00`.
    pub sent_at: String,
    /// `me`, else the sender's name or address.
    pub from: String,
    /// `None` for an unsent message or one with no text.
    pub text: Option<String>,
    /// Attachment names.
    pub attachments: Vec<String>,
    /// URLs.
    pub links: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
pub struct ToolHit {
    #[specta(type = Number)]
    #[schemars(with = "i64")]
    pub message: MessageId,
    #[specta(type = Number)]
    #[schemars(with = "i64")]
    pub conversation: ConversationId,
    pub conversation_title: String,
    pub from: String,
    pub sent_at: String,
    pub snippet: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
pub struct ToolConversation {
    #[specta(type = Number)]
    #[schemars(with = "i64")]
    pub id: ConversationId,
    pub title: String,
    pub members: Vec<String>,
    pub last_message_at: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolFailure {
    InvalidQuery,
    NotFound,
    InvalidInput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToolOutput {
    Hits {
        hits: Vec<ToolHit>,
        #[specta(type = Number)]
        total: u64,
    },
    Conversations {
        conversations: Vec<ToolConversation>,
    },
    /// Oldest first; `more` when the range held more than the limit.
    Messages {
        title: String,
        messages: Vec<ToolMessage>,
        more: bool,
    },
    Failed {
        reason: ToolFailure,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
pub struct ToolResult {
    /// The `ToolCall`'s id.
    pub call: String,
    pub output: ToolOutput,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    User {
        text: String,
    },
    Assistant {
        text: String,
        calls: Vec<ToolCall>,
    },
    /// One per call of the `Assistant` item before it, in order.
    Results {
        results: Vec<ToolResult>,
    },
    /// Stands for every item before it.
    Summary {
        text: String,
    },
}
