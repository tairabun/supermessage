//! `imessage-database` types → [`crate::model`]; Apple time; content hashes.

use std::io::Cursor;

use imessage_database::{
    message_types::{
        edited::EditStatus,
        text_effects::text_effect::TextEffect,
        url::URLMessage,
        variants::{BalloonProvider, Tapback, TapbackAction, Variant},
    },
    plist,
    tables::messages::{
        Message,
        models::{BubbleComponent, GroupAction, Service as AppleService},
    },
    util::plist::parse_ns_keyed_archiver,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{
    RowError, Snapshot,
    model::{
        ChatRow, Content, DecodeErrorCode, DecodedAttachment, DecodedLink, DecodedRow, GroupEvent,
        Mention, ReactionKind, RowId, Sender, Service, UnixMs,
    },
};

/// 2001-01-01T00:00:00Z, Apple's epoch, in Unix milliseconds.
const APPLE_EPOCH_MS: UnixMs = 978_307_200_000;

/// Apple stores nanoseconds since 2001-01-01 UTC; nothing outside this crate sees Apple time.
pub(crate) fn unix_ms(apple_ns: i64) -> UnixMs {
    apple_ns / 1_000_000 + APPLE_EPOCH_MS
}

/// Apple writes 0 for an event that has not happened.
fn unix_ms_if_set(apple_ns: i64) -> Option<UnixMs> {
    (apple_ns != 0).then(|| unix_ms(apple_ns))
}

pub(crate) fn service(name: Option<&str>) -> Service {
    match AppleService::from_name(name) {
        AppleService::iMessage => Service::IMessage,
        AppleService::SMS => Service::Sms,
        AppleService::RCS => Service::Rcs,
        AppleService::Satellite => Service::Satellite,
        AppleService::Other(name) => Service::Other(name.into()),
        AppleService::Unknown => Service::Other(String::new()),
    }
}

/// SHA-256 over a canonical encoding: JSON of the fields in declaration order, with no maps or
/// floats, so equal values hash equally in every run.
fn hash(fields: &impl Serialize) -> [u8; 32] {
    Sha256::digest(serde_json::to_vec(fields).expect("model values serialize")).into()
}

pub(crate) fn chat_hash(chat: &ChatRow) -> [u8; 32] {
    hash(&(
        &chat.guid,
        &chat.service,
        &chat.identifier,
        &chat.display_name,
        chat.is_group,
        &chat.members,
        &chat.lookup_group,
    ))
}

pub(crate) fn row(db: &Snapshot, message: Message) -> Result<DecodedRow, RowError> {
    let rowid = RowId::from(message.rowid);
    // An edited or unsent row whose edit history does not decode could still show retracted text.
    if message.is_edited()
        && message.edited_parts.is_none()
        && db.has_value(rowid, "message_summary_info")?
    {
        return Err(DecodeErrorCode::Typedstream.into());
    }
    // Like the decoder, handle 0 is the user.
    let sender = match message.handle_id {
        Some(handle) if handle != 0 && !message.is_from_me() => {
            let handle = db.handle(handle.into())?;
            Sender::Handle {
                address: handle.address,
                service: handle.service,
            }
        }
        _ => Sender::Me,
    };
    let content = content(db, &message, &sender)?;
    let edited = message.edited_parts.as_ref().is_some_and(|edits| {
        edits
            .parts
            .iter()
            .any(|part| part.status == EditStatus::Edited)
    });
    let mut row = DecodedRow {
        rowid,
        membership: db.membership(rowid)?,
        service: service(message.service.as_deref()),
        sent_at: unix_ms(message.date),
        delivered_at: unix_ms_if_set(message.date_delivered),
        read_at: unix_ms_if_set(message.date_read),
        edited_at: edited.then(|| unix_ms(message.date_edited)),
        guid: message.guid,
        sender,
        content,
        hash: [0; 32],
    };
    row.hash = hash(&(
        &row.guid,
        &row.membership,
        &row.sender,
        &row.service,
        row.sent_at,
        row.delivered_at,
        row.read_at,
        row.edited_at,
        &row.content,
    ));
    Ok(row)
}

fn content(db: &Snapshot, message: &Message, sender: &Sender) -> Result<Content, RowError> {
    match message.variant() {
        Variant::Tapback(part, action, tapback) => return reaction(message, part, action, tapback),
        Variant::Normal | Variant::Edited | Variant::App(_) => {}
        // Polls, FaceTime, and unknown associations have no model variant yet.
        Variant::SharePlay | Variant::Vote | Variant::PollUpdate | Variant::Unknown(_) => {
            return Err(DecodeErrorCode::Other.into());
        }
    }
    if message.item_type != 0 {
        return group_event(db, message, sender).map(Content::GroupEvent);
    }
    let rowid = RowId::from(message.rowid);
    let unsent = message.is_fully_unsent();
    if !unsent && message.text.is_none() && db.has_value(rowid, "attributedBody")? {
        return Err(DecodeErrorCode::AttributedBody.into());
    }
    Ok(Content::Message {
        body: if unsent {
            None
        } else {
            visible(message.text.as_deref())
        },
        unsent,
        reply_to: message.thread_originator_guid.clone(),
        attachments: attachments(db, message)?,
        links: links(db, message)?,
        mentions: if unsent {
            Vec::new()
        } else {
            mentions(message)
        },
    })
}

fn reaction(
    message: &Message,
    part: usize,
    action: TapbackAction,
    tapback: Tapback,
) -> Result<Content, RowError> {
    let (_, target) = message
        .clean_associated_guid()
        .ok_or(DecodeErrorCode::Other)?;
    let (kind, emoji) = match tapback {
        Tapback::Loved => (ReactionKind::Love, None),
        Tapback::Liked => (ReactionKind::Like, None),
        Tapback::Disliked => (ReactionKind::Dislike, None),
        Tapback::Laughed => (ReactionKind::Laugh, None),
        Tapback::Emphasized => (ReactionKind::Emphasize, None),
        Tapback::Questioned => (ReactionKind::Question, None),
        Tapback::Emoji(emoji) => (ReactionKind::Emoji, emoji.map(str::to_owned)),
        Tapback::Sticker => (ReactionKind::Sticker, None),
    };
    Ok(Content::Reaction {
        target_guid: target.into(),
        target_part: part_number(part)?,
        kind,
        emoji,
        removed: action == TapbackAction::Removed,
    })
}

fn group_event(db: &Snapshot, message: &Message, sender: &Sender) -> Result<GroupEvent, RowError> {
    // The decoder only reports a rename to a name; a removed name has no title.
    if message.item_type == 2 {
        let name = message.group_title.clone().filter(|name| !name.is_empty());
        return Ok(GroupEvent::Renamed { name });
    }
    Ok(match message.group_action() {
        Some(GroupAction::ParticipantAdded(handle)) => GroupEvent::MemberAdded {
            address: db.handle(handle.into())?.address,
        },
        Some(GroupAction::ParticipantRemoved(handle)) => GroupEvent::MemberRemoved {
            address: db.handle(handle.into())?.address,
        },
        Some(GroupAction::ParticipantLeft) => GroupEvent::MemberLeft {
            address: match sender {
                Sender::Handle { address, .. } => address.clone(),
                Sender::Me => message.destination_caller_id.clone().unwrap_or_default(),
            },
        },
        Some(GroupAction::GroupIconChanged | GroupAction::GroupIconRemoved) => {
            GroupEvent::PhotoChanged
        }
        // Chat backgrounds, number changes, location sharing, kept audio: no model variant yet.
        _ => return Err(DecodeErrorCode::Other.into()),
    })
}

/// Whether a reader sees `c`: an attachment's or an app's placeholder is not shown.
fn shown(c: &char) -> bool {
    !matches!(c, '\u{FFFC}' | '\u{FFFD}')
}

/// The text a reader sees: attachment and app placeholders removed, `None` when nothing is left.
fn visible(text: Option<&str>) -> Option<String> {
    let text: String = text?.chars().filter(shown).collect();
    (!text.trim().is_empty()).then_some(text)
}

/// Each person the body mentions, placed in the text a reader sees: the decoder's ranges are
/// bytes of the whole text, placeholders included.
fn mentions(message: &Message) -> Vec<Mention> {
    let text = message.text.as_deref().unwrap_or_default();
    let at = |byte: usize| {
        let before = text.get(..byte)?.chars().filter(shown);
        u32::try_from(before.map(char::len_utf16).sum::<usize>()).ok()
    };
    let mut mentions = Vec::new();
    for component in &message.components {
        let BubbleComponent::Run(ranges) = component else {
            continue;
        };
        for range in ranges {
            let address = range.effects.iter().find_map(|effect| match effect {
                TextEffect::Mention(address) => Some(address),
                _ => None,
            });
            let Some(address) = address else { continue };
            if let (Some(start), Some(end)) = (at(range.start), at(range.end)) {
                mentions.push(Mention {
                    start,
                    end,
                    address: address.clone(),
                });
            }
        }
    }
    mentions
}

fn part_number(part: usize) -> Result<u16, RowError> {
    u16::try_from(part).map_err(|_| DecodeErrorCode::Other.into())
}

/// Each attachment's part is the body part that names its transfer GUID, else its ordinal.
fn attachments(db: &Snapshot, message: &Message) -> Result<Vec<DecodedAttachment>, RowError> {
    if !message.has_attachments() {
        return Ok(Vec::new());
    }
    let mut attachments = db.attachments(message.rowid.into())?;
    for (ordinal, attachment) in attachments.iter_mut().enumerate() {
        let named = message.components.iter().position(|component| {
            matches!(component, BubbleComponent::Run(ranges) if ranges.iter().any(|range| {
                range.attachment.as_ref().and_then(|meta| meta.guid.as_deref())
                    == Some(attachment.guid.as_str())
            }))
        });
        attachment.part = part_number(named.unwrap_or(ordinal))?;
    }
    Ok(attachments)
}

/// A URL preview's link from `payload_data`, else every link in the body text. A payload that is
/// not a keyed archive fails the row; an archive without link metadata is a preview Messages has
/// not fetched, so the row keeps its text and has no preview link.
fn links(db: &Snapshot, message: &Message) -> Result<Vec<DecodedLink>, RowError> {
    if message.is_url()
        && let Some(payload) = message.raw_payload_data(db.0)
    {
        let archive = plist::Value::from_reader(Cursor::new(payload))
            .ok()
            .and_then(|archive| parse_ns_keyed_archiver(&archive).ok())
            .ok_or(DecodeErrorCode::PayloadData)?;
        let preview = URLMessage::from_map(&archive).ok();
        return Ok(preview
            .and_then(|preview| {
                Some(DecodedLink {
                    part: 0,
                    url: preview.get_url()?.into(),
                    title: preview.title.map(str::to_owned),
                    site_name: preview.site_name.map(str::to_owned),
                })
            })
            .into_iter()
            .collect());
    }
    let mut links = Vec::new();
    for (part, component) in message.components.iter().enumerate() {
        let BubbleComponent::Run(ranges) = component else {
            continue;
        };
        for effect in ranges.iter().flat_map(|range| &range.effects) {
            if let TextEffect::Link(url) = effect {
                links.push(DecodedLink {
                    part: part_number(part)?,
                    url: url.clone(),
                    title: None,
                    site_name: None,
                });
            }
        }
    }
    Ok(links)
}
