//! Pure rules: continuity, required columns, schema fingerprint.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};
use sm_imessage_db::{MessageRef, model::RowId};

use crate::{Anchor, Continuity, SchemaFingerprint};

/// Every `table.column` the reads depend on. Without one, rows would decode with defaults instead
/// of their content, so its absence is `UnsupportedSchema`, never an empty or partial history.
const REQUIRED_COLUMNS: &[&str] = &[
    "attachment.filename",
    "attachment.guid",
    "attachment.mime_type",
    "attachment.total_bytes",
    "attachment.transfer_name",
    "attachment.transfer_state",
    "attachment.uti",
    "chat.chat_identifier",
    "chat.display_name",
    "chat.guid",
    "chat.service_name",
    "chat.style",
    "chat_handle_join.chat_id",
    "chat_handle_join.handle_id",
    "chat_message_join.chat_id",
    "chat_message_join.message_id",
    "chat_recoverable_message_join.chat_id",
    "chat_recoverable_message_join.message_id",
    "handle.id",
    "handle.service",
    "message.associated_message_emoji",
    "message.associated_message_guid",
    "message.associated_message_type",
    "message.attributedBody",
    "message.balloon_bundle_id",
    "message.date",
    "message.date_delivered",
    "message.date_edited",
    "message.date_read",
    "message.destination_caller_id",
    "message.group_action_type",
    "message.group_title",
    "message.guid",
    "message.handle_id",
    "message.is_finished",
    "message.is_from_me",
    "message.is_read",
    "message.is_system_message",
    "message.item_type",
    "message.message_summary_info",
    "message.other_handle",
    "message.payload_data",
    "message.service",
    "message.text",
    "message.thread_originator_guid",
    "message_attachment_join.attachment_id",
    "message_attachment_join.message_id",
    "sqlite_sequence.name",
    "sqlite_sequence.seq",
];

/// The required columns absent from `columns`; SQLite names are case-insensitive.
pub(crate) fn missing_columns(columns: &[String]) -> Vec<String> {
    let present: BTreeSet<String> = columns.iter().map(|c| c.to_lowercase()).collect();
    REQUIRED_COLUMNS
        .iter()
        .filter(|column| !present.contains(&column.to_lowercase()))
        .map(|column| column.to_string())
        .collect()
}

/// Hex SHA-256 of the sorted `table.column` names.
pub(crate) fn fingerprint(columns: &[String]) -> SchemaFingerprint {
    let sorted: BTreeSet<&str> = columns.iter().map(String::as_str).collect();
    let digest = Sha256::digest(sorted.into_iter().collect::<Vec<_>>().join("\n"));
    SchemaFingerprint(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The first matching rule of the continuity table. `counter` is the file's `message` sequence and
/// `found` the anchor rows that exist in it.
pub(crate) fn continuity(anchors: &[Anchor], counter: RowId, found: &[MessageRef]) -> Continuity {
    // `anchors[0]` is the newest by contract; the maximum is the same row and needs no trust.
    let Some(newest) = anchors.iter().map(|anchor| anchor.rowid).max() else {
        return Continuity::Same;
    };
    let same_guid = |found: &MessageRef| {
        anchors
            .iter()
            .any(|anchor| anchor.rowid == found.rowid && found.guid.as_ref() == Some(&anchor.guid))
    };
    // Rules 1 and 2, then 3 (some anchor row exists, all with their GUIDs) and 4 (none exists).
    if counter < newest || found.iter().any(|found| !same_guid(found)) || found.is_empty() {
        Continuity::Replaced
    } else {
        Continuity::Same
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(rowid: RowId, guid: &str) -> Anchor {
        Anchor {
            rowid,
            guid: guid.into(),
        }
    }

    fn found(rowid: RowId, guid: &str) -> MessageRef {
        MessageRef {
            rowid,
            guid: Some(guid.into()),
        }
    }

    #[test]
    fn continuity_applies_the_first_matching_rule() {
        let anchors = [anchor(10, "a"), anchor(4, "b")];
        let cases = [
            // 1: the counter is below the newest anchor, even though every anchor matches.
            (9, vec![found(10, "a"), found(4, "b")], Continuity::Replaced),
            // 2: one anchor row holds another GUID, even though another matches.
            (
                10,
                vec![found(10, "x"), found(4, "b")],
                Continuity::Replaced,
            ),
            // 3: the newest message was deleted; an older anchor still matches.
            (10, vec![found(4, "b")], Continuity::Same),
            (12, vec![found(10, "a"), found(4, "b")], Continuity::Same),
            // 4: every anchor row is missing.
            (10, vec![], Continuity::Replaced),
        ];
        for (counter, rows, expected) in cases {
            assert_eq!(continuity(&anchors, counter, &rows), expected, "{rows:?}");
        }
        let reversed = [anchor(4, "b"), anchor(10, "a")];
        let restored = [found(10, "a"), found(4, "b")];
        assert_eq!(continuity(&reversed, 9, &restored), Continuity::Replaced);
        let unreadable_guid = MessageRef {
            rowid: 4,
            guid: None,
        };
        assert_eq!(
            continuity(&anchors, 10, &[unreadable_guid]),
            Continuity::Replaced
        );
        assert_eq!(continuity(&[], 0, &[]), Continuity::Same);
    }

    #[test]
    fn missing_columns_ignore_case_and_extra_columns() {
        let mut columns: Vec<String> = REQUIRED_COLUMNS.iter().map(|c| c.to_uppercase()).collect();
        columns.push("message.ck_sync_state".into());
        assert!(missing_columns(&columns).is_empty());
        columns.retain(|c| c != "MESSAGE.TEXT");
        assert_eq!(missing_columns(&columns), ["message.text"]);
    }

    #[test]
    fn fingerprint_ignores_column_order() {
        let a = fingerprint(&["message.text".into(), "chat.guid".into()]);
        let b = fingerprint(&["chat.guid".into(), "message.text".into()]);
        assert_eq!(a, b);
        assert_eq!(a.0.len(), 64);
        assert_ne!(a, fingerprint(&["chat.guid".into()]));
    }
}
