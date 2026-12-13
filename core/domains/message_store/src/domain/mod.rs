//! Pure rules: no I/O.

pub mod apply;
pub mod merge;
pub mod reactions;

use std::collections::BTreeSet;

use sm_source::model::ReactionKind;

/// Whether `members` are exactly `wanted`, each one person's address ([`sm_contacts::same`])
/// matched once.
pub fn same_people(members: &BTreeSet<String>, wanted: &BTreeSet<String>) -> bool {
    let mut left: Vec<&String> = wanted.iter().collect();
    members.len() == wanted.len()
        && members.iter().all(|member| {
            let found = left
                .iter()
                .position(|address| sm_contacts::same(member, address));
            found.map(|index| left.swap_remove(index)).is_some()
        })
}

/// The type of the recordings Messages makes: a message holding one is an audio message.
pub const AUDIO_MESSAGE_UTI: &str = "com.apple.coreaudio-format";
/// What the sidebar says of an audio message, as Messages does.
pub const AUDIO_MESSAGE_PREVIEW: &str = "1 Audio Message";

/// The first 140 characters of a body, for sidebar previews and reply quotes.
pub fn preview(body: &str) -> String {
    body.chars().take(140).collect()
}

/// What a tapback is on, as Messages names it: the kind of file at the part it is on (`at_part`,
/// a MIME type or else a UTI), else the message's text in quotes, else the kind of its first file.
pub fn tapback_target(body: Option<&str>, at_part: Option<&str>, first: Option<&str>) -> String {
    let file = |kind: &str| match kind.split('/').next() {
        Some("image") => "an image",
        Some("video") => "a movie",
        Some("audio") | Some(AUDIO_MESSAGE_UTI) => "an audio message",
        _ => "an attachment",
    };
    match (at_part, body) {
        (Some(kind), _) => file(kind).into(),
        (None, Some(body)) => format!("“{body}”"),
        (None, None) => first.map_or("a message", file).into(),
    }
}

/// What the sidebar says of a tapback that is a conversation's latest activity, in Messages'
/// words: who did it ("You", or `sender`), what they did, an add or a removal, and to what.
pub fn tapback_preview(
    sender: Option<&str>,
    kind: ReactionKind,
    emoji: Option<&str>,
    active: bool,
    target: &str,
) -> String {
    let did = match (kind, active) {
        (ReactionKind::Love, true) => "loved",
        (ReactionKind::Like, true) => "liked",
        (ReactionKind::Dislike, true) => "disliked",
        (ReactionKind::Laugh, true) => "laughed at",
        (ReactionKind::Emphasize, true) => "emphasized",
        (ReactionKind::Question, true) => "questioned",
        (ReactionKind::Emoji, true) => "reacted",
        (ReactionKind::Sticker, true) => "reacted with a sticker to",
        (ReactionKind::Love, false) => "removed a heart from",
        (ReactionKind::Like, false) => "removed a like from",
        (ReactionKind::Dislike, false) => "removed a dislike from",
        (ReactionKind::Laugh, false) => "removed a laugh from",
        (ReactionKind::Emphasize, false) => "removed an exclamation from",
        (ReactionKind::Question, false) => "removed a question mark from",
        (ReactionKind::Emoji, false) => "removed",
        (ReactionKind::Sticker, false) => "removed a sticker from",
    };
    // An emoji is named between the two halves of what was done with it: "reacted 👍 to".
    let to = if active { "to" } else { "from" };
    let emoji = emoji.map_or_else(String::new, |emoji| format!(" {emoji} {to}"));
    preview(&format!(
        "{} {did}{emoji} {target}",
        sender.unwrap_or("You")
    ))
}

/// A conversation's title, the rule search's `conversations` also applies: the newest group name,
/// else each distinct member label (contact name, else address) in participant order, joined ", ".
pub fn title<'a>(group_name: Option<&str>, labels: impl IntoIterator<Item = &'a str>) -> String {
    if let Some(name) = group_name {
        return name.to_owned();
    }
    let mut seen = Vec::new();
    for label in labels {
        if !seen.contains(&label) {
            seen.push(label);
        }
    }
    seen.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_prefer_the_group_name_then_distinct_labels() {
        assert_eq!(title(Some("Trip"), ["Alex"]), "Trip");
        assert_eq!(
            title(None, ["Alex Kim", "Alex Kim", "+15550003"]),
            "Alex Kim, +15550003"
        );
        assert_eq!(preview(&"é".repeat(200)).chars().count(), 140);
    }

    #[test]
    fn a_tapback_is_worded_as_messages_words_it() {
        let says =
            |sender, kind, emoji, active| tapback_preview(sender, kind, emoji, active, "“ok”");
        assert_eq!(
            says(Some("Alisa"), ReactionKind::Love, None, true),
            "Alisa loved “ok”"
        );
        assert_eq!(
            says(None, ReactionKind::Laugh, None, true),
            "You laughed at “ok”"
        );
        assert_eq!(
            says(None, ReactionKind::Emoji, Some("👍"), true),
            "You reacted 👍 to “ok”"
        );
        assert_eq!(
            says(None, ReactionKind::Emoji, Some("👍"), false),
            "You removed 👍 from “ok”"
        );
        assert_eq!(
            says(Some("Alisa"), ReactionKind::Emphasize, None, false),
            "Alisa removed an exclamation from “ok”"
        );
        // What it is on: the file at its part, else the text, else the message's first file.
        assert_eq!(
            tapback_target(Some("hi"), Some("image/heic"), None),
            "an image"
        );
        assert_eq!(
            tapback_target(Some("hi"), None, Some("video/quicktime")),
            "“hi”"
        );
        assert_eq!(
            tapback_target(None, None, Some("video/quicktime")),
            "a movie"
        );
        assert_eq!(
            tapback_target(None, Some(AUDIO_MESSAGE_UTI), None),
            "an audio message"
        );
        assert_eq!(
            tapback_target(None, None, Some("application/pdf")),
            "an attachment"
        );
        assert_eq!(tapback_target(None, None, None), "a message");
        let long = tapback_preview(None, ReactionKind::Like, None, true, &"é".repeat(200));
        assert_eq!(long.chars().count(), 140);
    }
}
