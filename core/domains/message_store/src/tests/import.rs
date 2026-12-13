//! Each step of the import schedule.

use rusqlite::types::Null;
use sm_imessage_db::fixture::{SENT_AT, apple_ns, guid};
use sm_source::model::{GroupEvent, Mention, ReactionKind, Service};

use sm_search::{SearchError, SearchRequest, Sort};

use super::*;
use crate::{HistoryProgress, MessageState, service};

const WITH_LINK: &[u8] =
    include_bytes!("../../../../integrations/imessage_db/fixtures/link.typedstream");
const WITH_MENTION: &[u8] =
    include_bytes!("../../../../integrations/imessage_db/fixtures/mention.typedstream");
const URL_PREVIEW: &[u8] =
    include_bytes!("../../../../integrations/imessage_db/fixtures/url_preview.plist");

#[test]
fn a_new_generation_starts_at_the_newest_row_and_imports_it_first() {
    let h = Harness::new(1..=3);
    service::open(&h.store.0, NOW).unwrap();
    let generation = h.generation();
    assert_eq!(
        (
            generation.live_cursor,
            generation.history_start,
            generation.history_cursor
        ),
        (3, 3, 4)
    );
    let anchors = h.db.read(|tx| store::anchors(tx, generation.id)).unwrap();
    assert_eq!(
        (anchors[0].rowid, anchors[0].guid.as_str()),
        (3, guid(3).as_str())
    );

    service::backfill(&h.store.0, NOW).unwrap();
    assert_eq!(
        h.rowids(),
        [1, 2, 3],
        "the first batch includes the newest row"
    );
    assert!(h.generation().history_completed_at.is_some());
}

#[test]
fn refresh_reads_until_done_and_backfill_walks_history_in_batches() {
    let h = Harness::new(1..=1200);
    service::open(&h.store.0, NOW).unwrap();
    let h = h.messages(1201..=3500);
    service::refresh(&h.store.0, &StopToken::default(), NOW).unwrap();
    assert_eq!(h.generation().live_cursor, 3500);
    assert_eq!(h.rowids(), (1201..=3500).collect::<Vec<_>>());

    service::backfill(&h.store.0, NOW).unwrap();
    assert_eq!(h.generation().history_cursor, 201);
    assert_eq!(
        h.store.coverage().unwrap().history,
        HistoryProgress::Running {
            done_rows: 1000,
            total_rows: 1200
        }
    );
    service::backfill(&h.store.0, NOW).unwrap();
    assert_eq!(h.rowids().len(), 3500);
    assert_eq!(
        h.store.coverage().unwrap().history,
        HistoryProgress::Complete { at: NOW }
    );
}

#[test]
fn a_crash_between_transactions_resumes_without_duplicates_or_gaps() {
    let mut h = Harness::new(1..=2500);
    service::open(&h.store.0, NOW).unwrap();
    service::backfill(&h.store.0, NOW).unwrap();
    assert_eq!(h.rowids().len(), 1000);
    // The process dies here; a new launch continues from the committed cursors.
    h.relaunch();
    let h = h.messages(2501..=2600);
    h.sync(NOW);
    assert_eq!(h.rowids(), (1..=2600).collect::<Vec<_>>());
    let distinct: i64 = h.query("SELECT count(DISTINCT source_guid) FROM message", []);
    assert_eq!(distinct, 2600);
    let timeline: i64 = h.query("SELECT count(*) FROM conversation_message", []);
    assert_eq!(timeline, 2600);
}

#[test]
fn every_content_and_membership_variant_applies() {
    let h = Harness::new(1..=11);
    h.set(2, "is_from_me", &1)
        .set(3, "thread_originator_guid", &guid(1))
        .set(5, "text", &Null)
        .set(5, "attributedBody", &WITH_LINK)
        .set(6, "text", &"https://example.com/page")
        .set(
            6,
            "balloon_bundle_id",
            &"com.apple.messages.URLBalloonProvider",
        )
        .set(6, "payload_data", &URL_PREVIEW)
        .set(7, "associated_message_type", &2000)
        .set(7, "associated_message_guid", &format!("p:0/{}", guid(1)))
        .set(8, "item_type", &2)
        .set(8, "group_title", &"Trip")
        .set(9, "text", &Null)
        .set(9, "date_edited", &apple_ns(SENT_AT + 60_000))
        .set(9, "message_summary_info", &UNSENT);
    h.exec(
        "INSERT INTO attachment (ROWID, guid, filename, transfer_name, mime_type) VALUES
             (1, 'at_1', '/nowhere/photo.heic', 'photo.heic', 'image/heic');
         INSERT INTO message_attachment_join VALUES (4, 1);
         DELETE FROM chat_message_join WHERE message_id IN (10, 11);
         INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (1, 10);",
    );
    h.sync(NOW);

    let id = h.conversation(DM);
    let page = h.store.timeline(id, None, 50).unwrap();
    let rowids: Vec<String> = page.messages.iter().map(|m| m.guid.clone()).collect();
    assert_eq!(
        rowids,
        [9, 8, 6, 5, 4, 3, 2, 1].map(guid),
        "reactions are not messages; Recently Deleted and orphaned rows are not in the timeline"
    );
    let by_guid = |rowid: i64| {
        page.messages
            .iter()
            .find(|m| m.guid == guid(rowid))
            .unwrap()
            .clone()
    };
    let first = by_guid(1);
    assert_eq!(first.body.as_deref(), Some("message 1"));
    assert_eq!(first.sender.as_ref().unwrap().address, "+15555550101");
    assert_eq!(first.service, Service::IMessage);
    assert_eq!(
        first
            .reactions
            .iter()
            .map(|r| (r.part, r.kind, r.from_me))
            .collect::<Vec<_>>(),
        [(0, ReactionKind::Love, false)]
    );
    assert!(by_guid(2).from_me && by_guid(2).sender.is_none());
    let reply = by_guid(3).reply_to.unwrap();
    assert_eq!(
        (reply.message, reply.preview.as_deref()),
        (Some(first.id), Some("message 1"))
    );
    let attachment = &by_guid(4).attachments[0];
    assert_eq!(attachment.name.as_deref(), Some("photo.heic"));
    let link = &by_guid(5).links[0];
    assert_eq!(
        (link.url.as_str(), link.domain.as_str()),
        ("https://example.com/a", "example.com")
    );
    assert_eq!(by_guid(6).links[0].title.as_deref(), Some("Example page"));
    assert_eq!(
        by_guid(8).event,
        Some(GroupEvent::Renamed {
            name: Some("Trip".into())
        })
    );
    let unsent = by_guid(9);
    assert_eq!((unsent.state, unsent.body), (MessageState::Unsent, None));

    assert_eq!(
        h.documents(9),
        0,
        "an unsent message has no search documents"
    );
    assert_eq!(h.documents(4), 2, "message text and attachment name");
    assert_eq!(h.documents(5), 2, "message text and link");
    assert_eq!(h.documents(10), 1, "Recently Deleted stays searchable");
    let stored = h.stored();
    assert!(stored.contains(&(10, "recently_deleted".into(), Some("message 10".into()))));
    assert!(!h.rowids().contains(&11), "an orphaned row is never stored");

    // Recovered from Recently Deleted, then deleted for good.
    h.exec("DELETE FROM chat_recoverable_message_join; INSERT INTO chat_message_join (chat_id, message_id) VALUES (1, 10);");
    h.sync(NOW);
    assert_eq!(
        h.store.timeline(id, None, 50).unwrap().messages[0].guid,
        guid(10)
    );
    h.exec("DELETE FROM chat_message_join WHERE message_id = 10");
    h.sync(NOW);
    assert!(!h.rowids().contains(&10));
    assert_eq!(h.documents(10), 0);
}

#[test]
fn a_bodys_mentions_are_stored_with_it_and_go_with_them() {
    let h = Harness::new(1..=1);
    h.set(1, "text", &Null)
        .set(1, "attributedBody", &WITH_MENTION);
    h.sync(NOW);
    let message = || {
        let page = h.store.timeline(h.conversation(DM), None, 1).unwrap();
        page.messages.into_iter().next().unwrap()
    };
    let mention = Mention {
        start: 7,
        end: 11,
        address: "+15555550101".into(),
    };
    assert_eq!(message().body.as_deref(), Some("Héy 👋 Alex, look"));
    assert_eq!(message().mentions, [mention]);

    h.set(1, "attributedBody", &Null).set(1, "text", &"Hey");
    h.sync(NOW);
    assert_eq!(
        (message().body.as_deref(), message().mentions),
        (Some("Hey"), vec![])
    );
}

#[test]
fn reactions_resolve_by_row_number_in_any_read_order() {
    let target = format!("p:0/{}", guid(1));
    let h = Harness::new(1..=3);
    let tapback = |h: &Harness, rowid: i64, kind: i64| {
        h.set(rowid, "associated_message_type", &kind).set(
            rowid,
            "associated_message_guid",
            &target,
        );
    };
    tapback(&h, 2, 2000);
    tapback(&h, 3, 3000);
    let reactions = |h: &Harness| {
        let id = h.conversation(DM);
        let page = h.store.timeline(id, None, 10).unwrap();
        page.messages
            .last()
            .unwrap()
            .reactions
            .iter()
            .map(|r| r.kind)
            .collect::<Vec<_>>()
    };
    // Backfill reads the removal (3) before the add (2): the add must not revive it.
    service::open(&h.store.0, NOW).unwrap();
    service::backfill(&h.store.0, NOW).unwrap();
    assert_eq!(reactions(&h), []);
    let active: i64 = h.query("SELECT count(*) FROM reaction WHERE active = 0", []);
    assert_eq!(active, 1, "the removal is kept");

    // Newer rows read by refresh; every refresh also re-reads the older add (2) within 24 h.
    let h = h.messages([4]);
    tapback(&h, 4, 2001);
    h.sync(NOW);
    assert_eq!(reactions(&h), [ReactionKind::Like]);
    let h = h.messages([5]);
    tapback(&h, 5, 3001);
    h.sync(NOW);
    assert_eq!(reactions(&h), []);
}

#[test]
fn a_tapback_or_its_removal_is_its_conversations_latest_activity() {
    let latest = |h: &Harness| {
        let conversation = h.store.conversation(h.conversation(DM)).unwrap();
        conversation.last_message_at.unwrap() - SENT_AT
    };
    let tapback = |h: &Harness, rowid: i64, kind: i64| {
        h.set(rowid, "associated_message_type", &kind).set(
            rowid,
            "associated_message_guid",
            &format!("p:0/{}", guid(1)),
        );
    };
    // Message 2 is the latest message; row 3 is a tapback on message 1, and row 4 removes it.
    let h = Harness::new(1..=3);
    tapback(&h, 3, 2000);
    h.sync(NOW);
    assert_eq!(latest(&h), 3000);
    let mut h = h.messages([4]);
    tapback(&h, 4, 3000);
    h.sync(NOW);
    assert_eq!(latest(&h), 4000);

    // A time stored before tapbacks counted is corrected at the next launch.
    h.db.write(|tx| {
        tx.execute("UPDATE conversation SET last_message_at = ?1", [SENT_AT])?;
        Ok::<_, InfraError>(())
    })
    .unwrap();
    h.relaunch();
    let events = h.store.events();
    h.sync(NOW);
    assert_eq!(latest(&h), 4000);
    assert_eq!(
        events.try_iter().next(),
        Some(StoreEvent::Changed {
            conversations: vec![h.conversation(DM)]
        })
    );

    // A tapback on a message in Recently Deleted counts no more than the message does.
    h.exec(
        "DELETE FROM chat_message_join WHERE message_id = 1;
         INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (1, 1);",
    );
    h.sync(NOW);
    assert_eq!(latest(&h), 2000);
}

#[test]
fn a_tapback_later_than_every_message_is_what_its_conversations_row_says() {
    let preview = |h: &Harness| {
        let conversation = h.store.conversation(h.conversation(DM)).unwrap();
        conversation.preview.unwrap()
    };
    let tapback = |h: &Harness, rowid: i64, kind: i64, on: i64| {
        h.set(rowid, "associated_message_type", &kind).set(
            rowid,
            "associated_message_guid",
            &format!("p:0/{}", guid(on)),
        );
    };
    // Row 3 is the other person's heart on message 1: they are named as a contact is, by first name.
    let h = Harness::new(1..=3);
    h.contacts.add("+15555550101", "c1", "Alex Kim");
    h.store.request_contacts_access();
    tapback(&h, 3, 2000, 1);
    h.sync(NOW);
    assert_eq!(preview(&h), "Alex loved “message 1”");

    // Row 4 is the reader's own emoji on message 2, and row 5 takes it off again.
    let h = h.messages([4]);
    tapback(&h, 4, 2006, 2);
    h.set(4, "is_from_me", &1)
        .set(4, "associated_message_emoji", &"👍");
    h.sync(NOW);
    assert_eq!(preview(&h), "You reacted 👍 to “message 2”");
    let h = h.messages([5]);
    tapback(&h, 5, 3006, 2);
    h.set(5, "is_from_me", &1)
        .set(5, "associated_message_emoji", &"👍");
    h.sync(NOW);
    assert_eq!(preview(&h), "You removed 👍 from “message 2”");

    // A message after it is the latest activity again.
    let h = h.messages([6]);
    h.sync(NOW);
    assert_eq!(preview(&h), "message 6");
}

#[test]
fn conversations_group_by_the_merge_rules() {
    let h = Harness::new(1..=7);
    h.exec(
        "INSERT INTO handle (ROWID, id, service) VALUES (2, '+15555550101', 'SMS'),
             (3, '+15555550103', 'iMessage'), (4, 'sam@example.com', 'iMessage');
         INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name) VALUES
             (2, 'SMS;-;+15555550101', 45, '+15555550101', 'SMS'),
             (3, 'iMessage;+;chat-b', 43, 'chat-b', 'iMessage'),
             (4, 'iMessage;+;chat-c', 43, 'chat-c', 'iMessage'),
             (5, 'iMessage;+;chat-z', 43, 'chat-z', 'iMessage'),
             (6, 'iMessage;+;chat-a', 43, 'chat-a', 'iMessage');
         INSERT INTO chat_handle_join VALUES (2, 2), (3, 3), (3, 4), (4, 3), (4, 4), (5, 3), (6, 3);
         INSERT INTO chat_lookup (identifier, domain, chat) VALUES
             ('linked', 'group', 1), ('linked', 'group', 5), ('linked', 'group', 6);
         UPDATE chat_message_join SET chat_id = 2 WHERE message_id = 2;
         UPDATE chat_message_join SET chat_id = 3 WHERE message_id = 3;
         UPDATE chat_message_join SET chat_id = 4 WHERE message_id = 4;
         UPDATE chat_message_join SET chat_id = 5 WHERE message_id IN (5, 6, 7);",
    );
    // Import without a reconciliation pass, which would store the message-less linked chat.
    service::open(&h.store.0, NOW).unwrap();
    service::backfill(&h.store.0, NOW).unwrap();
    // Chat 1 shares the group's lookup value, but only group chats are keyed by it.
    let dm = h
        .store
        .conversation_by_key(&ConversationKey(DM.into()))
        .unwrap();
    assert_eq!(dm.services, [Service::Sms, Service::IMessage]);
    assert_eq!(
        dm.title, "+15555550101",
        "one label for the same address on two services"
    );
    assert_eq!(h.store.timeline(dm.id, None, 10).unwrap().messages.len(), 2);
    let b = h.conversation("group:iMessage;+;chat-b");
    let c = h.conversation("group:iMessage;+;chat-c");
    assert_ne!(b, c, "two groups with the same members stay distinct");
    let z = h.conversation("group:iMessage;+;chat-z");

    // A message in the linked chat with the lower GUID re-keys the group to it.
    h.exec("UPDATE chat_message_join SET chat_id = 6 WHERE message_id = 7");
    service::refresh(&h.store.0, &StopToken::default(), NOW).unwrap();
    let linked = h.conversation("group:iMessage;+;chat-a");
    assert_eq!(
        h.store.timeline(linked, None, 10).unwrap().messages.len(),
        3
    );
    assert!(matches!(h.store.conversation(z), Err(StoreError::NotFound)));
    let groups: i64 = h.query("SELECT count(*) FROM conversation WHERE is_group = 1", []);
    assert_eq!(groups, 3);
    assert_eq!(h.store.timeline(dm.id, None, 10).unwrap().messages.len(), 2);
}

#[test]
fn a_lookup_group_is_rekeyed_when_its_lowest_chat_is_deleted() {
    let h = Harness::new(1..=2);
    h.exec(
        "INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name) VALUES
             (2, 'iMessage;+;chat-a', 43, 'chat-a', 'iMessage'),
             (3, 'iMessage;+;chat-z', 43, 'chat-z', 'iMessage');
         INSERT INTO chat_handle_join VALUES (2, 1), (3, 1);
         INSERT INTO chat_lookup (identifier, domain, chat) VALUES ('linked', 'group', 2), ('linked', 'group', 3);
         UPDATE chat_message_join SET chat_id = message_id + 1;",
    );
    h.sync(NOW);
    let linked = h.conversation("group:iMessage;+;chat-a");
    assert_eq!(
        h.store.timeline(linked, None, 10).unwrap().messages.len(),
        2
    );

    // chat-z itself is unchanged, so only the deletion can re-key it.
    h.exec(
        "DELETE FROM chat_message_join WHERE chat_id = 2; DELETE FROM chat_handle_join WHERE chat_id = 2;
         DELETE FROM chat WHERE ROWID = 2;",
    );
    h.sync(LATER);
    let survivor = h.conversation("group:iMessage;+;chat-z");
    assert_eq!(
        h.store.timeline(survivor, None, 10).unwrap().messages.len(),
        1
    );
    assert!(matches!(
        h.store
            .conversation_by_key(&ConversationKey("group:iMessage;+;chat-a".into())),
        Err(StoreError::NotFound)
    ));
}

#[test]
fn deleting_an_absent_row_removes_every_search_document_in_its_transaction() {
    let h = Harness::new(1..=2);
    h.set(1, "text", &Null).set(1, "attributedBody", &WITH_LINK);
    h.exec(
        "INSERT INTO attachment (ROWID, guid, filename, transfer_name) VALUES (1, 'at_1', '/nowhere/photo.heic', 'photo.heic');
         INSERT INTO message_attachment_join VALUES (1, 1);",
    );
    h.sync(NOW);
    assert_eq!(h.documents(1), 3, "body, link, and attachment name");
    assert_eq!((h.matches("photo"), h.matches("example")), (1, 2));

    h.exec("DELETE FROM message WHERE ROWID = 1");
    service::refresh(&h.store.0, &StopToken::default(), NOW).unwrap();
    assert_eq!(h.rowids(), [2]);
    let documents: i64 = h.query("SELECT count(*) FROM search_document", []);
    let urls: i64 = h.query("SELECT count(*) FROM search_url", []);
    assert_eq!((documents, urls), (1, 0));
    assert_eq!((h.matches("photo"), h.matches("example")), (0, 0));
}

#[test]
fn a_row_replaced_in_place_replaces_the_stored_message() {
    let h = Harness::new(1..=3);
    h.sync(NOW);
    // Row 1 is not an anchor (3 is the newest, 2 the sampled median), so continuity holds.
    h.exec("UPDATE message SET guid = 'replaced-in-place', text = 'new text' WHERE ROWID = 1");
    h.sync(LATER);
    let guid_of_1: String = h.query("SELECT source_guid FROM message WHERE source_rowid = 1", []);
    assert_eq!(guid_of_1, "replaced-in-place");
    assert_eq!(h.rowids(), [1, 2, 3]);
    assert_eq!(
        (h.documents(1), h.matches("\"message 1\""), h.matches("new")),
        (1, 0, 1)
    );
}

#[test]
fn a_failed_read_deletes_nothing() {
    let h = Harness::new(1..=3);
    h.sync(NOW);
    h.exec("DELETE FROM message WHERE ROWID = 2");
    let moved = h.dir.path().join("moved.db");
    std::fs::rename(h.path(), &moved).unwrap();
    assert!(service::refresh(&h.store.0, &StopToken::default(), NOW).is_err());
    assert_eq!(h.rowids(), [1, 2, 3]);
    std::fs::rename(&moved, h.path()).unwrap();
    h.sync(NOW);
    assert_eq!(
        h.rowids(),
        [1, 3],
        "a complete read of the range deletes it"
    );
}

#[test]
fn the_24_hour_recheck_catches_edits_unsends_and_receipts() {
    let h = Harness::new(1..=3);
    h.sync(NOW);
    let events = h.store.events();
    h.set(1, "text", &"fixed typo")
        .set(2, "text", &Null)
        .set(2, "date_edited", &apple_ns(SENT_AT + 60_000))
        .set(2, "message_summary_info", &UNSENT)
        .set(3, "date_read", &apple_ns(SENT_AT + 9_000));
    service::refresh(&h.store.0, &StopToken::default(), NOW).unwrap();
    let id = h.conversation(DM);
    let page = h.store.timeline(id, None, 10).unwrap();
    assert_eq!(page.messages[2].body.as_deref(), Some("fixed typo"));
    assert_eq!(h.matches("typo"), 1);
    assert_eq!(h.matches("\"message 1\""), 0, "the old text left search");
    assert_eq!(
        (page.messages[1].state, h.documents(2)),
        (MessageState::Unsent, 0)
    );
    assert_eq!(page.messages[0].read_at, Some(SENT_AT + 9_000));
    assert_eq!(
        events.try_iter().next(),
        Some(StoreEvent::Changed {
            conversations: vec![id]
        })
    );

    // Outside the 24 hours, only reconciliation sees changes.
    h.set(1, "text", &"later edit");
    service::refresh(&h.store.0, &StopToken::default(), LATER).unwrap();
    assert_eq!(h.matches("later"), 0);
}

#[test]
fn reconciliation_updates_deletes_keeps_failures_and_replaces_missing_anchors() {
    let h = Harness::new(1..=6);
    h.sync(NOW);
    assert!(h.generation().last_reconciled_at.is_some());
    let generation = h.generation().id;
    let sampled: i64 = h.query(
        "SELECT source_rowid FROM source_anchor WHERE is_newest = 0",
        [],
    );
    let others: Vec<i64> = (1..=5).filter(|rowid| *rowid != sampled).collect();
    let (edited, failing) = (others[0], others[1]);
    h.set(edited, "text", &"edited long ago")
        .set(failing, "text", &Null)
        .set(
            failing,
            "attributedBody",
            &b"\x04\x0bnot a stream".as_slice(),
        );
    h.exec(&format!("DELETE FROM message WHERE ROWID = {sampled}"));
    h.sync(LATER);

    assert!(!h.rowids().contains(&sampled), "an absent row is deleted");
    assert_eq!(h.matches("edited"), 1);
    let failing_row = h
        .stored()
        .into_iter()
        .find(|(rowid, ..)| *rowid == failing)
        .unwrap();
    assert_eq!(
        failing_row.2, None,
        "a failing row is kept, its body cleared"
    );
    assert_eq!(h.documents(failing), 0);
    assert_eq!(h.store.coverage().unwrap().decode_failures, 1);
    let anchors = h.db.read(|tx| store::anchors(tx, generation)).unwrap();
    assert!(anchors.iter().all(|anchor| anchor.rowid != sampled));
    assert!(
        anchors.len() >= 2,
        "a sampled anchor from the same chunk replaced it"
    );
    assert_eq!(h.generation().last_reconciled_at, Some(LATER));

    // A retry that still fails counts the attempt; one that decodes restores the message.
    service::retry_failures(&h.store.0, LATER).unwrap();
    let attempts: i64 = h.query("SELECT attempts FROM decode_failure", []);
    assert_eq!(attempts, 2, "the pass, then this retry");
    h.set(failing, "text", &"readable again")
        .set(failing, "attributedBody", &Null);
    service::retry_failures(&h.store.0, LATER).unwrap();
    assert_eq!(h.store.coverage().unwrap().decode_failures, 0);
    assert_eq!(h.matches("readable"), 1);
}

#[test]
fn a_replaced_chat_db_wipes_and_reimports_keeping_pins() {
    let cases = [
        ("restored", 1..=3, 0),
        ("recreated", 1..=5, 1000),
        ("different", 100..=101, 0),
    ];
    for (case, rowids, salt) in cases {
        let h = Harness::new(1..=5);
        h.sync(NOW);
        let key = ConversationKey(DM.into());
        h.store.pin(&key).unwrap();
        let events = h.store.events();
        let search = &h.store.0.search;
        let request = SearchRequest {
            text: "message".into(),
            resolved: Vec::new(),
            sort: Sort::Newest,
            time_zone: "UTC".into(),
        };
        let session = search.retrieve(&request, 1).unwrap().session;

        let replacement = h.dir.path().join("replacement.db");
        let db = fixture::create(&replacement);
        for rowid in rowids.clone() {
            fixture::message(&db, rowid, &guid(rowid + salt));
        }
        drop(db);
        std::fs::rename(&replacement, h.path()).unwrap();
        h.sync(NOW);

        assert_eq!(events.try_iter().next(), Some(StoreEvent::Reset), "{case}");
        assert!(
            matches!(
                search.page(&session, 1, 10),
                Err(SearchError::SessionExpired)
            ),
            "{case}: the session's ids would name the new generation's rows"
        );
        let guids: Vec<String> = h
            .store
            .timeline(h.conversation(DM), None, 10)
            .unwrap()
            .messages
            .into_iter()
            .map(|m| m.guid)
            .collect();
        assert_eq!(
            guids,
            rowids.rev().map(|r| guid(r + salt)).collect::<Vec<_>>(),
            "{case}"
        );
        assert!(h.store.conversation_by_key(&key).unwrap().pinned, "{case}");
        let documents: i64 = h.query("SELECT count(*) FROM search_document", []);
        assert_eq!(
            documents as usize,
            guids.len(),
            "{case}: old text left search"
        );
    }
}

#[test]
fn contact_names_refresh_and_clear_on_denial() {
    let h = Harness::new(1..=2);
    h.contacts.add("+1 (555) 555-0101", "c1", "Alex Kim");
    assert_eq!(
        h.store.request_contacts_access(),
        crate::ContactsAccess::Authorized
    );
    h.sync(NOW);
    let id = h.conversation(DM);
    let summary = h.store.conversation(id).unwrap();
    assert_eq!(summary.title, "Alex Kim");
    assert_eq!(summary.members[0].name.as_deref(), Some("Alex Kim"));

    let events = h.store.events();
    h.contacts.add("+15555550101", "c1", "Alex K.");
    service::refresh_names(&h.store.0).unwrap();
    assert_eq!(h.store.conversation(id).unwrap().title, "Alex K.");
    assert_eq!(
        events.try_iter().next(),
        Some(StoreEvent::Changed {
            conversations: vec![id]
        })
    );

    // A revocation after names were looked up: a batch committing later writes none of them.
    h.contacts.set_access(sm_contacts::Access::Denied);
    let h = h.messages([3]);
    h.exec(
        "INSERT INTO handle (ROWID, id, service) VALUES (2, '+15555550101', 'SMS');
         INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name) VALUES
             (2, 'SMS;-;+15555550101', 45, '+15555550101', 'SMS');
         INSERT INTO chat_handle_join VALUES (2, 2);
         UPDATE chat_message_join SET chat_id = 2 WHERE message_id = 3;
         UPDATE message SET handle_id = 2 WHERE ROWID = 3;",
    );
    h.sync(NOW);
    let sms: Option<String> = h.query(
        "SELECT contact_name FROM participant WHERE service = 'SMS'",
        [],
    );
    assert_eq!(
        sms, None,
        "the cached name is not written after the revocation"
    );
    service::refresh_names(&h.store.0).unwrap();
    assert_eq!(h.store.conversation(id).unwrap().title, "+15555550101");
    assert_eq!(h.store.contacts_access(), crate::ContactsAccess::Denied);
    let named: i64 = h.query(
        "SELECT count(*) FROM participant WHERE contact_name IS NOT NULL",
        [],
    );
    assert_eq!(named, 0);
}
