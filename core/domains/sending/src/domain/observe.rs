//! Observation: which imported message is evidence for which operation.

use std::collections::HashSet;

use sm_ids::UnixMs;
use sm_message_store::SentMessage;
use unicode_normalization::UnicodeNormalization;

use crate::OperationId;

const BEFORE: UnixMs = 5_000;
const AFTER: UnixMs = 5 * 60_000;
/// An `attempting` operation submitted longer ago than this becomes `unknown`.
pub const TIMEOUT: UnixMs = 60_000;

/// `attempted_at − 5 s ..= attempted_at + 5 min`, clipped to `now`; `None` before it opens.
pub fn window(attempted_at: UnixMs, now: UnixMs) -> Option<(UnixMs, UnixMs)> {
    let (from, to) = (attempted_at - BEFORE, (attempted_at + AFTER).min(now));
    (from <= to).then_some((from, to))
}

pub fn timed_out(submitted_at: UnixMs, now: UnixMs) -> bool {
    now - submitted_at > TIMEOUT
}

/// One open operation of a conversation and the user's messages inside its window, oldest first.
pub struct Open<'a> {
    pub id: &'a OperationId,
    pub body: &'a str,
    /// The name of the file it sends instead of text.
    pub attachment: Option<&'a str>,
    pub messages: Vec<SentMessage>,
}

/// Operations oldest first: each takes the oldest message in its window with exactly its body,
/// and for a file with that one attachment alone, that neither an earlier operation nor `claimed`
/// holds. Messages stores a file's name decomposed whatever form it had, so names are compared
/// composed.
pub fn match_in_order<'a>(
    open: &[Open<'a>],
    claimed: &HashSet<String>,
) -> Vec<(&'a OperationId, String)> {
    let mut taken = claimed.clone();
    open.iter()
        .filter_map(|operation| {
            let message = operation.messages.iter().find(|message| {
                message.body == operation.body
                    && operation.attachment.is_none_or(|name| {
                        matches!(&message.attachments[..], [only] if only.nfc().eq(name.nfc()))
                    })
                    && !taken.contains(&message.guid)
            })?;
            taken.insert(message.guid.clone());
            Some((operation.id, message.guid.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(guid: &str, body: &str, sent_at: UnixMs) -> SentMessage {
        SentMessage {
            guid: guid.into(),
            body: body.into(),
            sent_at,
            attachments: Vec::new(),
        }
    }

    fn file(guid: &str, names: &[&str]) -> SentMessage {
        SentMessage {
            attachments: names.iter().map(|&name| name.to_owned()).collect(),
            ..sent(guid, "", 1)
        }
    }

    #[test]
    fn the_window_opens_5_s_before_and_closes_5_min_after_clipped_to_now() {
        assert_eq!(window(100_000, 200_000), Some((95_000, 200_000)));
        assert_eq!(window(100_000, 10_000_000), Some((95_000, 400_000)));
        assert_eq!(window(100_000, 90_000), None);
    }

    #[test]
    fn three_identical_sends_match_in_order() {
        let ids = ["a", "b", "c"].map(|id| OperationId(id.into()));
        let all = vec![
            sent("m1", "hi", 1),
            sent("m2", "hi", 2),
            sent("m3", "hi", 3),
        ];
        let open: Vec<Open> = ids
            .iter()
            .map(|id| Open {
                id,
                body: "hi",
                attachment: None,
                messages: all.clone(),
            })
            .collect();
        let matched = match_in_order(&open, &HashSet::new());
        assert_eq!(
            matched,
            [
                (&ids[0], "m1".into()),
                (&ids[1], "m2".into()),
                (&ids[2], "m3".into())
            ]
        );
    }

    #[test]
    fn claimed_or_different_messages_are_not_evidence() {
        let id = OperationId("a".into());
        let open = [Open {
            id: &id,
            body: "hi",
            attachment: None,
            messages: vec![
                sent("m1", "hi", 1),
                sent("m2", "hi!", 2),
                sent("m3", "hi", 3),
            ],
        }];
        let claimed = HashSet::from(["m1".to_owned()]);
        assert_eq!(match_in_order(&open, &claimed), [(&id, "m3".into())]);
        let none = [Open {
            id: &id,
            body: "hi",
            attachment: None,
            messages: vec![sent("m2", "hi!", 2)],
        }];
        assert!(match_in_order(&none, &HashSet::new()).is_empty());
    }

    #[test]
    fn a_file_matches_only_a_message_of_that_one_attachment_and_no_text() {
        let ids = ["a", "b"].map(|id| OperationId(id.into()));
        let messages = vec![
            file("m1", &[]),
            file("m2", &["b.png"]),
            file("m3", &["\u{e9}.png", "b.png"]),
            SentMessage {
                body: "look".into(),
                ..file("m4", &["\u{e9}.png"])
            },
            file("m5", &["e\u{301}.png"]),
            file("m6", &["\u{e9}.png"]),
        ];
        let open = ids.each_ref().map(|id| Open {
            id,
            body: "",
            attachment: Some("\u{e9}.png"),
            messages: messages.clone(),
        });
        assert_eq!(
            match_in_order(&open, &HashSet::new()),
            [(&ids[0], "m5".into()), (&ids[1], "m6".into())]
        );
    }

    #[test]
    fn submissions_time_out_after_60_s() {
        assert!(!timed_out(0, TIMEOUT));
        assert!(timed_out(0, TIMEOUT + 1));
    }
}
