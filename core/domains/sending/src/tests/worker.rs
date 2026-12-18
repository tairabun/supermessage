//! Submission, observation, recovery, and the reset rule; the last test runs the worker thread.

use super::*;
use crate::{FailureCode, domain::Transition, service};

fn failure(h: &Harness, name: &str) -> Option<FailureCode> {
    h.row(name).failure
}

#[test]
fn automation_results_map_to_states() {
    let h = Harness::imported();
    let answers = [
        Ok(()),
        Err(AutomationError::Denied),
        Err(AutomationError::Script(-1708)),
        Err(AutomationError::Timeout),
    ];
    // ChatNotFound: a_one_to_one_chat_messages_has_not_loaded_is_sent_to_its_person.
    for (n, answer) in answers.into_iter().enumerate() {
        h.sending.send(&id(&n.to_string()), &dm(), "hi").unwrap();
        h.automation.answer(answer);
        assert!(h.submit(T));
    }
    assert!(!h.submit(T), "the queue is empty");
    let submitted = h.row("0");
    assert_eq!(submitted.state, OperationState::Attempting);
    assert_eq!(
        (submitted.attempted_at, submitted.submitted_at),
        (Some(T), Some(T))
    );
    assert_eq!(submitted.target_chat_guid.as_deref(), Some(fixture::CHAT));
    assert_eq!(failure(&h, "1"), Some(FailureCode::AutomationDenied));
    assert_eq!(failure(&h, "2"), Some(FailureCode::AutomationFailed));
    assert_eq!(
        (h.state("3"), h.row("3").submitted_at),
        (OperationState::Unknown, None)
    );
    assert_eq!(
        h.automation.sent(),
        vec![(fixture::CHAT.to_owned(), "hi".to_owned()); 4]
    );
}

#[test]
fn a_one_to_one_chat_messages_has_not_loaded_is_sent_to_its_person() {
    let h = Harness::imported();
    let answers = [
        // Reached through its person.
        vec![Err(AutomationError::ChatNotFound), Ok(())],
        // Messages has neither.
        vec![
            Err(AutomationError::ChatNotFound),
            Err(AutomationError::ChatNotFound),
        ],
        // Anything but "no such chat" may have sent, or will fail the same way: no second send.
        vec![Err(AutomationError::Timeout)],
        vec![Err(AutomationError::Denied)],
    ];
    for (n, answers) in answers.iter().enumerate() {
        h.sending.send(&id(&n.to_string()), &dm(), "hi").unwrap();
        answers
            .iter()
            .for_each(|&answer| h.automation.answer(answer));
        assert!(h.submit(T));
    }
    assert_eq!(
        (
            h.state("0"),
            h.row("0").submitted_at,
            h.row("0").target_chat_guid
        ),
        (
            OperationState::Attempting,
            Some(T),
            Some(fixture::CHAT.to_owned())
        )
    );
    assert_eq!(failure(&h, "1"), Some(FailureCode::TargetMissing));
    assert_eq!(h.state("2"), OperationState::Unknown);
    assert_eq!(failure(&h, "3"), Some(FailureCode::AutomationDenied));
    let to = |recipient: &str| (recipient.to_owned(), "hi".to_owned());
    assert_eq!(
        h.automation.sent(),
        [
            fixture::CHAT,
            PERSON,
            fixture::CHAT,
            PERSON,
            fixture::CHAT,
            fixture::CHAT
        ]
        .map(to)
    );
}

#[test]
fn the_target_is_revalidated_before_automation_runs() {
    let h = Harness::imported();
    for name in ["generation", "recipients", "missing"] {
        h.sending.send(&id(name), &dm(), name).unwrap();
    }
    // Queued against an earlier generation, with no Reset seen.
    h.exec("UPDATE outgoing_operation SET generation_id = 0 WHERE id = 'generation'");
    h.exec("UPDATE outgoing_operation SET recipients_json = '[\"+15555550199\"]' WHERE id = 'recipients'");
    h.exec(
        "UPDATE outgoing_operation SET conversation_key = 'dm:+19995550100' WHERE id = 'missing'",
    );
    (0..3).for_each(|_| assert!(h.submit(T)));
    assert_eq!(failure(&h, "generation"), Some(FailureCode::SourceReplaced));
    assert_eq!(
        failure(&h, "recipients"),
        Some(FailureCode::RecipientsChanged)
    );
    assert_eq!(failure(&h, "missing"), Some(FailureCode::TargetMissing));
    assert!(h.automation.sent().is_empty(), "nothing was sent");
}

#[test]
fn reset_fails_only_queued_operations_of_other_generations() {
    let h = Harness::imported();
    for name in ["old", "current", "attempting"] {
        h.sending.send(&id(name), &dm(), name).unwrap();
    }
    h.exec("UPDATE outgoing_operation SET generation_id = 0 WHERE id IN ('old', 'attempting')");
    h.sending
        .0
        .transition(&id("attempting"), Transition::Attempt, T)
        .unwrap();
    service::fail_replaced(&h.sending.0, T).unwrap();
    assert_eq!(failure(&h, "old"), Some(FailureCode::SourceReplaced));
    assert_eq!(h.state("current"), OperationState::Queued);
    assert_eq!(h.state("attempting"), OperationState::Attempting);
}

#[test]
fn three_identical_sends_are_observed_in_order() {
    let h = Harness::imported();
    for (n, name) in ["a", "b", "c"].into_iter().enumerate() {
        h.sending.send(&id(name), &dm(), "on my way").unwrap();
        assert!(h.submit(T + n as i64 * 1000));
    }
    h.sent_message(10, "on my way", T + 500);
    h.sent_message(11, "on my way", T + 1500);
    h.sent_message(12, "on my way", T + 2500);
    let events = h.sending.events();
    h.observe(T + 10_000);
    for (name, rowid) in [("a", 10), ("b", 11), ("c", 12)] {
        assert_eq!(h.stored(name), ("observed".into(), None, Some(guid(rowid))));
        expect(&events, name, OperationState::Observed);
    }
    assert!(
        h.sending.operations(&dm()).unwrap().is_empty(),
        "observed sends show as messages"
    );
}

#[test]
fn a_local_read_marks_messages_without_sending() {
    let h = Harness::imported();
    let worker = h.sending.start();
    h.unread(1);
    h.store.mark_read(&dm(), SENT_AT + 1000).unwrap();
    wait_until(|| h.automation.read() == [guid(1)]);
    assert!(!h.store.conversation_by_key(&dm()).unwrap().unread);

    fixture::message(&h.chat, 2, &guid(2));
    h.unread(2);
    assert!(h.store.conversation_by_key(&dm()).unwrap().unread);
    h.store.mark_read(&dm(), SENT_AT + 2000).unwrap();
    wait_until(|| h.automation.read().len() >= 2);
    worker.stop();
    assert_eq!(h.automation.read(), [guid(1), guid(2)]);
    assert!(h.automation.sent().is_empty());
    assert_eq!(h.count(), 0);
}

#[test]
fn a_pending_read_does_not_clear_a_newer_unread_message() {
    let h = Harness::imported();
    h.unread(1);
    h.store.mark_read(&dm(), SENT_AT + 1000).unwrap();
    fixture::message(&h.chat, 2, &guid(2));
    h.unread(2);

    // The worker sees both reads in order. Only the second may act on the newer message.
    h.store.mark_read(&dm(), SENT_AT + 2000).unwrap();
    let worker = h.sending.start();
    wait_until(|| !h.automation.read().is_empty());
    worker.stop();
    assert_eq!(h.automation.read(), [guid(2)]);
}

#[test]
fn an_observed_send_marks_its_conversation_read_in_messages_unless_a_newer_message_is_unread() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    assert!(h.submit(T));
    h.sent_message(10, "hi", T + 500);
    h.observe(T + 10_000);
    assert_eq!(h.state("a"), OperationState::Observed);
    assert!(
        h.automation.read().is_empty(),
        "Messages marks nothing unread"
    );

    h.unread(1);
    h.sending.send(&id("b"), &dm(), "again").unwrap();
    assert!(h.submit(T + 1000));
    h.sent_message(11, "again", T + 1500);
    h.observe(T + 10_000);
    assert_eq!(
        h.automation.read(),
        [guid(1)],
        "shown by its newest unread message"
    );
    h.observe(T + 20_000);
    assert_eq!(h.automation.read(), [guid(1)], "once, as it is observed");

    // A message that arrives after the send stays unread.
    fixture::message(&h.chat, 200, &guid(200));
    h.unread(200);
    h.sending.send(&id("c"), &dm(), "later").unwrap();
    assert!(h.submit(T + 2000));
    h.sent_message(201, "later", T + 2500);
    h.observe(T + 10_000);
    assert_eq!(h.state("c"), OperationState::Observed);
    assert_eq!(h.automation.read(), [guid(1)]);
}

#[test]
fn a_same_text_message_outside_the_window_is_not_evidence() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    assert!(h.submit(T));
    h.sent_message(10, "hi", T - 5_001);
    h.sent_message(11, "hi", T + 5 * 60_000 + 1);
    h.sent_message(12, "hi!", T + 1000);
    h.observe(T + 30 * 60_000);
    assert_eq!(h.stored("a"), ("unknown".into(), None, None));
}

#[test]
fn a_submission_unobserved_for_60_s_is_unknown_until_its_message_arrives() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    assert!(h.submit(T));
    h.observe(T + 60_000);
    assert_eq!(h.state("a"), OperationState::Attempting, "not yet 60 s");
    h.observe(T + 60_001);
    assert_eq!(h.state("a"), OperationState::Unknown);
    // The message is imported late, but was sent inside the window.
    h.sent_message(10, "hi", T + 3000);
    h.observe(T + 10 * 60_000);
    assert_eq!(h.stored("a"), ("observed".into(), None, Some(guid(10))));
}

#[test]
fn a_crash_during_an_attempt_becomes_unknown_at_startup_and_is_never_resent() {
    let h = Harness::imported();
    h.sending.send(&id("crashed"), &dm(), "maybe sent").unwrap();
    // The process died after step 1 committed.
    h.sending
        .0
        .transition(&id("crashed"), Transition::Attempt, T)
        .unwrap();
    let events = h.sending.events();
    let worker = h.sending.start();
    expect(&events, "crashed", OperationState::Unknown);
    h.sending.send(&id("next"), &dm(), "next").unwrap();
    wait_until(|| h.row("next").submitted_at.is_some());
    worker.stop();
    assert_eq!(h.state("crashed"), OperationState::Unknown);
    assert_eq!(
        h.automation.sent(),
        [(fixture::CHAT.to_owned(), "next".to_owned())]
    );
}

#[test]
fn the_worker_waits_for_ready_then_submits_and_observes_on_change() {
    let mut h = Harness::imported();
    h.import.take().unwrap().stop();
    // A launch: this Sending subscribes after the last `Ready`.
    let outgoing = h.sending.0.outgoing.clone();
    let sending = Sending::with_automation(
        h.db.clone(),
        outgoing,
        h.store.clone(),
        h.automation.clone(),
    );
    let events = sending.events();
    let worker = sending.start();
    sending.send(&id("a"), &dm(), "hello").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        h.state("a"),
        OperationState::Queued,
        "nothing is submitted before Ready"
    );

    h.import = Some(h.store.start());
    expect(&events, "a", OperationState::Attempting);
    wait_until(|| h.row("a").submitted_at.is_some());
    let attempted_at = h.row("a").attempted_at.unwrap();
    h.sent_message(10, "hello", attempted_at);
    expect(&events, "a", OperationState::Observed);
    worker.stop();
    assert_eq!(h.stored("a"), ("observed".into(), None, Some(guid(10))));
}

#[test]
fn a_file_is_handed_to_messages_as_its_staged_copy_and_observed_by_its_name() {
    let h = Harness::imported();
    let (a, b) = (h.send_photo("a"), h.send_photo("b"));
    assert!(h.submit(T));
    assert!(h.submit(T));
    let chat = fixture::CHAT.to_owned();
    assert_eq!(
        h.automation.sent(),
        [&a, &b].map(|file| (chat.clone(), file.to_str().unwrap().to_owned()))
    );
    // Neither the name as text nor another file is evidence.
    h.sent_message(10, "photo.png", T + 1000);
    h.sent_file(11, "other.png", T + 1000);
    h.observe(T + 2000);
    assert_eq!(h.state("a"), OperationState::Attempting);
    h.sent_file(12, "photo.png", T + 2000);
    h.observe(T + 3000);
    assert_eq!(h.stored("a"), ("observed".into(), None, Some(guid(12))));
    assert_eq!(h.state("b"), OperationState::Attempting, "in order");
}

#[test]
fn a_file_no_longer_staged_fails_without_reaching_messages() {
    let h = Harness::imported();
    std::fs::remove_file(h.send_photo("a")).unwrap();
    assert!(h.submit(T));
    assert_eq!(failure(&h, "a"), Some(FailureCode::AutomationFailed));
    assert!(h.automation.sent().is_empty(), "nothing was sent");
}

#[test]
fn a_staged_copy_is_removed_only_by_a_start_that_finds_no_open_operation_holding_it() {
    let h = Harness::imported();
    let (sent, failed) = (h.send_photo("a"), h.send_photo("b"));
    let left = h.staged("c", "left.png");
    h.sending.attach_data(&id("c"), "left.png", b"png").unwrap();
    h.automation.answer(Ok(()));
    h.automation.answer(Err(AutomationError::Script(-1708)));
    assert!(h.submit(T));
    assert!(h.submit(T));
    h.sending.retry(&id("r"), &id("b")).unwrap();
    assert_eq!(h.row("r").attachment, h.row("b").attachment);
    h.sent_file(10, "photo.png", T + 1000);
    h.observe(T + 2000);
    h.sending.dismiss(&id("b")).unwrap();
    assert_eq!(h.state("a"), OperationState::Observed);
    assert!(
        sent.exists() && failed.exists() && left.exists(),
        "Messages may still be reading a copy whose message is already there"
    );

    h.sending.start().stop();
    assert!(!sent.exists(), "observed");
    assert!(!left.exists(), "never queued");
    assert!(failed.exists(), "its retry is still to be observed");
}

#[test]
fn only_the_current_generations_operations_are_observed() {
    let h = Harness::imported();
    h.sending.send(&id("old"), &dm(), "hi").unwrap();
    h.automation.answer(Err(AutomationError::Timeout));
    assert!(h.submit(T));
    // Queued against a generation a replaced chat.db has since wiped.
    h.exec("UPDATE outgoing_operation SET generation_id = 0 WHERE id = 'old'");
    h.sent_message(10, "hi", T + 1000);
    h.observe(T + 10_000);
    assert_eq!(h.stored("old"), ("unknown".into(), None, None));
}

/// Makes every update of `column` on the app database's writer connection fail, as a full disk
/// would; `drop` removes it.
fn fail_updates(h: &Harness, column: &str) {
    h.exec(&format!(
        "CREATE TEMP TRIGGER fail_{column} BEFORE UPDATE OF {column} ON outgoing_operation
         BEGIN SELECT RAISE(ABORT, 'disk'); END"
    ));
}

#[test]
fn an_attempt_that_fails_before_automation_is_requeued_and_sent_once() {
    let h = Harness::imported();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    let events = h.sending.events();
    fail_updates(&h, "target_chat_guid");
    assert!(h.submit(T));
    expect(&events, "a", OperationState::Queued);
    let row = h.row("a");
    assert_eq!(
        (row.state, row.attempted_at),
        (OperationState::Queued, None)
    );
    assert!(h.automation.sent().is_empty(), "automation never ran");
    h.exec("DROP TRIGGER fail_target_chat_guid");
    assert!(h.submit(T + 1000));
    assert!(!h.submit(T + 2000));
    assert_eq!(h.row("a").submitted_at, Some(T + 1000));
    assert_eq!(h.automation.sent().len(), 1);
}

#[test]
fn a_result_that_fails_to_record_is_retried_without_sending_again() {
    let h = Harness::imported();
    fail_updates(&h, "submitted_at");
    let worker = h.sending.start();
    h.sending.send(&id("a"), &dm(), "hi").unwrap();
    h.sending.send(&id("b"), &dm(), "next").unwrap();
    wait_until(|| h.automation.sent().len() == 1);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        h.state("b"),
        OperationState::Queued,
        "nothing new while a result is unrecorded"
    );
    assert!(matches!(
        h.sending.pause_submissions(Duration::from_millis(50)),
        Err(crate::SendingError::Busy)
    ));
    h.exec("DROP TRIGGER fail_submitted_at");
    wait_until(|| h.row("b").submitted_at.is_some());
    worker.stop();
    assert!(h.row("a").submitted_at.is_some());
    assert_eq!(h.state("a"), OperationState::Attempting);
    let bodies: Vec<String> = h
        .automation
        .sent()
        .into_iter()
        .map(|(_, body)| body)
        .collect();
    assert_eq!(bodies, ["hi", "next"], "each sent exactly once");
}
