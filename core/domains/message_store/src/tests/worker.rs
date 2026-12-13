//! The import worker thread: waiting for the source, events, refresh commands, and the wipe.

use std::fs;

use sm_imessage_db::fixture::guid;

use super::*;
use crate::{HistoryProgress, ImportCommand};

fn imported(h: &Harness) -> bool {
    matches!(
        h.store.coverage().map(|c| c.history),
        Ok(HistoryProgress::Complete { .. })
    )
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_worker_waits_for_messages_imports_refreshes_and_wipes() {
    let h = Harness::new([]);
    fs::remove_file(h.path()).unwrap();
    let events = h.store.events();
    let worker = h.store.start();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        events.try_iter().all(|event| event != StoreEvent::Ready),
        "no generation before chat.db is readable"
    );

    // Messages is set up: step 2 creates a generation, emits Ready, and the import follows.
    let chat = fixture::create(&h.path());
    for rowid in 1..=3 {
        fixture::message(&chat, rowid, &guid(rowid));
    }
    expect(&events, |event| *event == StoreEvent::Ready);
    expect(&events, |event| matches!(event, StoreEvent::Changed { .. }));
    wait_until(|| imported(&h));
    let key = ConversationKey(DM.into());
    h.store.pin(&key).unwrap();

    fixture::message(&chat, 4, &guid(4));
    assert!(worker.send(ImportCommand::Refresh));
    wait_until(|| h.rowids().contains(&4));

    // chat.db is recreated: the next read is refused, the store resets, and import starts over.
    let replacement = h.dir.path().join("replacement.db");
    let new = fixture::create(&replacement);
    fixture::message(&new, 1, &guid(1001));
    fs::rename(&replacement, h.path()).unwrap();
    assert!(worker.send(ImportCommand::Refresh));
    expect(&events, |event| *event == StoreEvent::Reset);
    expect(&events, |event| *event == StoreEvent::Ready);
    wait_until(|| imported(&h) && h.rowids() == [1]);
    let summary = h.store.conversation_by_key(&key).unwrap();
    assert!(summary.pinned, "pins survive a re-import");
    assert_eq!(summary.preview.as_deref(), Some("message 1"));
    worker.stop();
}

#[test]
fn names_clear_on_revocation_while_chat_db_is_unreadable() {
    let h = Harness::new(1..=2);
    h.contacts.add("+15555550101", "c1", "Alex Kim");
    h.store.request_contacts_access();
    h.sync(NOW);
    let named = |h: &Harness| -> i64 {
        h.query(
            "SELECT count(*) FROM participant WHERE contact_name IS NOT NULL",
            [],
        )
    };
    assert_eq!(named(&h), 1);
    fs::remove_file(h.path()).unwrap();
    let worker = h.store.start();
    h.contacts.set_access(sm_contacts::Access::Denied);
    h.contacts.notify();
    wait_until(|| named(&h) == 0);
    worker.stop();
}

#[test]
fn a_throttled_coverage_change_is_emitted_without_waiting_for_the_next_refresh() {
    let h = Harness::new(1..=2);
    let worker = h.store.start();
    wait_until(|| {
        let coverage = h.store.coverage().unwrap();
        coverage.last_reconciled_at.is_some()
    });
    // Let the worker settle into its 60 s wait for the next refresh.
    std::thread::sleep(Duration::from_millis(1100));
    let events = h.store.events();
    h.store.0.coverage_changed();
    events.try_iter().for_each(drop);
    // Within a second of the last emission: held back, while the idle worker waits 60 s for its
    // next refresh.
    h.store.0.coverage_changed();
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut held_back = 0;
    while let Ok(event) = events.recv_deadline(deadline) {
        held_back += usize::from(event == StoreEvent::CoverageChanged);
    }
    assert_eq!(held_back, 1);
    worker.stop();
}

#[test]
fn contacts_refresh_periodically_without_notifications_and_retry_failed_reads() {
    let h = Harness::new(1..=2);
    h.contacts.add("+15555550101", "c1", "Alex");
    h.store.request_contacts_access();
    h.sync(NOW);
    let id = h.conversation(DM);
    let participant = h.store.conversation(id).unwrap().members[0].participant;
    let now = Instant::now();
    let mut sync = service::ContactSync::new(now);
    sync.refresh(&h.store.0, now).unwrap();
    h.contacts.add("+15555550101", "c1", "Alex Renamed");
    sync.refresh(&h.store.0, now + Duration::from_secs(59))
        .unwrap();
    assert_eq!(h.store.conversation(id).unwrap().title, "Alex");
    sync.refresh(&h.store.0, now + Duration::from_secs(60))
        .unwrap();
    assert_eq!(h.store.conversation(id).unwrap().title, "Alex Renamed");

    h.contacts.set_unavailable(true);
    sync.refresh(&h.store.0, now + Duration::from_secs(120))
        .unwrap();
    assert_eq!(
        h.store.conversation(id).unwrap().title,
        "Alex Renamed",
        "failed reads preserve the last good names"
    );
    h.contacts.set_unavailable(false);
    let details = sm_contacts::ContactDetails {
        photo: Some("data:image/png;base64,photo".into()),
        fields: vec![sm_contacts::ContactField {
            kind: "email".into(),
            label: "work".into(),
            value: "alex@example.com".into(),
        }],
    };
    h.contacts.set_details("+15555550101", details.clone());
    let events = h.store.events();
    sync.refresh(&h.store.0, now + Duration::from_secs(125))
        .unwrap();
    assert_eq!(h.store.contact_details(participant).unwrap(), Some(details));
    assert!(
        events.try_iter().any(|event| event
            == StoreEvent::Changed {
                conversations: vec![id]
            }),
        "profile-only changes invalidate the UI"
    );

    h.contacts.remove("+15555550101");
    sync.refresh(&h.store.0, now + Duration::from_secs(185))
        .unwrap();
    assert_eq!(h.store.conversation(id).unwrap().title, "+15555550101");
    assert_eq!(h.store.contact_details(participant).unwrap(), None);
}

#[test]
fn contact_notifications_update_names_and_profiles_while_messages_are_unavailable() {
    let h = Harness::new(1..=2);
    h.contacts.add("+15555550101", "c1", "Alex");
    h.store.request_contacts_access();
    h.sync(NOW);
    let id = h.conversation(DM);
    let participant = h.store.conversation(id).unwrap().members[0].participant;
    fs::remove_file(h.path()).unwrap();
    let worker = h.store.start();
    h.contacts.add("+15555550101", "c1", "Alex Renamed");
    h.contacts.notify();
    wait_until(|| h.store.conversation(id).unwrap().title == "Alex Renamed");
    let details = sm_contacts::ContactDetails {
        photo: Some("data:image/jpeg;base64,new".into()),
        fields: vec![],
    };
    h.contacts.set_details("+15555550101", details.clone());
    h.contacts.notify();
    wait_until(|| h.store.contact_details(participant).unwrap() == Some(details.clone()));
    // No notification on revocation: the worker still checks access while idle.
    h.contacts.set_access(sm_contacts::Access::Denied);
    assert_eq!(h.store.contact_details(participant).unwrap(), None);
    wait_until(|| h.store.conversation(id).unwrap().members[0].name.is_none());
    let saved: i64 = h.query(
        "SELECT count(*) FROM participant WHERE contact_details IS NOT NULL",
        [],
    );
    assert_eq!(saved, 0, "revocation removes persisted photos and fields");
    worker.stop();
}

#[test]
fn contacts_failures_do_not_stop_message_import() {
    let h = Harness::new(1..=2);
    h.contacts.set_access(sm_contacts::Access::Authorized);
    h.contacts.set_unavailable(true);
    let worker = h.store.start();
    wait_until(|| imported(&h));
    assert_eq!(h.rowids(), vec![1, 2]);
    h.contacts.add("+15555550101", "c1", "Alex");
    h.contacts.set_unavailable(false);
    h.contacts.notify();
    wait_until(|| {
        h.store
            .conversation_by_key(&ConversationKey(DM.into()))
            .unwrap()
            .title
            == "Alex"
    });
    worker.stop();
}

#[test]
fn permission_changes_are_detected_while_a_ready_worker_is_idle() {
    let h = Harness::new(1..=2);
    h.contacts.add("+15555550101", "c1", "Alex");
    h.store.request_contacts_access();
    let worker = h.store.start();
    wait_until(|| h.store.coverage().unwrap().last_reconciled_at.is_some());
    let id = h.conversation(DM);
    assert_eq!(h.store.conversation(id).unwrap().title, "Alex");
    h.contacts.set_access(sm_contacts::Access::Denied);
    // No notification or import command wakes the worker.
    wait_until(|| h.store.conversation(id).unwrap().members[0].name.is_none());
    worker.stop();
}

#[test]
fn departed_message_and_reaction_senders_invalidate_their_conversations() {
    let h = Harness::new(1..=3);
    h.exec("INSERT INTO handle (ROWID, id, service) VALUES (2, 'former@example.com', 'iMessage'), (3, 'reactor@example.com', 'iMessage');
        UPDATE message SET handle_id = 2 WHERE ROWID = 2;
        UPDATE message SET handle_id = 3 WHERE ROWID = 3;");
    h.set(3, "associated_message_type", &2000_i64).set(
        3,
        "associated_message_guid",
        &format!("p:0/{}", guid(1)),
    );
    h.contacts
        .add("former@example.com", "former", "Former member");
    h.contacts
        .add("reactor@example.com", "reactor", "Reaction sender");
    h.store.request_contacts_access();
    h.sync(NOW);
    let id = h.conversation(DM);
    assert_eq!(
        h.store.conversation(id).unwrap().members.len(),
        1,
        "neither sender is a current member"
    );
    for (address, contact_id, name) in [
        ("former@example.com", "former", "Former renamed"),
        ("reactor@example.com", "reactor", "Reactor renamed"),
    ] {
        let events = h.store.events();
        h.contacts.add(address, contact_id, name);
        service::refresh_names(&h.store.0).unwrap();
        assert!(events.try_iter().any(|event| event
            == StoreEvent::Changed {
                conversations: vec![id]
            }));
    }
    let timeline = h.store.timeline(id, None, 10).unwrap();
    assert_eq!(
        timeline
            .messages
            .iter()
            .find(|m| m.guid == guid(2))
            .unwrap()
            .sender
            .as_ref()
            .unwrap()
            .name
            .as_deref(),
        Some("Former renamed")
    );
    assert_eq!(
        timeline
            .messages
            .iter()
            .find(|m| m.guid == guid(1))
            .unwrap()
            .reactions[0]
            .sender
            .as_ref()
            .unwrap()
            .name
            .as_deref(),
        Some("Reactor renamed")
    );
}
