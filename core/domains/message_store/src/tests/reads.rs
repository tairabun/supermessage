//! Every read method's ordering, cursors, limits, and errors.

use std::time::Instant;

use sm_ids::{AttachmentId, LinkId, MessageId};
use sm_imessage_db::fixture::{CHAT, SENT_AT, guid};
use sm_source::{
    SourceStatus,
    model::{Availability, Service},
};

use super::*;
use crate::{ContactsAccess, HistoryProgress, MessageView, Shared, SidebarFilter, TimelineCursor};

fn guids(messages: &[MessageView]) -> Vec<String> {
    messages.iter().map(|m| m.guid.clone()).collect()
}

fn rows(rowids: &[i64]) -> Vec<String> {
    rowids.iter().map(|rowid| guid(*rowid)).collect()
}

fn message_id(h: &Harness, rowid: i64) -> MessageId {
    MessageId(h.query("SELECT id FROM message WHERE source_rowid = ?1", [rowid]))
}

fn invalid<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(
        matches!(result, Err(StoreError::InvalidArgument)),
        "{result:?}"
    );
}

fn not_found<T: std::fmt::Debug>(result: Result<T, StoreError>) {
    assert!(matches!(result, Err(StoreError::NotFound)), "{result:?}");
}

#[test]
fn a_thread_is_its_message_and_every_reply_and_each_counts_the_replies() {
    let h = Harness::new(1..=7);
    for reply in [3, 5, 6] {
        h.set(reply, "thread_originator_guid", &guid(2));
    }
    // A reply whose original this Mac never had, and one in Recently Deleted.
    h.set(7, "thread_originator_guid", &"gone");
    h.exec(
        "DELETE FROM chat_message_join WHERE message_id = 6;
         INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (1, 6);",
    );
    h.sync(NOW);
    let id = h.conversation(DM);

    let thread = h.store.thread(id, &guid(2)).unwrap();
    assert_eq!(guids(&thread), rows(&[2, 3, 5]));
    let replies = |messages: &[MessageView]| messages.iter().map(|m| m.replies).collect::<Vec<_>>();
    assert_eq!(replies(&thread), [2, 2, 2], "the original and each reply");
    let page = h.store.timeline(id, None, 50).unwrap();
    assert_eq!(guids(&page.messages), rows(&[7, 5, 4, 3, 2, 1]));
    assert_eq!(replies(&page.messages), [1, 2, 0, 2, 2, 0]);

    assert_eq!(guids(&h.store.thread(id, "gone").unwrap()), rows(&[7]));
    assert_eq!(h.store.thread(id, &guid(1)).unwrap().len(), 1, "no replies");
    assert!(h.store.thread(id, "unknown").unwrap().is_empty());
    not_found(h.store.thread(ConversationId(999), &guid(2)));
}

#[test]
fn timelines_page_both_ways_and_context_keeps_only_its_focus_recently_deleted() {
    let h = Harness::new(1..=8);
    h.exec(
        "DELETE FROM chat_message_join WHERE message_id IN (4, 7);
         INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (1, 4), (1, 7);",
    );
    h.sync(NOW);
    let id = h.conversation(DM);

    let first = h.store.timeline(id, None, 3).unwrap();
    assert_eq!(guids(&first.messages), rows(&[8, 6, 5]));
    let second = h.store.timeline(id, first.next, 3).unwrap();
    assert_eq!(guids(&second.messages), rows(&[3, 2, 1]));
    assert_eq!(second.next, None, "nothing older");

    let after = TimelineCursor {
        sent_at: SENT_AT + 2000,
        id: message_id(&h, 2),
    };
    let newer = h.store.timeline_newer(id, after, 3).unwrap();
    assert_eq!(guids(&newer.messages), rows(&[3, 5, 6]));
    let newest = h.store.timeline_newer(id, newer.next.unwrap(), 3).unwrap();
    assert_eq!((guids(&newest.messages), newest.next), (rows(&[8]), None));

    let context = h.store.context(message_id(&h, 5), 2, 2).unwrap();
    assert_eq!(guids(&context.messages), rows(&[2, 3, 5, 6, 8]));
    assert_eq!(
        (context.focus, context.conversation.id),
        (message_id(&h, 5), id)
    );
    let deleted = h.store.context(message_id(&h, 4), 1, 1).unwrap();
    assert_eq!(guids(&deleted.messages), rows(&[3, 4, 5]));

    let transcript = h
        .store
        .transcript(id, SENT_AT + 2000, SENT_AT + 6000)
        .unwrap();
    assert_eq!(guids(&transcript), rows(&[2, 3, 5]));

    invalid(h.store.timeline(id, None, 0));
    invalid(h.store.timeline(id, None, 201));
    invalid(h.store.timeline_newer(id, after, 0));
    invalid(h.store.context(message_id(&h, 5), 51, 0));
    not_found(h.store.timeline(ConversationId(999), None, 10));
    not_found(h.store.context(MessageId(999), 1, 1));
    not_found(h.store.transcript(ConversationId(999), 0, 1));
}

/// Every title the sidebar lists under `filter`, read a page of one at a time.
fn titles(h: &Harness, filter: SidebarFilter) -> Vec<String> {
    let mut titles = Vec::new();
    let mut after = None;
    loop {
        let page = h.store.conversations(after, 1, filter).unwrap();
        titles.extend(page.items.into_iter().map(|c| c.title));
        match page.next {
            Some(next) => after = Some(next),
            None => return titles,
        }
    }
}

/// Chats 2–4 are groups with handle 1; message `n + 1` lands in chat `n`.
fn groups(h: &Harness) {
    h.exec(
        "INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name, display_name) VALUES
             (2, 'g2', 43, 'g2', 'iMessage', 'Two'), (3, 'g3', 43, 'g3', 'iMessage', 'Three'),
             (4, 'g4', 43, 'g4', 'iMessage', 'Four');
         INSERT INTO chat_handle_join VALUES (2, 1), (3, 1), (4, 1);
         UPDATE chat_message_join SET chat_id = message_id - 1 WHERE message_id BETWEEN 3 AND 5;
         DELETE FROM chat_message_join WHERE message_id = 5;
         INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (4, 5);",
    );
}

#[test]
fn the_sidebar_puts_pins_first_then_the_latest_and_pages_by_cursor() {
    let h = Harness::new(1..=5);
    groups(&h);
    h.sync(NOW);
    let key = ConversationKey(DM.into());
    let titles = |h: &Harness| titles(h, SidebarFilter::All);
    assert_eq!(
        titles(&h),
        ["Three", "Two", "+15555550101"],
        "newest first; a conversation with only Recently Deleted messages is hidden"
    );

    let events = h.store.events();
    h.store.pin(&key).unwrap();
    let pinned_at: i64 = h.query("SELECT pinned_at FROM conversation_pin", []);
    h.store.pin(&key).unwrap();
    assert_eq!(
        h.query::<i64>("SELECT pinned_at FROM conversation_pin", []),
        pinned_at
    );
    assert_eq!(
        events.try_iter().next(),
        Some(StoreEvent::Changed {
            conversations: vec![h.conversation(DM)]
        })
    );
    assert_eq!(titles(&h), ["+15555550101", "Three", "Two"]);
    let page = h
        .store
        .conversations(None, 200, SidebarFilter::All)
        .unwrap();
    assert!(page.items[0].pinned && page.next.is_none());
    assert_eq!(page.items[0].preview.as_deref(), Some("message 2"));
    h.store.unpin(&key).unwrap();
    assert_eq!(titles(&h), ["Three", "Two", "+15555550101"]);

    invalid(h.store.conversations(None, 0, SidebarFilter::All));
    invalid(h.store.conversations(None, 201, SidebarFilter::All));
    not_found(h.store.pin(&ConversationKey("dm:nobody".into())));
    not_found(
        h.store
            .conversation_by_key(&ConversationKey("dm:nobody".into())),
    );
}

#[test]
fn the_unread_filter_lists_only_unread_conversations_and_the_one_kept() {
    let h = Harness::new(1..=5);
    groups(&h);
    h.exec("UPDATE message SET is_finished = 1, is_read = 1");
    h.set(4, "is_read", &0);
    h.sync(NOW);
    let dm = h.conversation(DM);
    let unread = |keep| SidebarFilter::Unread { keep };
    assert_eq!(titles(&h, unread(None)), ["Three"], "only the unread one");
    assert_eq!(
        titles(&h, unread(Some(dm))),
        ["Three", "+15555550101"],
        "the kept one in its place, though read"
    );

    let key = ConversationKey(DM.into());
    h.store.pin(&key).unwrap();
    assert_eq!(
        titles(&h, unread(None)),
        ["Three"],
        "a read pin is not listed"
    );
    assert_eq!(titles(&h, unread(Some(dm))), ["+15555550101", "Three"]);
    h.store.unpin(&key).unwrap();

    let three = h.store.conversations(None, 1, unread(None)).unwrap().items[0].clone();
    assert!(three.unread);
    h.store.mark_read(&three.key, NOW).unwrap();
    assert!(titles(&h, unread(None)).is_empty(), "read here");
    assert_eq!(titles(&h, unread(Some(three.id))), ["Three"]);
    assert_eq!(
        titles(&h, SidebarFilter::All),
        ["Three", "Two", "+15555550101"]
    );
}

#[test]
fn unread_follows_chat_db_until_read_here() {
    let mut h = Harness::new(1..=3);
    h.exec("UPDATE message SET is_finished = 1");
    h.set(2, "is_read", &1);
    h.sync(NOW);
    let key = ConversationKey(DM.into());
    let unread = |h: &Harness| h.store.conversation_by_key(&key).unwrap().unread;
    assert!(unread(&h));

    h.exec("UPDATE message SET is_read = 1");
    let events = h.store.events();
    h.sync(NOW);
    assert!(!unread(&h), "read in Messages");
    assert_eq!(
        events.try_iter().next(),
        Some(StoreEvent::Changed {
            conversations: vec![h.conversation(DM)]
        })
    );

    h.set(3, "is_read", &0);
    h.sync(NOW);
    assert!(unread(&h));
    h.store.mark_read(&key, NOW).unwrap();
    assert!(!unread(&h), "read here");
    assert_eq!(
        h.query::<i64>("SELECT count(*) FROM message WHERE unread = 1", []),
        1,
        "chat.db's mark is kept"
    );

    h = h.messages([4]);
    h.set(4, "is_finished", &1);
    h.sync(NOW);
    assert!(unread(&h), "a newer message is unread again");
    h.relaunch();
    h.store.mark_read(&key, NOW).unwrap();
    assert!(!unread(&h));
    not_found(h.store.mark_read(&ConversationKey("dm:nobody".into()), NOW));
}

#[test]
fn only_a_new_local_read_through_the_newest_unread_message_requests_sync() {
    let h = Harness::new(1..=3);
    let reads = h.store.local_reads();
    let key = ConversationKey(DM.into());
    h.sync(NOW);
    h.store.mark_read(&key, NOW).unwrap();
    h.exec("UPDATE message SET is_finished = 1");
    h.sync(NOW);
    let through = SENT_AT + 3000;
    h.store.mark_read(&key, through - 1).unwrap();
    assert!(h.store.conversation_by_key(&key).unwrap().unread);
    assert!(
        reads.is_empty(),
        "no unread message, import, or stale timeline"
    );

    h.store.mark_read(&key, through).unwrap();
    assert!(!h.store.conversation_by_key(&key).unwrap().unread);
    h.store.mark_read(&key, through).unwrap();
    h.sync(NOW);
    assert_eq!(reads.try_iter().collect::<Vec<_>>(), [(guid(3), through)]);
}

#[test]
fn messages_unread_marks_are_found_only_up_to_a_time_whatever_is_read_here() {
    let h = Harness::new(1..=3);
    h.exec("UPDATE message SET is_finished = 1");
    h.set(3, "is_read", &1);
    h.sync(NOW);
    let key = ConversationKey(DM.into());
    h.store.mark_read(&key, NOW).unwrap();
    let unread = |by| h.store.unread_in_messages(&guid(3), by).unwrap();
    assert_eq!(
        unread(SENT_AT + 3000),
        Some(guid(2)),
        "the newest of Messages' marks"
    );
    assert_eq!(unread(SENT_AT + 2000), Some(guid(2)), "sent at that time");
    assert_eq!(unread(SENT_AT + 1999), None, "a newer one is unread");

    h.exec("UPDATE message SET is_read = 1");
    h.sync(NOW);
    assert_eq!(unread(LATER), None, "none is unread");
    not_found(h.store.unread_in_messages(&guid(9), LATER));
}

#[test]
fn the_send_target_is_the_imessage_chat_else_the_latest() {
    let h = Harness::new(1..=3);
    h.exec(
        "INSERT INTO handle (ROWID, id, service) VALUES (2, '+15555550101', 'SMS'), (3, '+15555550101', 'RCS');
         INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name) VALUES
             (2, 'SMS;-;+15555550101', 45, '+15555550101', 'SMS'),
             (3, 'RCS;-;+15555550101', 45, '+15555550101', 'RCS');
         INSERT INTO chat_handle_join VALUES (2, 2), (3, 3);
         UPDATE chat_message_join SET chat_id = message_id WHERE message_id IN (2, 3);",
    );
    h.sync(NOW);
    let key = ConversationKey(DM.into());
    let target = h.store.send_target(&key).unwrap();
    assert_eq!(
        (
            target.chat_guid.as_str(),
            target.service,
            target.is_group,
            target.recipients
        ),
        (
            CHAT,
            Service::IMessage,
            false,
            vec!["+15555550101".to_owned()]
        )
    );
    assert_eq!(target.generation, h.generation().id);

    // The iMessage chat disappears; reconciliation drops it.
    h.exec("DELETE FROM chat_message_join WHERE chat_id = 1; DELETE FROM chat_handle_join WHERE chat_id = 1; DELETE FROM chat WHERE ROWID = 1;");
    h.sync(LATER);
    let target = h.store.send_target(&key).unwrap();
    assert_eq!(
        (target.chat_guid.as_str(), target.service),
        ("RCS;-;+15555550101", Service::Rcs)
    );
    not_found(h.store.send_target(&ConversationKey("dm:nobody".into())));
}

#[test]
fn sent_messages_lists_the_users_messages_in_a_window_of_at_most_ten_minutes() {
    let h = Harness::new(1..=4);
    for rowid in 1..=3 {
        h.set(rowid, "is_from_me", &1);
    }
    h.set(3, "date", &fixture::apple_ns(SENT_AT + 11 * 60_000));
    h.exec(
        "INSERT INTO attachment (ROWID, guid, filename, transfer_name) VALUES
             (1, 'at_1', '/nowhere/b.png', 'b.png'), (2, 'at_2', '/nowhere/a.jpg', 'a.jpg');
         INSERT INTO message_attachment_join VALUES (2, 1), (2, 2);",
    );
    h.sync(NOW);
    let key = ConversationKey(DM.into());
    let window = h
        .store
        .sent_messages(&key, SENT_AT, SENT_AT + 10 * 60_000)
        .unwrap();
    let sent: Vec<_> = window
        .iter()
        .map(|m| (m.guid.clone(), m.body.as_str(), m.attachments.join(" ")))
        .collect();
    assert_eq!(
        sent,
        [
            (guid(1), "message 1", String::new()),
            (guid(2), "message 2", "b.png a.jpg".into())
        ]
    );
    invalid(
        h.store
            .sent_messages(&key, SENT_AT, SENT_AT + 10 * 60_000 + 1),
    );
    invalid(h.store.sent_messages(&key, SENT_AT, SENT_AT - 1));
    invalid(h.store.sent_messages(&key, i64::MIN, i64::MAX));
    not_found(
        h.store
            .sent_messages(&ConversationKey("dm:nobody".into()), 0, 1),
    );
}

#[test]
fn coverage_counts_the_generation_and_reports_history_progress() {
    let h = Harness::new(1..=4);
    let empty = h.store.coverage().unwrap();
    assert_eq!(
        (empty.messages, empty.history),
        (0, HistoryProgress::NotStarted)
    );
    h.set(4, "text", &rusqlite::types::Null).set(
        4,
        "attributedBody",
        &b"\x04\x0bnot a stream".as_slice(),
    );
    h.exec(
        "INSERT INTO attachment (ROWID, guid, filename, transfer_state) VALUES (1, 'at_1', '/nowhere/a.jpg', 5);
         INSERT INTO message_attachment_join VALUES (1, 1);",
    );
    h.sync(NOW);
    let coverage = h.store.coverage().unwrap();
    assert_eq!(coverage.source, SourceStatus::Ready);
    assert_eq!(coverage.messages, 3);
    assert_eq!(
        (coverage.earliest, coverage.latest),
        (Some(SENT_AT + 1000), Some(SENT_AT + 3000))
    );
    assert_eq!(coverage.history, HistoryProgress::Complete { at: NOW });
    assert_eq!(
        (coverage.decode_failures, coverage.attachments_unavailable),
        (1, 1)
    );
    assert_eq!(coverage.last_reconciled_at, Some(NOW));
    assert_eq!(coverage.contacts, ContactsAccess::NotDetermined);

    std::fs::remove_file(h.path()).unwrap();
    let unavailable = h.store.coverage().unwrap();
    assert_eq!(unavailable.source, SourceStatus::MessagesNotSetUp);
    assert_eq!(unavailable.messages, 3, "coverage works without the source");
}

#[test]
fn attachments_report_and_refresh_their_availability() {
    let h = Harness::new([1]);
    let file = h.dir.path().join("photo.jpg");
    h.chat
        .execute(
            "INSERT INTO attachment (ROWID, guid, filename, transfer_name, transfer_state) VALUES (1, 'at_1', ?1, 'photo.jpg', 5)",
            [file.to_str()],
        )
        .unwrap();
    h.exec("INSERT INTO message_attachment_join VALUES (1, 1);");
    h.sync(NOW);
    let id = AttachmentId(h.query("SELECT id FROM attachment", []));
    let attachment = h.store.attachment_file(id).unwrap();
    assert_eq!(
        (
            attachment.guid.as_str(),
            attachment.path.as_deref(),
            attachment.availability
        ),
        ("at_1", Some(file.as_path()), Availability::Missing)
    );
    let events = h.store.events();
    std::fs::write(&file, b"jpeg").unwrap();
    assert_eq!(
        h.store.refresh_attachment(id).unwrap(),
        Availability::Available
    );
    assert_eq!(
        h.store.attachment_file(id).unwrap().availability,
        Availability::Available
    );
    assert_eq!(
        events.try_iter().next(),
        Some(StoreEvent::Changed {
            conversations: vec![h.conversation(DM)]
        })
    );
    not_found(h.store.attachment_file(AttachmentId(999)));
}

#[test]
fn the_preview_names_an_audio_message_and_no_other_attachment() {
    let h = Harness::new(1..=3);
    h.set(2, "text", &None::<String>)
        .set(3, "text", &None::<String>);
    h.exec(
        "INSERT INTO attachment (ROWID, guid, filename, uti) VALUES
             (1, 'at_1', '/nowhere/Audio Message.caf', 'com.apple.coreaudio-format'),
             (2, 'at_2', '/nowhere/a.jpg', 'public.jpeg');
         INSERT INTO message_attachment_join VALUES (2, 1), (3, 2);",
    );
    h.sync(NOW);
    let summary = h.store.conversation(h.conversation(DM)).unwrap();
    assert_eq!(
        summary.preview.as_deref(),
        Some("1 Audio Message"),
        "the photo after it has no text, and is passed over"
    );
}

#[test]
fn shared_pages_messages_with_photos_or_links_and_keeps_only_their_photos() {
    let h = Harness::new(1..=5);
    h.exec(
        "INSERT INTO attachment (ROWID, guid, filename, mime_type) VALUES
             (1, 'at_1', '/nowhere/a.heic', 'image/heic'), (2, 'at_2', '/nowhere/b.pdf', 'application/pdf'),
             (3, 'at_3', '/nowhere/c.mov', 'video/quicktime'), (4, 'at_4', '/nowhere/d.pdf', 'application/pdf'),
             (5, 'at_5', '/nowhere/e.jpg', 'image/jpeg');
         INSERT INTO message_attachment_join VALUES (1, 1), (2, 2), (4, 3), (4, 4), (5, 5);
         DELETE FROM chat_message_join WHERE message_id = 5;
         INSERT INTO chat_recoverable_message_join (chat_id, message_id) VALUES (1, 5);",
    );
    h.sync(NOW);
    h.db.write(|tx| {
        tx.execute(
            "INSERT INTO link (id, message_id, part, url, domain) SELECT 7, id, 0, 'https://example.com/a', 'example.com'
             FROM message WHERE source_rowid = 3",
            [],
        )?;
        Ok::<_, InfraError>(())
    })
    .unwrap();
    let id = h.conversation(DM);

    let first = h.store.shared(id, Shared::Photos, None, 1).unwrap();
    assert_eq!(
        guids(&first.messages),
        rows(&[4]),
        "Recently Deleted photos are not shared"
    );
    let types: Vec<_> = first.messages[0]
        .attachments
        .iter()
        .map(|a| a.mime_type.as_deref())
        .collect();
    assert_eq!(types, [Some("video/quicktime")], "only photos and videos");
    let rest = h.store.shared(id, Shared::Photos, first.next, 10).unwrap();
    assert_eq!((guids(&rest.messages), rest.next), (rows(&[1]), None));

    let links = h.store.shared(id, Shared::Links, None, 10).unwrap();
    assert_eq!(guids(&links.messages), rows(&[3]));
    assert_eq!(
        h.store.link_url(LinkId(7)).unwrap(),
        "https://example.com/a"
    );

    invalid(h.store.shared(id, Shared::Links, None, 0));
    not_found(
        h.store
            .shared(ConversationId(999), Shared::Photos, None, 10),
    );
    not_found(h.store.link_url(LinkId(999)));
}

/// Run with `cargo test --release -p sm-message-store -- --ignored`.
#[test]
#[ignore = "performance; release builds only"]
fn a_100k_message_conversation_pages_in_under_20_ms() {
    let h = Harness::new([]);
    h.db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO source_generation (id, schema_fingerprint, created_at) VALUES (1, '', 0);
             INSERT INTO conversation (id, generation_id, key, is_group, last_message_at) VALUES (1, 1, 'dm:a', 0, 0);
             INSERT INTO participant (id, generation_id, address, service) VALUES (1, 1, 'a', 'iMessage');
             INSERT INTO chat (id, generation_id, conversation_id, source_guid, service, identifier, is_group, source_hash)
                 VALUES (1, 1, 1, 'c', 'iMessage', 'a', 0, x'');
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 100000)
             INSERT INTO message (id, generation_id, source_guid, source_rowid, kind, is_from_me,
                 sender_participant_id, service, sent_at, state, body, source_hash)
             SELECT i, 1, 'g' || i, i, 'message', i % 2, CASE WHEN i % 2 = 0 THEN 1 END, 'iMessage', i * 1000,
                 'visible', 'body ' || i, x'' FROM n;
             INSERT INTO chat_message SELECT 1, id FROM message;
             INSERT INTO conversation_message SELECT 1, sent_at, id FROM message;",
        )?;
        Ok::<_, InfraError>(())
    })
    .unwrap();
    let id = ConversationId(1);
    let mut slowest = Duration::ZERO;
    let mut cursor = None;
    for _ in 0..100 {
        let start = Instant::now();
        let page = h.store.timeline(id, cursor, 50).unwrap();
        slowest = slowest.max(start.elapsed());
        cursor = page.next;
    }
    let mut after = TimelineCursor {
        sent_at: 0,
        id: MessageId(0),
    };
    for _ in 0..100 {
        let start = Instant::now();
        let page = h.store.timeline_newer(id, after, 50).unwrap();
        slowest = slowest.max(start.elapsed());
        after = page.next.unwrap();
    }
    assert!(slowest < Duration::from_millis(20), "{slowest:?}");
}

#[test]
fn a_conversation_with_these_people_is_found_by_their_addresses() {
    let h = Harness::new(1..=3);
    h.exec(
        "INSERT INTO handle (ROWID, id, service) VALUES (3, '+15555550103', 'iMessage'),
             (4, 'Sam@Example.com', 'iMessage');
         INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name) VALUES
             (3, 'iMessage;+;chat-b', 43, 'chat-b', 'iMessage'),
             (4, 'iMessage;+;chat-c', 43, 'chat-c', 'iMessage');
         INSERT INTO chat_handle_join VALUES (3, 3), (3, 4), (4, 1), (4, 3), (4, 4);
         UPDATE chat_message_join SET chat_id = 3 WHERE message_id = 2;
         UPDATE chat_message_join SET chat_id = 4 WHERE message_id = 3;",
    );
    h.sync(NOW);
    let with = |addresses: &[&str]| {
        let addresses: Vec<String> = addresses.iter().map(|a| a.to_string()).collect();
        h.store
            .conversation_with(&addresses)
            .unwrap()
            .map(|c| c.key.0)
    };
    assert_eq!(with(&["+1 (555) 555-0101"]).as_deref(), Some(DM));
    assert_eq!(
        with(&["(555) 555-0101"]).as_deref(),
        Some(DM),
        "a national number"
    );
    assert_eq!(
        with(&["sam@example.com", "555-555-0103"]).as_deref(),
        Some("group:iMessage;+;chat-b")
    );
    assert_eq!(
        with(&["sam@example.com", "+15555550103"]).as_deref(),
        Some("group:iMessage;+;chat-b"),
        "in any order and case"
    );
    assert_eq!(
        with(&["+15555550101", "+15555550103", "sam@example.com"]).as_deref(),
        Some("group:iMessage;+;chat-c")
    );
    assert_eq!(
        with(&["+15555550103"]),
        None,
        "a member of a group has no one-to-one"
    );
    assert_eq!(
        with(&["+15555550101", "+15555550103"]),
        None,
        "a subset is not the group"
    );
    assert_eq!(with(&[]), None);
}

#[test]
fn suggestions_are_contacts_then_people_messaged_matched_by_name_or_address() {
    let h = Harness::new(1..=1);
    h.sync(NOW);
    let found = |query: &str| {
        let found = h.store.suggestions(query, 10).unwrap();
        found
            .into_iter()
            .map(|s| (s.address, s.name))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        found("555 0101"),
        [("+15555550101".to_string(), None)],
        "without Contacts, those messaged"
    );
    h.contacts.set_access(sm_contacts::Access::Authorized);
    h.contacts.add("+1 (555) 555-0101", "c1", "Alex Kim");
    h.contacts.add("kim@example.com", "c2", "Robin Kimball");
    h.contacts.add("+15555550199", "c3", "Jo Akim");
    let alex = ("+15555550101".to_string(), Some("Alex Kim".to_string()));
    let robin = (
        "kim@example.com".to_string(),
        Some("Robin Kimball".to_string()),
    );
    assert_eq!(
        found("kim"),
        [alex.clone(), robin.clone()],
        "a word starting with it, or the address"
    );
    assert_eq!(
        found("(555) 555-01"),
        [
            alex.clone(),
            ("+15555550199".into(), Some("Jo Akim".into()))
        ]
    );
    assert_eq!(found("ROBIN"), [robin]);
    assert_eq!(
        found("0101"),
        [alex],
        "a contact's address and a participant's count once"
    );
    assert_eq!(found("  "), []);
    invalid(h.store.suggestions("kim", 0));
}
