//! The assistant the reader chats with: an agent loop that runs on the Mac, keeps its whole
//! context in the local database, and calls the model the reader chose
//! (specs/systems/assistant/README.md).

mod api;
mod domain;
mod items;
mod keychain;
mod prompt;
mod service;
mod store;
#[cfg(test)]
mod tests;
mod tools;

pub use api::{Assistant, AssistantError, AssistantEvent, Chat, ChatItem, ModelSettings, RunState};
pub use items::*;
pub use keychain::{KeyStore, Keychain};
