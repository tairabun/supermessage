//! Decoding against synthetic fixtures. The typedstream and keyed-archive blobs in `fixtures/` were
//! written by Apple's own archivers (`fixtures/generate.swift`).

use std::{collections::BTreeSet, fs, path::Path};

use imessage_database::plist::{Dictionary, Uid, Value};
use rusqlite::{Connection, ErrorCode, OpenFlags, ToSql, params, types::Null};
use tempfile::TempDir;

use crate::{
    ChatDb, MessageRef, OPEN_FLAGS, Select,
    convert::unix_ms,
    fixture::{self, ADDRESS, CHAT, SENT_AT, apple_ns, guid},
    model::*,
};

const TEXT: &[u8] = include_bytes!("../fixtures/text.typedstream");
const WITH_ATTACHMENT: &[u8] = include_bytes!("../fixtures/attachment.typedstream");
const WITH_LINK: &[u8] = include_bytes!("../fixtures/link.typedstream");
const WITH_MENTION: &[u8] = include_bytes!("../fixtures/mention.typedstream");
const URL_PREVIEW: &[u8] = include_bytes!("../fixtures/url_preview.plist");
const URL_BALLOON: &str = "com.apple.messages.URLBalloonProvider";

struct Fixture {
    dir: TempDir,
    db: Connection,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let db = fixture::create(&dir.path().join("chat.db"));
        Fixture { dir, db }
    }

    /// A plain-text message from handle 1 in chat 1, with `columns` overridden.
    fn message(&self, rowid: i64, columns: &[(&str, &dyn ToSql)]) -> &Self {
        fixture::message(&self.db, rowid, &guid(rowid));
        for (column, value) in columns {
            self.db
                .execute(
                    &format!("UPDATE message SET {column} = ?1 WHERE ROWID = ?2"),
                    params![value, rowid],
                )
                .unwrap();
        }
        self
    }

    fn read<T>(&self, f: impl FnOnce(&crate::Snapshot) -> Result<T, crate::DbError>) -> T {
        ChatDb::open(&self.dir.path().join("chat.db"))
            .unwrap()
            .read(f)
            .unwrap()
    }

    fn batch(&self, rowids: &[i64]) -> Batch {
        self.read(|snapshot| snapshot.batch(&snapshot.rows(rowids)?))
    }

    fn decode(&self, rowid: i64) -> Result<DecodedRow, DecodeErrorCode> {
        let mut batch = self.batch(&[rowid]);
        match (batch.rows.pop(), batch.failures.pop()) {
            (Some(row), None) => Ok(row),
            (None, Some(failure)) => {
                assert_eq!((failure.rowid, failure.guid), (rowid, Some(guid(rowid))));
                Err(failure.code)
            }
            other => panic!("{other:?}"),
        }
    }

    fn content(&self, rowid: i64) -> Content {
        self.decode(rowid).unwrap().content
    }
}

fn message(body: Option<&str>) -> Content {
    Content::Message {
        body: body.map(str::to_owned),
        unsent: false,
        reply_to: None,
        attachments: vec![],
        links: vec![],
        mentions: vec![],
    }
}

fn binary_plist(value: Value) -> Vec<u8> {
    let mut bytes = Vec::new();
    value.to_writer_binary(&mut bytes).unwrap();
    bytes
}

/// `message_summary_info` for a one-part message, edited once or unsent.
fn summary(edited: bool) -> Vec<u8> {
    let mut root = Dictionary::new();
    let parts = Dictionary::from_iter([("0", Value::Dictionary(Dictionary::new()))]);
    root.insert("otr".into(), Value::Dictionary(parts));
    if edited {
        let event = Dictionary::from_iter([
            ("d", Value::Real(784_692_900.0)),
            ("t", Value::Data(TEXT.to_vec())),
        ]);
        let history = Value::Array(vec![Value::Dictionary(event)]);
        root.insert(
            "ec".into(),
            Value::Dictionary(Dictionary::from_iter([("0", history)])),
        );
    } else {
        root.insert("rp".into(), Value::Array(vec![Value::Integer(0.into())]));
    }
    binary_plist(Value::Dictionary(root))
}

#[test]
fn chat_db_opens_read_only() {
    assert!(OPEN_FLAGS.contains(OpenFlags::SQLITE_OPEN_READ_ONLY));
    assert!(
        !OPEN_FLAGS.intersects(OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE)
    );
    let fixture = Fixture::new();
    fixture.message(1, &[]);
    let db = ChatDb::open(&fixture.dir.path().join("chat.db")).unwrap();
    let write = db.connection.execute("DELETE FROM message", []);
    assert_eq!(
        write.unwrap_err().sqlite_error_code(),
        Some(ErrorCode::ReadOnly)
    );
}

#[test]
fn apple_time_converts_to_unix_milliseconds() {
    assert_eq!(unix_ms(0), 978_307_200_000, "Apple's epoch, 2001-01-01");
    assert_eq!(unix_ms(784_692_800_000_000_000), SENT_AT, "2025-11-13");
    assert_eq!(
        unix_ms(784_692_800_000_999_999),
        SENT_AT,
        "sub-millisecond truncates"
    );
    let fixture = Fixture::new();
    fixture.message(
        1,
        &[("date", &0), ("date_delivered", &apple_ns(SENT_AT + 5))],
    );
    let row = fixture.decode(1).unwrap();
    assert_eq!(row.sent_at, 978_307_200_000);
    assert_eq!(row.delivered_at, Some(SENT_AT + 5));
    assert_eq!(row.read_at, None, "0 means not read");
}

#[test]
fn plain_text_row_decodes_every_field() {
    let fixture = Fixture::new();
    fixture.message(1, &[("date_read", &apple_ns(SENT_AT + 9_000))]);
    let row = fixture.decode(1).unwrap();
    assert_eq!(row.rowid, 1);
    assert_eq!(row.guid, guid(1));
    assert_eq!(row.membership, Membership::Chats(vec![CHAT.into()]));
    assert_eq!(
        row.sender,
        Sender::Handle {
            address: ADDRESS.into(),
            service: Service::IMessage
        }
    );
    assert_eq!(row.service, Service::IMessage);
    assert_eq!(row.sent_at, SENT_AT + 1000);
    assert_eq!(row.read_at, Some(SENT_AT + 9_000));
    assert_eq!(row.edited_at, None);
    assert_eq!(row.content, message(Some("message 1")));
}

#[test]
fn sender_is_me_for_sent_rows_and_services_map() {
    let fixture = Fixture::new();
    fixture
        .message(1, &[("is_from_me", &1), ("service", &"SMS")])
        .message(2, &[("service", &"RCS")])
        .message(3, &[("service", &"iMessageLite")])
        .message(4, &[("service", &"Pager")]);
    let row = fixture.decode(1).unwrap();
    assert_eq!((row.sender, row.service), (Sender::Me, Service::Sms));
    assert_eq!(fixture.decode(2).unwrap().service, Service::Rcs);
    assert_eq!(fixture.decode(3).unwrap().service, Service::Satellite);
    assert_eq!(
        fixture.decode(4).unwrap().service,
        Service::Other("Pager".into())
    );
}

#[test]
fn attributed_body_decodes_through_typedstream() {
    let fixture = Fixture::new();
    fixture.message(1, &[("text", &Null), ("attributedBody", &TEXT)]);
    assert_eq!(fixture.content(1), message(Some("Hello from typedstream")));
}

#[test]
fn mentions_are_placed_in_the_visible_text_in_utf16() {
    let fixture = Fixture::new();
    fixture.message(1, &[("text", &Null), ("attributedBody", &WITH_MENTION)]);
    let Content::Message { body, mentions, .. } = fixture.content(1) else {
        panic!("not a message")
    };
    // The attachment's placeholder before the text is not shown, and "é" and the emoji are one
    // and two UTF-16 units whatever their bytes.
    assert_eq!(body.as_deref(), Some("Héy 👋 Alex, look"));
    let mention = Mention {
        start: 7,
        end: 11,
        address: ADDRESS.into(),
    };
    assert_eq!(mentions, [mention]);
    let utf16: Vec<u16> = body.unwrap().encode_utf16().collect();
    assert_eq!(String::from_utf16_lossy(&utf16[7..11]), "Alex");
    // Unsent, it mentions no one, whatever its row still holds.
    fixture
        .db
        .execute(
            "UPDATE message SET date_edited = 1, message_summary_info = ?1",
            [summary(false)],
        )
        .unwrap();
    assert!(matches!(
        fixture.content(1),
        Content::Message { unsent: true, mentions, .. } if mentions.is_empty()
    ));
}

#[test]
fn corrupt_attributed_body_is_a_failure_not_an_empty_message() {
    let fixture = Fixture::new();
    fixture.message(
        1,
        &[
            ("text", &Null),
            ("attributedBody", &b"\x04\x0bnot a stream".as_slice()),
        ],
    );
    assert_eq!(fixture.decode(1), Err(DecodeErrorCode::AttributedBody));
}

#[test]
fn attachments_take_their_body_part_and_availability() {
    let fixture = Fixture::new();
    let photo = fixture.dir.path().join("IMG_0001.HEIC");
    fs::write(&photo, b"heic").unwrap();
    let gone = fixture.dir.path().join("gone.pdf");
    let pending = fixture.dir.path().join("pending.mov");
    fixture.message(1, &[("text", &Null), ("attributedBody", &WITH_ATTACHMENT)]);
    for (rowid, guid, path, state) in [
        (1, "at_0_photo", &photo, 5),
        (2, "at_1_gone", &gone, 5),
        (3, "at_2_pending", &pending, 0),
    ] {
        fixture
            .db
            .execute(
                "INSERT INTO attachment (ROWID, guid, filename, mime_type, uti, transfer_name,
                     total_bytes, transfer_state)
                 VALUES (?1, ?2, ?3, 'image/heic', 'public.heic', ?4, 4, ?5)",
                params![rowid, guid, path.to_str(), format!("file {rowid}"), state],
            )
            .unwrap();
        fixture
            .db
            .execute(
                "INSERT INTO message_attachment_join VALUES (1, ?1)",
                [rowid],
            )
            .unwrap();
    }
    let Content::Message {
        body, attachments, ..
    } = fixture.content(1)
    else {
        panic!("not a message")
    };
    assert_eq!(body.as_deref(), Some("Look at this"));
    let summary: Vec<_> = attachments
        .iter()
        .map(|a| (a.guid.as_str(), a.part, a.availability))
        .collect();
    assert_eq!(
        summary,
        [
            ("at_0_photo", 0, Availability::Available),
            ("at_1_gone", 1, Availability::Missing),
            ("at_2_pending", 2, Availability::NotDownloaded),
        ]
    );
    assert_eq!(
        attachments[0],
        DecodedAttachment {
            guid: "at_0_photo".into(),
            part: 0,
            name: Some("file 1".into()),
            mime_type: Some("image/heic".into()),
            uti: Some("public.heic".into()),
            total_bytes: Some(4),
            path: Some(photo.clone()),
            availability: Availability::Available,
        }
    );
    let pending_lookup = |path: &Path| fixture.read(|snapshot| snapshot.attachment_pending(path));
    assert!(pending_lookup(&pending));
    assert!(!pending_lookup(&gone));
}

#[test]
fn links_come_from_url_previews_and_body_text() {
    let fixture = Fixture::new();
    fixture
        .message(1, &[("text", &Null), ("attributedBody", &WITH_LINK)])
        .message(
            2,
            &[
                ("text", &"https://example.com/page"),
                ("balloon_bundle_id", &URL_BALLOON),
                ("payload_data", &URL_PREVIEW),
            ],
        )
        .message(
            3,
            &[
                ("balloon_bundle_id", &URL_BALLOON),
                ("payload_data", &b"garbage".as_slice()),
            ],
        );
    let Content::Message { body, links, .. } = fixture.content(1) else {
        panic!("not a message")
    };
    assert_eq!(body.as_deref(), Some("see https://example.com/a"));
    assert_eq!(
        links,
        [DecodedLink {
            part: 0,
            url: "https://example.com/a".into(),
            title: None,
            site_name: None
        }]
    );
    let Content::Message { links, .. } = fixture.content(2) else {
        panic!("not a message")
    };
    assert_eq!(
        links,
        [DecodedLink {
            part: 0,
            url: "https://example.com/page".into(),
            title: Some("Example page".into()),
            site_name: Some("Example".into())
        }]
    );
    assert_eq!(fixture.decode(3), Err(DecodeErrorCode::PayloadData));
}

#[test]
fn a_preview_without_link_metadata_keeps_the_row_and_its_text() {
    // An NSKeyedArchiver archive of an empty NSDictionary: valid, but no `richLinkMetadata`.
    let class = Dictionary::from_iter([
        ("$classname", Value::String("NSDictionary".into())),
        (
            "$classes",
            Value::Array(vec![Value::String("NSDictionary".into())]),
        ),
    ]);
    let root = Dictionary::from_iter([
        ("NS.keys", Value::Array(vec![])),
        ("NS.objects", Value::Array(vec![])),
        ("$class", Value::Uid(Uid::new(2))),
    ]);
    let archive = binary_plist(Value::Dictionary(Dictionary::from_iter([
        ("$archiver", Value::String("NSKeyedArchiver".into())),
        ("$version", Value::Integer(100_000.into())),
        (
            "$top",
            Value::Dictionary(Dictionary::from_iter([("root", Value::Uid(Uid::new(1)))])),
        ),
        (
            "$objects",
            Value::Array(vec![
                Value::String("$null".into()),
                Value::Dictionary(root),
                Value::Dictionary(class),
            ]),
        ),
    ])));
    let fixture = Fixture::new();
    fixture.message(
        1,
        &[
            ("text", &"https://example.com/page"),
            ("balloon_bundle_id", &URL_BALLOON),
            ("payload_data", &archive),
        ],
    );
    assert_eq!(
        fixture.content(1),
        message(Some("https://example.com/page"))
    );
}

#[test]
fn replies_edits_and_unsends_decode() {
    let fixture = Fixture::new();
    let edited_at = apple_ns(SENT_AT + 60_000);
    fixture
        .message(
            1,
            &[
                ("thread_originator_guid", &guid(9)),
                ("thread_originator_part", &"0:0:5"),
            ],
        )
        .message(
            2,
            &[
                ("text", &Null),
                ("attributedBody", &TEXT),
                ("date_edited", &edited_at),
                ("message_summary_info", &summary(true)),
            ],
        )
        .message(
            3,
            &[
                ("text", &Null),
                ("date_edited", &edited_at),
                ("message_summary_info", &summary(false)),
            ],
        )
        .message(
            4,
            &[
                ("date_edited", &edited_at),
                ("message_summary_info", &b"bad".as_slice()),
            ],
        );
    let Content::Message { reply_to, .. } = fixture.content(1) else {
        panic!("not a message")
    };
    assert_eq!(reply_to, Some(guid(9)));
    let edited = fixture.decode(2).unwrap();
    assert_eq!(edited.edited_at, Some(SENT_AT + 60_000));
    assert_eq!(edited.content, message(Some("Hello from typedstream")));
    let unsent = fixture.decode(3).unwrap();
    assert_eq!(unsent.edited_at, None, "an unsend is not an edit");
    assert_eq!(
        unsent.content,
        Content::Message {
            body: None,
            unsent: true,
            reply_to: None,
            attachments: vec![],
            links: vec![],
            mentions: vec![]
        }
    );
    assert_eq!(fixture.decode(4), Err(DecodeErrorCode::Typedstream));
}

#[test]
fn reactions_decode_kind_target_and_removal() {
    let fixture = Fixture::new();
    let target = format!("p:1/{}", guid(1));
    fixture
        .message(1, &[])
        .message(
            2,
            &[
                ("associated_message_type", &2000),
                ("associated_message_guid", &target),
            ],
        )
        .message(
            3,
            &[
                ("associated_message_type", &3001),
                ("associated_message_guid", &guid(1)),
            ],
        )
        .message(
            4,
            &[
                ("associated_message_type", &2006),
                ("associated_message_guid", &target),
                ("associated_message_emoji", &"🔥"),
            ],
        )
        .message(
            5,
            &[
                ("associated_message_type", &1000),
                ("associated_message_guid", &target),
            ],
        )
        .message(
            6,
            &[
                ("associated_message_type", &4000),
                ("associated_message_guid", &guid(1)),
            ],
        );
    let reaction = |kind, target_part, emoji: Option<&str>, removed| Content::Reaction {
        target_guid: guid(1),
        target_part,
        kind,
        emoji: emoji.map(str::to_owned),
        removed,
    };
    assert_eq!(
        fixture.content(2),
        reaction(ReactionKind::Love, 1, None, false)
    );
    assert_eq!(
        fixture.content(3),
        reaction(ReactionKind::Like, 0, None, true)
    );
    assert_eq!(
        fixture.content(4),
        reaction(ReactionKind::Emoji, 1, Some("🔥"), false)
    );
    assert_eq!(
        fixture.content(5),
        reaction(ReactionKind::Sticker, 1, None, false)
    );
    assert_eq!(
        fixture.decode(6),
        Err(DecodeErrorCode::Other),
        "poll votes have no model variant"
    );
}

#[test]
fn group_events_decode() {
    let fixture = Fixture::new();
    fixture
        .db
        .execute(
            "INSERT INTO handle (ROWID, id, service) VALUES (2, 'friend@example.com', 'iMessage')",
            [],
        )
        .unwrap();
    fixture
        .message(1, &[("item_type", &2), ("group_title", &"Trip")])
        .message(2, &[("item_type", &2)])
        .message(3, &[("item_type", &1), ("other_handle", &2)])
        .message(
            4,
            &[
                ("item_type", &1),
                ("group_action_type", &1),
                ("other_handle", &2),
            ],
        )
        .message(5, &[("item_type", &3)])
        .message(6, &[("item_type", &3), ("group_action_type", &1)])
        .message(7, &[("item_type", &3), ("group_action_type", &4)]);
    let events: Vec<_> = (1..=6).map(|rowid| fixture.content(rowid)).collect();
    assert_eq!(
        events,
        [
            GroupEvent::Renamed {
                name: Some("Trip".into())
            },
            GroupEvent::Renamed { name: None },
            GroupEvent::MemberAdded {
                address: "friend@example.com".into()
            },
            GroupEvent::MemberRemoved {
                address: "friend@example.com".into()
            },
            GroupEvent::MemberLeft {
                address: ADDRESS.into()
            },
            GroupEvent::PhotoChanged,
        ]
        .map(Content::GroupEvent)
    );
    assert_eq!(
        fixture.decode(7),
        Err(DecodeErrorCode::Other),
        "chat backgrounds have no variant"
    );
}

#[test]
fn membership_comes_from_the_join_tables() {
    let fixture = Fixture::new();
    fixture.message(1, &[]).message(2, &[]).message(3, &[]);
    fixture
        .db
        .execute_batch(
            "DELETE FROM chat_message_join WHERE message_id IN (2, 3);
             INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (1, 2);",
        )
        .unwrap();
    let batch = fixture.batch(&[1, 2, 3]);
    let memberships: Vec<_> = batch.rows.iter().map(|row| &row.membership).collect();
    assert_eq!(
        memberships,
        [
            &Membership::Chats(vec![CHAT.into()]),
            &Membership::RecentlyDeleted(vec![CHAT.into()]),
            &Membership::Orphaned,
        ]
    );
    assert_eq!(
        batch
            .chats
            .iter()
            .map(|chat| chat.guid.as_str())
            .collect::<Vec<_>>(),
        [CHAT]
    );
}

#[test]
fn rows_that_do_not_decode_are_failures_with_their_number() {
    let fixture = Fixture::new();
    fixture
        .message(1, &[("date", &Null)])
        .message(2, &[("handle_id", &77)])
        .message(3, &[]);
    let batch = fixture.batch(&[1, 2, 3]);
    assert_eq!(
        batch.rows.iter().map(|row| row.rowid).collect::<Vec<_>>(),
        [3]
    );
    assert_eq!(
        batch.failures,
        [1, 2].map(|rowid| DecodeFailure {
            rowid,
            guid: Some(guid(rowid)),
            code: DecodeErrorCode::MissingColumnValue
        })
    );
    let inventory = fixture.read(|snapshot| snapshot.inventory(&snapshot.rows(&[1, 2, 3])?));
    assert_eq!(inventory.failures, batch.failures);
    assert_eq!(
        inventory.entries,
        [InventoryEntry {
            rowid: 3,
            guid: guid(3),
            hash: batch.rows[0].hash
        }]
    );
}

#[test]
fn hashes_are_stable_and_cover_every_field() {
    let rows = || {
        let fixture = Fixture::new();
        fixture.message(1, &[]);
        let first = fixture.decode(1).unwrap();
        fixture
            .db
            .execute("UPDATE message SET date_read = 1 WHERE ROWID = 1", [])
            .unwrap();
        (
            first,
            fixture.decode(1).unwrap(),
            fixture.read(|s| s.chats(None)),
        )
    };
    let (row, read, chats) = rows();
    assert_eq!(
        rows().0.hash,
        row.hash,
        "equal rows hash equally in separate files"
    );
    assert_ne!(read.hash, row.hash, "a read receipt changes the hash");
    // Pinned so a change to the canonical encoding cannot pass unnoticed: it would re-update
    // every stored row.
    let hex = |hash: [u8; 32]| hash.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(
        hex(row.hash),
        "afeb2e63746d84018f2b5c844a7b53c7d7239793669b8542993aaddd8a0841ba"
    );
    assert_eq!(
        hex(chats[0].hash),
        "f62984f78e8eeac51f1cb7b6cea28391e37decedc0b4d22bbb7c01b36b1a6a33"
    );
}

#[test]
fn chats_carry_members_names_and_lookup_groups() {
    let fixture = Fixture::new();
    fixture
        .db
        .execute_batch(
            "INSERT INTO handle (ROWID, id, service) VALUES (2, 'friend@example.com', 'iMessage');
             INSERT INTO handle (ROWID, id, service) VALUES (3, '+15555550101', 'SMS');
             INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name, display_name)
                 VALUES (2, 'iMessage;+;chat100', 43, 'chat100', 'iMessage', 'Trip'),
                        (3, 'SMS;-;+15555550101', 45, '+15555550101', 'SMS', NULL);
             INSERT INTO chat_handle_join VALUES (2, 2), (2, 1), (3, 3);
             INSERT INTO chat_lookup (identifier, domain, chat) VALUES
                 ('+15555550101', 'phone', 1), ('+15555550101', 'phone', 3);",
        )
        .unwrap();
    let chats = fixture.read(|snapshot| snapshot.chats(None));
    let summary: Vec<_> = chats
        .iter()
        .map(|c| {
            let members: Vec<_> = c.members.iter().map(|m| m.address.as_str()).collect();
            (
                c.guid.as_str(),
                c.display_name.as_deref(),
                c.is_group,
                members,
                c.lookup_group.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (
                "SMS;-;+15555550101",
                None,
                false,
                vec![ADDRESS],
                Some("SMS;-;+15555550101")
            ),
            (
                "iMessage;+;chat100",
                Some("Trip"),
                true,
                vec![ADDRESS, "friend@example.com"],
                None
            ),
            (CHAT, None, false, vec![ADDRESS], Some("SMS;-;+15555550101")),
        ]
    );
    assert_eq!(chats[0].service, Service::Sms);
    assert_eq!(chats[0].identifier, "+15555550101");
    let only = BTreeSet::from(["iMessage;+;chat100"]);
    let filtered = fixture.read(|snapshot| snapshot.chats(Some(&only)));
    assert_eq!(filtered, [chats[1].clone()]);
}

#[test]
fn a_missing_chat_lookup_table_means_no_lookup_groups() {
    let fixture = Fixture::new();
    fixture.message(1, &[]);
    fixture.db.execute_batch("DROP TABLE chat_lookup").unwrap();
    let batch = fixture.batch(&[1]);
    assert_eq!(batch.rows.len(), 1);
    assert_eq!(batch.chats.len(), 1);
    assert_eq!(batch.chats[0].lookup_group, None);
}

#[test]
fn selects_list_rows_in_order_with_limits() {
    let fixture = Fixture::new();
    for rowid in [2, 3, 7, 9] {
        fixture.message(rowid, &[]);
    }
    let rowids = |refs: Vec<MessageRef>| refs.into_iter().map(|r| r.rowid).collect::<Vec<_>>();
    fixture.read(|snapshot| {
        assert_eq!(rowids(snapshot.messages(Select::After(2), 2)?), [3, 7]);
        assert_eq!(rowids(snapshot.messages(Select::Before(9), 2)?), [7, 3]);
        assert_eq!(rowids(snapshot.messages(Select::Range(3, 8), 5)?), [3, 7]);
        assert_eq!(rowids(snapshot.rows(&[9, 4, 2, 9])?), [2, 9]);
        assert_eq!(snapshot.bounds()?, Some((2, 9)));
        assert_eq!(snapshot.message_counter()?, 9);
        Ok(())
    });
}
