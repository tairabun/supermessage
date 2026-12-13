//! A decoded `chat.db` row → what changes in the store.

use sm_source::model::{
    Content, DecodedAttachment, DecodedRow, GroupEvent, Membership, Mention, ReactionKind,
};
use url::Url;

use crate::{MessageState, domain::reactions::Reaction};

pub enum Change<'a> {
    /// In no chat: the stored message, if any, is deleted.
    Delete,
    Reaction(Reaction<'a>),
    Message(Message<'a>),
}

pub struct Message<'a> {
    pub state: MessageState,
    /// `None` when unsent, attachment-only, or an event.
    pub body: Option<&'a str>,
    pub event: Option<&'a GroupEvent>,
    pub reply_to: Option<&'a str>,
    pub chats: &'a [String],
    pub attachments: &'a [DecodedAttachment],
    pub links: Vec<Link<'a>>,
    pub mentions: &'a [Mention],
}

/// One link per message part, as the store keys them.
pub struct Link<'a> {
    pub part: u16,
    pub url: &'a str,
    pub domain: String,
    pub title: Option<&'a str>,
    pub site_name: Option<&'a str>,
}

pub fn change(row: &DecodedRow) -> Change<'_> {
    let (chats, recently_deleted) = match (&row.content, &row.membership) {
        (
            Content::Reaction {
                target_guid,
                target_part,
                kind,
                emoji,
                removed,
            },
            _,
        ) => {
            return Change::Reaction(Reaction {
                target_guid,
                part: *target_part,
                kind: *kind,
                // An emoji reaction always names its emoji; the store requires one.
                emoji: emoji
                    .as_deref()
                    .or((*kind == ReactionKind::Emoji).then_some("")),
                active: !removed,
                rowid: row.rowid,
                at: row.sent_at,
            });
        }
        (_, Membership::Chats(chats)) => (chats, false),
        (_, Membership::RecentlyDeleted(chats)) => (chats, true),
        (_, Membership::Orphaned) => return Change::Delete,
    };
    let mut message = Message {
        state: match recently_deleted {
            true => MessageState::RecentlyDeleted,
            false => MessageState::Visible,
        },
        body: None,
        event: None,
        reply_to: None,
        chats,
        attachments: &[],
        links: Vec::new(),
        mentions: &[],
    };
    if let Content::GroupEvent(event) = &row.content {
        message.event = Some(event);
    }
    if let Content::Message {
        body,
        unsent,
        reply_to,
        attachments,
        links,
        mentions,
    } = &row.content
    {
        if !unsent {
            message.body = body.as_deref();
        } else if !recently_deleted {
            message.state = MessageState::Unsent;
        }
        message.reply_to = reply_to.as_deref();
        message.attachments = attachments;
        message.mentions = mentions;
        for link in links {
            if message.links.iter().all(|kept| kept.part != link.part) {
                message.links.push(Link {
                    part: link.part,
                    url: &link.url,
                    domain: domain(&link.url),
                    title: link.title.as_deref(),
                    site_name: link.site_name.as_deref(),
                });
            }
        }
    }
    Change::Message(message)
}

/// The URL's host, lowercased, without a leading `www.`.
pub fn domain(url: &str) -> String {
    let host = |url: &str| Some(Url::parse(url).ok()?.host_str()?.to_lowercase());
    // Body text can hold a link without a scheme, such as `example.com:8080/a` or `//example.com`.
    let host = host(url)
        .or_else(|| host(&format!("http://{}", url.trim_start_matches('/'))))
        .unwrap_or_default();
    match host.strip_prefix("www.") {
        Some(rest) => rest.to_owned(),
        None => host,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domains_are_lowercase_hosts_without_www() {
        assert_eq!(domain("https://WWW.Example.com:8443/a?b#c"), "example.com");
        assert_eq!(domain("http://user@github.com/pull/123"), "github.com");
        assert_eq!(domain("example.org/page"), "example.org");
        assert_eq!(domain("www.example.org:8080/page"), "example.org");
        assert_eq!(domain("//Example.org/page"), "example.org");
    }
}
