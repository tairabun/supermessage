//! Which `chat.db` chats form one conversation, and its key, which is stable across re-imports.

use sm_ids::ConversationKey;
use sm_source::model::ChatRow;

/// A group chat is keyed by the lowest GUID among `linked`, the known chats sharing its
/// `lookup_group` (or by its own GUID without one); a one-to-one chat by its member's normalized
/// address, so a person's iMessage, SMS, and RCS chats share one conversation.
pub fn key(chat: &ChatRow, linked: &[String]) -> ConversationKey {
    if chat.is_group {
        let guids = linked.iter().chain([&chat.guid]).map(String::as_str);
        return group_key(guids).expect("chains the chat's own GUID");
    }
    let address = chat
        .members
        .first()
        .map_or(&chat.identifier, |member| &member.address);
    ConversationKey(format!("dm:{}", sm_contacts::normalize(address)))
}

/// The key of the group chats with these GUIDs: the lowest one.
pub fn group_key<'a>(guids: impl IntoIterator<Item = &'a str>) -> Option<ConversationKey> {
    let lowest = guids.into_iter().min()?;
    Some(ConversationKey(format!("group:{lowest}")))
}

#[cfg(test)]
mod tests {
    use sm_source::model::{Handle, Service};

    use super::*;

    fn chat(guid: &str, service: Service, is_group: bool, members: &[&str]) -> ChatRow {
        ChatRow {
            guid: guid.into(),
            identifier: members.first().copied().unwrap_or_default().into(),
            display_name: None,
            is_group,
            members: members
                .iter()
                .map(|address| Handle {
                    address: (*address).into(),
                    service: service.clone(),
                })
                .collect(),
            lookup_group: Some("linked".into()),
            service,
            hash: [0; 32],
        }
    }

    fn key_of(chat: &ChatRow, linked: &[&str]) -> String {
        let linked: Vec<String> = linked.iter().map(|guid| (*guid).into()).collect();
        key(chat, &linked).0
    }

    #[test]
    fn grouping_follows_the_table() {
        let imessage = chat(
            "iMessage;-;+15550001",
            Service::IMessage,
            false,
            &["+15550001"],
        );
        let sms = chat("SMS;-;+15550001", Service::Sms, false, &["+1 (555) 0001"]);
        let email = chat("iMessage;-;a@x.com", Service::IMessage, false, &["A@X.com"]);
        assert_eq!(key_of(&imessage, &[]), "dm:+15550001");
        assert_eq!(
            key_of(&sms, &["other"]),
            "dm:+15550001",
            "lookup groups never key a 1:1 chat"
        );
        assert_eq!(key_of(&email, &[]), "dm:a@x.com");

        let mut a = chat(
            "chat-b",
            Service::IMessage,
            true,
            &["+15550001", "+15550002"],
        );
        let b = chat(
            "chat-c",
            Service::IMessage,
            true,
            &["+15550001", "+15550002"],
        );
        a.lookup_group = None;
        assert_eq!(key_of(&a, &[]), "group:chat-b");
        assert_eq!(
            key_of(&b, &[]),
            "group:chat-c",
            "same members stay distinct"
        );
        assert_eq!(
            key_of(&b, &["chat-a", "chat-c"]),
            "group:chat-a",
            "the lowest linked GUID"
        );
    }
}
