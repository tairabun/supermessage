//! The Rust API: drafts, idempotent send and retry, dismiss, operations, and pausing.

use std::{process::Command, sync::Barrier, thread};

use sm_message_store::Service;

use super::*;
use crate::{FailureCode, SendingError, domain::MAX_BODY, domain::Transition};

#[test]
fn drafts_upsert_and_an_empty_body_deletes() {
    let h = Harness::new();
    let s = &h.sending;
    assert_eq!(s.draft(&dm()).unwrap(), None);
    s.save_draft(&dm(), "hel").unwrap();
    s.save_draft(&dm(), "hello").unwrap();
    assert_eq!(s.draft(&dm()).unwrap().unwrap().body, "hello");
    s.save_draft(&dm(), "").unwrap();
    assert_eq!(s.draft(&dm()).unwrap(), None);
    s.save_draft(&dm(), "again").unwrap();
    s.discard_draft(&dm()).unwrap();
    s.discard_draft(&dm()).unwrap();
    assert_eq!(s.draft(&dm()).unwrap(), None);
}

#[test]
fn send_validates_queues_once_per_id_and_deletes_the_draft() {
    let h = Harness::imported();
    let s = &h.sending;
    let events = s.events();
    assert!(matches!(
        s.send(&id("a"), &dm(), " \n"),
        Err(SendingError::EmptyBody)
    ));
    let long = "x".repeat(MAX_BODY + 1);
    assert!(matches!(
        s.send(&id("a"), &dm(), &long),
        Err(SendingError::BodyTooLong)
    ));
    let unknown = ConversationKey("dm:+19995550100".into());
    assert!(matches!(
        s.send(&id("a"), &unknown, "hi"),
        Err(SendingError::NotFound)
    ));

    s.save_draft(&dm(), "hi").unwrap();
    s.send(&id("a"), &dm(), "hi").unwrap();
    assert_eq!(s.draft(&dm()).unwrap(), None, "deleted with the insert");
    expect(&events, "a", OperationState::Queued);
    s.send(&id("a"), &dm(), "hi").unwrap();
    assert!(matches!(
        s.send(&id("a"), &dm(), "hi!"),
        Err(SendingError::InvalidState)
    ));
    assert_eq!(h.count(), 1);
    assert!(events.try_recv().is_err(), "a replay changes nothing");
    let row = h.row("a");
    assert_eq!(
        (row.generation, row.recipients),
        (1, vec![fixture::ADDRESS.to_owned()])
    );
}

#[test]
fn a_file_is_staged_as_a_copy_in_its_sends_own_directory() {
    let h = Harness::new();
    let s = &h.sending;
    let source = h._dir.path().join("photo.png");
    std::fs::write(&source, b"png").unwrap();
    // Locked in Finder: the lock is not copied along, or the copy could never be removed.
    let lock = |flag| {
        Command::new("/usr/bin/chflags")
            .arg(flag)
            .arg(&source)
            .status()
    };
    assert!(lock("uchg").unwrap().success());
    let unavailable = |result: Result<String, SendingError>| {
        assert!(matches!(result, Err(SendingError::AttachmentUnavailable)));
    };
    // Only a file the reader offered is read, once each time it is offered.
    unavailable(s.attach_file(&id("a"), &source));
    s.offered(&[source.clone(), h._dir.path().into(), source.clone()]);
    let staged = s.attach_file(&id("a"), &source).unwrap();
    assert!(lock("nouchg").unwrap().success());
    assert_eq!(Path::new(&staged), h.staged("a", "photo.png"));
    assert_eq!(std::fs::read(&staged).unwrap(), b"png");
    // Pasted data arrives in pieces, and its name never leaves the directory.
    s.attach_data(&id("b"), "../../note.txt", b"he").unwrap();
    let pasted = s.attach_data(&id("b"), "../../note.txt", b"llo").unwrap();
    assert_eq!(Path::new(&pasted), h.staged("b", "note.txt"));
    assert_eq!(std::fs::read(pasted).unwrap(), b"hello");

    unavailable(s.attach_file(&id("c"), h._dir.path()));
    unavailable(s.attach_file(&id("../c"), &source));
    unavailable(s.attach_file(&id("c"), &source));
    assert!(!h.staged("c", "photo.png").exists(), "not offered again");
    unavailable(s.attach_data(&id(""), "a.png", b""));
    unavailable(s.attach_data(&id("c"), "..", b""));

    s.discard_attachment(&id("a")).unwrap();
    s.discard_attachment(&id("a")).unwrap();
    assert!(!h.staged("a", "photo.png").exists());
    assert!(source.exists(), "the original is never touched");
}

#[test]
fn a_staged_file_is_queued_once_as_a_message_of_its_own() {
    let h = Harness::imported();
    let s = &h.sending;
    let unavailable = s.send_attachment(&id("a"), &dm());
    assert!(matches!(
        unavailable,
        Err(SendingError::AttachmentUnavailable)
    ));
    s.attach_data(&id("a"), "photo.png", b"png").unwrap();
    let unknown = ConversationKey("dm:+19995550100".into());
    assert!(matches!(
        s.send_attachment(&id("a"), &unknown),
        Err(SendingError::NotFound)
    ));
    s.save_draft(&dm(), "caption").unwrap();
    s.send_attachment(&id("a"), &dm()).unwrap();
    let staged = h.staged("a", "photo.png");
    let row = h.row("a");
    assert_eq!(
        (row.body.as_str(), row.attachment.as_deref()),
        ("", staged.to_str())
    );
    assert_eq!(s.operations(&dm()).unwrap()[0].attachment, row.attachment);
    assert_eq!(s.draft(&dm()).unwrap().unwrap().body, "caption");

    // A replay queues nothing, and an id stands for one intent.
    s.send_attachment(&id("a"), &dm()).unwrap();
    s.send(&id("text"), &dm(), "hi").unwrap();
    let invalid = |result: Result<(), SendingError>| {
        assert!(matches!(result, Err(SendingError::InvalidState)));
    };
    invalid(s.send(&id("a"), &dm(), "hi"));
    invalid(s.send_attachment(&id("text"), &dm()));
    assert_eq!(h.count(), 2);
    // Once queued, what it sends no longer changes.
    invalid(s.attach_data(&id("a"), "photo.png", b"more").map(drop));
    invalid(s.attach_file(&id("a"), &staged).map(drop));
    s.discard_attachment(&id("a")).unwrap();
    assert_eq!(std::fs::read(staged).unwrap(), b"png");
}

#[test]
fn the_same_id_sent_concurrently_queues_one_operation() {
    let h = Harness::imported();
    let events = h.sending.events();
    let barrier = Barrier::new(8);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                barrier.wait();
                h.sending.send(&id("a"), &dm(), "hi").unwrap();
            });
        }
    });
    assert_eq!(h.count(), 1);
    assert_eq!(events.try_iter().count(), 1, "one Queued event");
}

#[test]
fn retry_queues_a_new_row_once_and_only_from_failed_or_unknown() {
    let h = Harness::imported();
    let s = &h.sending;
    s.send(&id("a"), &dm(), "hi").unwrap();
    assert!(
        matches!(
            s.retry(&id("r1"), &id("a")),
            Err(SendingError::InvalidState)
        ),
        "queued"
    );
    assert!(matches!(
        s.retry(&id("r1"), &id("missing")),
        Err(SendingError::NotFound)
    ));
    h.automation.answer(Err(AutomationError::Script(-1708)));
    assert!(h.submit(T));
    assert_eq!(h.state("a"), OperationState::Failed);

    s.save_draft(&dm(), "unrelated").unwrap();
    s.retry(&id("r1"), &id("a")).unwrap();
    let retry = h.row("r1");
    assert_eq!(retry.state, OperationState::Queued);
    assert_eq!((retry.body.as_str(), retry.retry_of), ("hi", Some(id("a"))));
    assert_eq!(h.state("a"), OperationState::Failed, "the old row stays");
    assert_eq!(
        s.draft(&dm()).unwrap().unwrap().body,
        "unrelated",
        "a retry keeps the draft"
    );

    s.dismiss(&id("a")).unwrap();
    s.retry(&id("r1"), &id("a")).unwrap();
    assert_eq!(
        h.count(),
        2,
        "a replayed retry queues nothing, whatever the states now"
    );
    assert!(matches!(
        s.retry(&id("r1"), &id("r1")),
        Err(SendingError::InvalidState)
    ));
    assert!(matches!(
        s.retry(&id("a"), &id("r1")),
        Err(SendingError::InvalidState)
    ));
    assert!(
        matches!(
            s.retry(&id("r2"), &id("a")),
            Err(SendingError::InvalidState)
        ),
        "dismissed"
    );
}

#[test]
fn dismiss_closes_failed_and_unknown_operations_only() {
    let h = Harness::imported();
    let s = &h.sending;
    assert!(matches!(
        s.dismiss(&id("missing")),
        Err(SendingError::NotFound)
    ));
    for name in ["a", "b", "c"] {
        s.send(&id(name), &dm(), name).unwrap();
    }
    assert!(
        matches!(s.dismiss(&id("a")), Err(SendingError::InvalidState)),
        "queued"
    );
    h.automation.answer(Err(AutomationError::Denied));
    h.automation.answer(Err(AutomationError::Timeout));
    h.automation.answer(Ok(()));
    (0..3).for_each(|_| assert!(h.submit(T)));
    assert!(
        matches!(s.dismiss(&id("c")), Err(SendingError::InvalidState)),
        "attempting"
    );
    s.dismiss(&id("a")).unwrap();
    s.dismiss(&id("b")).unwrap();
    assert!(
        matches!(s.dismiss(&id("a")), Err(SendingError::InvalidState)),
        "dismissed"
    );
    assert_eq!(h.stored("a"), ("dismissed".into(), None, None));
    let shown: Vec<OperationId> = s
        .operations(&dm())
        .unwrap()
        .into_iter()
        .map(|o| o.id)
        .collect();
    assert_eq!(shown, [id("c")]);
}

#[test]
fn the_store_refuses_transitions_outside_the_diagram() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    let apply = |transition: Transition| h.sending.0.transition(&id("a"), transition, T).unwrap();
    assert!(!apply(Transition::Unknown), "queued -> unknown");
    assert!(
        !apply(Transition::Observe("g".into())),
        "queued -> observed"
    );
    assert!(!apply(Transition::Dismiss), "queued -> dismissed");
    assert!(apply(Transition::Attempt));
    assert!(!apply(Transition::Attempt), "attempting -> attempting");
    assert!(!apply(Transition::Dismiss), "attempting -> dismissed");
    assert!(apply(Transition::Unknown));
    assert!(
        !apply(Transition::Fail(FailureCode::AutomationFailed)),
        "unknown -> failed"
    );
    assert!(apply(Transition::Observe("g".into())));
    assert!(!apply(Transition::Unknown), "observed -> unknown");
    assert!(!apply(Transition::Dismiss), "observed -> dismissed");
    assert_eq!(h.stored("a"), ("observed".into(), None, Some("g".into())));
}

#[test]
fn operations_list_open_sends_oldest_first_with_the_chosen_service() {
    let h = Harness::imported();
    let s = &h.sending;
    s.send(&id("a"), &dm(), "first").unwrap();
    s.send(&id("b"), &dm(), "second").unwrap();
    assert!(h.submit(T));
    let operations = s.operations(&dm()).unwrap();
    let summary: Vec<_> = operations
        .iter()
        .map(|o| (o.id.0.as_str(), o.body.as_str(), o.state, o.service.clone()))
        .collect();
    assert_eq!(
        summary,
        [
            (
                "a",
                "first",
                OperationState::Attempting,
                Some(Service::IMessage)
            ),
            ("b", "second", OperationState::Queued, None)
        ]
    );
}

#[test]
fn pausing_is_counted_and_blocks_new_submissions() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    let first = h.sending.pause_submissions(Duration::ZERO).unwrap();
    let second = h.sending.pause_submissions(Duration::ZERO).unwrap();
    assert!(!h.submit(T));
    drop(first);
    assert!(!h.submit(T), "one guard still holds");
    drop(second);
    assert!(h.submit(T));
    assert_eq!(h.automation.sent().len(), 1);
}

#[test]
fn pause_waits_for_the_running_submission_or_is_busy_after_undoing_itself() {
    let h = Harness::imported();
    for name in ["a", "b", "c"] {
        h.sending.send(&id(name), &dm(), name).unwrap();
    }
    let (started, release) = h.automation.hold();
    thread::scope(|scope| {
        let running = scope.spawn(|| submit(&h.sending, T));
        started.recv().unwrap();
        assert!(matches!(
            h.sending.pause_submissions(Duration::from_millis(50)),
            Err(SendingError::Busy)
        ));
        release.send(()).unwrap();
        assert!(running.join().unwrap());
    });
    // The busy pause undid its count: the next submission runs.
    thread::scope(|scope| {
        let running = scope.spawn(|| submit(&h.sending, T));
        started.recv().unwrap();
        scope.spawn(|| {
            thread::sleep(Duration::from_millis(50));
            release.send(()).unwrap();
        });
        let guard = h
            .sending
            .pause_submissions(Duration::from_secs(20))
            .unwrap();
        assert!(running.join().unwrap());
        assert_eq!(
            h.state("b"),
            OperationState::Attempting,
            "its result was recorded"
        );
        assert!(!h.submit(T), "nothing starts after pause returns");
        drop(guard);
    });
    assert_eq!(h.state("c"), OperationState::Queued);
}

#[test]
fn an_operation_is_retried_at_most_once_even_by_concurrent_actions() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    h.automation.answer(Err(AutomationError::Denied));
    assert!(h.submit(T));
    let barrier = Barrier::new(8);
    let results: Vec<bool> = thread::scope(|scope| {
        let retries: Vec<_> = (0..8)
            .map(|n| {
                let (sending, barrier) = (&h.sending, &barrier);
                scope.spawn(move || {
                    barrier.wait();
                    sending.retry(&id(&format!("r{n}")), &id("a")).is_ok()
                })
            })
            .collect();
        retries
            .into_iter()
            .map(|retry| retry.join().unwrap())
            .collect()
    });
    assert_eq!(results.iter().filter(|ok| **ok).count(), 1);
    assert_eq!(h.count(), 2, "one retry row");
    let winner = results.iter().position(|ok| *ok).unwrap();
    h.sending
        .retry(&id(&format!("r{winner}")), &id("a"))
        .unwrap();
    assert!(matches!(
        h.sending.retry(&id("later"), &id("a")),
        Err(SendingError::InvalidState)
    ));
}

#[test]
fn a_send_replay_never_matches_a_retry_row() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    h.automation.answer(Err(AutomationError::Denied));
    assert!(h.submit(T));
    h.sending.retry(&id("r"), &id("a")).unwrap();
    assert!(matches!(
        h.sending.send(&id("r"), &dm(), "hi"),
        Err(SendingError::InvalidState)
    ));
}

#[test]
fn a_send_deletes_only_the_draft_it_sent() {
    let h = Harness::imported();
    let s = &h.sending;
    s.save_draft(&dm(), "newer").unwrap();
    s.send(&id("a"), &dm(), "older").unwrap();
    assert_eq!(s.draft(&dm()).unwrap().unwrap().body, "newer");
    s.save_draft(&dm(), "same").unwrap();
    s.send(&id("b"), &dm(), "same").unwrap();
    assert_eq!(s.draft(&dm()).unwrap(), None);
}

#[test]
fn a_second_worker_is_refused_until_the_first_stops() {
    let h = Harness::imported();
    let first = h.sending.start();
    let second = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| h.sending.start()));
    assert!(
        second.is_err(),
        "overlapping workers would split events and submissions"
    );
    first.stop();
    h.sending.start().stop();
}

#[test]
fn message_actions_come_from_messages_and_map_its_errors() {
    let h = Harness::new();
    let s = &h.sending;
    assert_eq!(s.message_actions("known").unwrap(), ["Heart", "Reply…"]);
    s.perform_message_action("known", "Heart").unwrap();
    assert!(matches!(
        s.perform_message_action("known", "Delete…"),
        Err(SendingError::ActionUnavailable)
    ));
    assert!(matches!(
        s.message_actions("missing"),
        Err(SendingError::MessageNotShown)
    ));
    s.tapback_emoji("known", "👍").unwrap();
    assert!(matches!(
        s.tapback_emoji("known", "🦄"),
        Err(SendingError::ActionUnavailable)
    ));
    s.reply_to_message("known", "On my way", &[]).unwrap();
    assert!(matches!(
        s.reply_to_message("missing", "On my way", &[]),
        Err(SendingError::MessageNotShown)
    ));
    assert!(matches!(
        s.reply_to_message("unconfirmed", "On my way", &[]),
        Err(SendingError::ReplyUnconfirmed)
    ));
    assert!(matches!(
        s.reply_to_message("known", " \n", &[]),
        Err(SendingError::EmptyBody)
    ));
    s.edit_message("known", "On my way!").unwrap();
    assert!(matches!(
        s.edit_message("unconfirmed", "On my way!"),
        Err(SendingError::ReplyUnconfirmed)
    ));
    assert!(matches!(
        s.edit_message("known", " \n"),
        Err(SendingError::EmptyBody)
    ));
    assert!(s.request_accessibility());
}

#[test]
fn a_message_that_mentions_people_goes_through_messages_own_field() {
    let h = Harness::imported();
    let s = &h.sending;
    // Messages is shown the conversation by its newest message with a bubble, which an event,
    // newer still, has none of.
    h.sent_message(2, "newest", SENT_AT + 5_000);
    let renamed = format!(
        "BEGIN;
         INSERT INTO message (ROWID, guid, handle_id, service, date, item_type, group_title)
             VALUES (3, '{}', 1, 'iMessage', {}, 2, 'Trip');
         INSERT INTO chat_message_join (chat_id, message_id) VALUES (1, 3);
         COMMIT;",
        guid(3),
        apple_ns(SENT_AT + 6_000)
    );
    h.chat.execute_batch(&renamed).unwrap();
    h.import.as_ref().unwrap().send(ImportCommand::Refresh);
    let id = h.store.conversation_by_key(&dm()).unwrap().id;
    wait_until(|| h.store.timeline(id, None, 5).unwrap().messages.len() == 3);

    let mentions = ["@alex".to_owned()];
    s.send_mention(&dm(), "@alex hi", &mentions).unwrap();
    let sent = (guid(2), "@alex hi [\"@alex\"]".to_owned());
    assert_eq!(h.automation.sent(), [sent]);
    assert!(s.operations(&dm()).unwrap().is_empty(), "no operation");
    let unknown = ConversationKey("dm:unknown".into());
    assert!(matches!(
        s.send_mention(&unknown, "@alex hi", &mentions),
        Err(SendingError::NotFound)
    ));
    assert!(matches!(
        s.send_mention(&dm(), " ", &mentions),
        Err(SendingError::EmptyBody)
    ));
}

#[test]
fn a_reply_or_a_mention_marks_its_conversation_read_in_messages() {
    let h = Harness::imported();
    let s = &h.sending;
    s.reply_to_message(&guid(1), "On my way", &[]).unwrap();
    s.send_mention(&dm(), "@alex hi", &["@alex".to_owned()])
        .unwrap();
    h.unread(1);
    s.reply_to_message(&guid(1), "On my way", &[]).unwrap();
    wait_until(|| h.automation.read() == [guid(1)]);
    s.send_mention(&dm(), "@alex hi", &["@alex".to_owned()])
        .unwrap();
    wait_until(|| h.automation.read() == [guid(1), guid(1)]);
    // Messages marks nothing else read: the sends before found nothing unread.
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(h.automation.read(), [guid(1), guid(1)]);
    s.reply_to_message("known", "On my way", &[]).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        h.automation.read().len(),
        2,
        "a message the store does not have"
    );
}

#[test]
fn a_conversation_starts_with_up_to_31_people_through_messages() {
    let h = Harness::new();
    let s = &h.sending;
    let people = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    s.start_conversation(&people(&["+15555550101", "sam@example.com"]), "Hi")
        .unwrap();
    s.start_conversation(&people(&["+15555550101"; 31]), "Hi")
        .unwrap();
    assert!(matches!(
        s.start_conversation(&people(&["+15555550199"]), "Hi"),
        Err(SendingError::ReplyUnconfirmed)
    ));
    assert!(matches!(
        s.start_conversation(&people(&["+15555550101"]), " "),
        Err(SendingError::EmptyBody)
    ));
    s.prepare_conversation(&people(&["+15555550101", "sam@example.com"]))
        .unwrap();
    for invalid in [
        vec![],
        vec!["+15555550101"; 32],
        vec!["+1 555 0101"],
        vec!["a@b,c@d"],
        vec!["known"],
    ] {
        for refused in [
            s.start_conversation(&people(&invalid), "Hi"),
            s.prepare_conversation(&people(&invalid)),
        ] {
            assert!(
                matches!(refused, Err(SendingError::InvalidRecipients)),
                "{invalid:?}"
            );
        }
    }
}

#[test]
fn a_group_gets_one_member_at_a_time_through_messages() {
    let h = Harness::imported();
    let s = &h.sending;
    let group = ["+15555550101".to_string(), "sam@example.com".to_string()];
    // An iMessage group of two others whose newest message came by text.
    h.chat
        .execute_batch(&format!(
            "INSERT INTO handle (ROWID, id, service) VALUES (2, 'sam@example.com', 'iMessage');
             INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name, display_name)
                 VALUES (2, 'iMessage;+;chat2', 43, 'chat2', 'iMessage', '');
             INSERT INTO chat_handle_join VALUES (2, 1), (2, 2);
             INSERT INTO message (ROWID, guid, text, handle_id, service, date, date_read,
                     date_delivered, is_from_me)
                 VALUES (2, '{}', 'hi all', 1, 'iMessage', {}, 0, 0, 0),
                        (3, '{}', 'by text', 1, 'SMS', {}, 0, 0, 0);
             INSERT INTO chat_message_join (chat_id, message_id) VALUES (2, 2), (2, 3);",
            guid(2),
            apple_ns(T),
            guid(3),
            apple_ns(T + 1000)
        ))
        .unwrap();
    h.import.as_ref().unwrap().send(ImportCommand::Refresh);
    wait_until(|| {
        h.store
            .conversation_with(&group)
            .is_ok_and(|found| found.is_some())
    });
    let key = h.store.conversation_with(&group).unwrap().unwrap().key;

    s.add_member(&key, "+15555550103").unwrap();
    let shown_by = (guid(2), "+15555550103".to_string());
    assert_eq!(h.automation.sent(), [shown_by], "its newest iMessage");
    assert!(matches!(
        s.add_member(&key, "+15555550199"),
        Err(SendingError::ReplyUnconfirmed)
    ));
    assert!(
        matches!(
            s.add_member(&dm(), "+15555550103"),
            Err(SendingError::ActionUnavailable)
        ),
        "a conversation of two gets no one"
    );
    assert!(matches!(
        s.add_member(&ConversationKey("dm:nobody".into()), "+15555550103"),
        Err(SendingError::NotFound)
    ));
    for invalid in ["", "+1 555 0101", "a@b,c@d"] {
        assert!(
            matches!(
                s.add_member(&key, invalid),
                Err(SendingError::InvalidRecipients)
            ),
            "{invalid:?}"
        );
    }
}
