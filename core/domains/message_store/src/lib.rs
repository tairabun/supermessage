mod api;
mod domain;
mod service;
mod store;
#[cfg(test)]
mod tests;

pub use api::*;
pub use domain::AUDIO_MESSAGE_UTI;
pub use sm_contacts::{ContactDetails, ContactField};
/// The messages-source types this crate's API exposes.
pub use sm_source::model::{Availability, GroupEvent, Mention, ReactionKind, Service};
