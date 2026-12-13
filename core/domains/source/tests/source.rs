//! `Source` against synthetic `chat.db` fixtures in temporary directories.

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{Connection, params};
use sm_imessage_db::fixture::{self, guid};
use sm_source::{
    Anchor, Bounds, Continuity, RangeRead, Source, SourceError, SourceEvent, SourceStatus,
    model::{Availability, Batch, DecodeErrorCode, RowId},
};
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    db: Connection,
}

impl Fixture {
    /// A `chat.db` holding `rowids`, each with `guid(rowid + salt)`.
    fn new(rowids: &[RowId], salt: i64) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let db = build(&dir.path().join("chat.db"), rowids, salt);
        Fixture { dir, db }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("chat.db")
    }

    fn source(&self) -> Source {
        Source::open(self.path())
    }
}

fn build(path: &Path, rowids: &[RowId], salt: i64) -> Connection {
    let db = fixture::create(path);
    for &rowid in rowids {
        fixture::message(&db, rowid, &guid(rowid + salt));
    }
    db
}

fn anchors(rowids: &[RowId], salt: i64) -> Vec<Anchor> {
    rowids
        .iter()
        .map(|&rowid| Anchor {
            rowid,
            guid: guid(rowid + salt),
        })
        .collect()
}

fn rowids(read: &RangeRead<Batch>) -> (Vec<RowId>, RowId, bool) {
    let rows = read.items.rows.iter().map(|row| row.rowid).collect();
    (rows, read.covered_to, read.done)
}

fn wait_for(events: &crossbeam_channel::Receiver<SourceEvent>, expected: SourceEvent) {
    while let Ok(event) = events.recv_timeout(Duration::from_secs(10)) {
        if event == expected {
            return;
        }
    }
    panic!("no {expected:?}");
}

#[test]
fn status_reports_each_variant_and_reads_fail_instead_of_returning_nothing() {
    let ready = Fixture::new(&[1], 0);
    assert_eq!(ready.source().status(), SourceStatus::Ready);

    let missing = tempfile::tempdir().unwrap();
    let source = Source::open(missing.path().join("chat.db"));
    assert_eq!(source.status(), SourceStatus::MessagesNotSetUp);
    assert!(matches!(
        source.read_new(&[], 0, 10),
        Err(SourceError::Unavailable(SourceStatus::MessagesNotSetUp))
    ));

    let denied = Fixture::new(&[1], 0);
    fs::set_permissions(denied.path(), fs::Permissions::from_mode(0o000)).unwrap();
    assert_eq!(denied.source().status(), SourceStatus::NeedsFullDiskAccess);

    let old = Fixture::new(&[1], 0);
    old.db
        .execute_batch("ALTER TABLE message DROP COLUMN thread_originator_guid")
        .unwrap();
    let unsupported = SourceStatus::UnsupportedSchema {
        missing_columns: vec!["message.thread_originator_guid".into()],
    };
    assert_eq!(old.source().status(), unsupported);
    assert!(matches!(
        old.source().inventory(&[], 0, 10),
        Err(SourceError::Unavailable(status)) if status == unsupported
    ));

    let garbage = tempfile::tempdir().unwrap();
    fs::write(garbage.path().join("chat.db"), [7; 4096]).unwrap();
    assert_eq!(
        Source::open(garbage.path().join("chat.db")).status(),
        SourceStatus::Unreadable {
            code: "sqlite.NotADatabase".into()
        }
    );
}

#[test]
fn the_poller_reports_when_chat_db_appears() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.db");
    let source = Source::open(path.clone());
    let events = source.events();
    assert_eq!(source.status(), SourceStatus::MessagesNotSetUp);
    build(&path, &[1], 0);
    wait_for(&events, SourceEvent::StatusChanged(SourceStatus::Ready));
}

#[test]
fn writes_to_chat_db_emit_changed() {
    let fixture = Fixture::new(&[1], 0);
    let source = fixture.source();
    let events = source.events();
    assert_eq!(source.status(), SourceStatus::Ready);
    // Let the watcher start before writing.
    std::thread::sleep(Duration::from_millis(500));
    // Through the fixture's open connection: Messages never closes `chat.db` after a write.
    fixture::message(&fixture.db, 2, &guid(2));
    wait_for(&events, SourceEvent::Changed);
}

#[test]
fn a_deleted_chat_db_is_reported_while_ready() {
    let fixture = Fixture::new(&[1], 0);
    let source = fixture.source();
    let events = source.events();
    assert_eq!(source.status(), SourceStatus::Ready);
    // Let the watcher start; while `Ready` the 2 s poll does not run, so only the hint can tell.
    std::thread::sleep(Duration::from_millis(500));
    fs::remove_file(fixture.path()).unwrap();
    wait_for(
        &events,
        SourceEvent::StatusChanged(SourceStatus::MessagesNotSetUp),
    );
}

#[test]
fn continuity_applies_each_rule() {
    let anchors = anchors(&[5, 2], 0);
    let current = Fixture::new(&[1, 2, 3, 4, 5], 0);
    let source = current.source();
    assert_eq!(source.continuity(&anchors).unwrap(), Continuity::Same);
    assert_eq!(
        source.continuity(&[]).unwrap(),
        Continuity::Same,
        "empty anchors"
    );

    // New messages above the newest anchor, then the newest anchor deleted: still the same file.
    fixture::message(&current.db, 6, &guid(6));
    current
        .db
        .execute("DELETE FROM message WHERE ROWID = 5", [])
        .unwrap();
    assert_eq!(source.continuity(&anchors).unwrap(), Continuity::Same);

    // 1: restored from an older copy; its counter is below the newest anchor.
    let restored = Fixture::new(&[1, 2, 3], 0);
    assert_eq!(
        restored.source().continuity(&anchors).unwrap(),
        Continuity::Replaced
    );

    // 2: recreated; the anchor rows hold other GUIDs.
    let recreated = Fixture::new(&[1, 2, 3, 4, 5], 1000);
    assert_eq!(
        recreated.source().continuity(&anchors).unwrap(),
        Continuity::Replaced
    );

    // 4: a different file without any anchor row.
    let different = Fixture::new(&[100, 101], 0);
    assert_eq!(
        different.source().continuity(&anchors).unwrap(),
        Continuity::Replaced
    );

    for source in [restored.source(), recreated.source(), different.source()] {
        assert!(matches!(
            source.read_new(&anchors, 5, 10),
            Err(SourceError::Replaced)
        ));
        assert!(matches!(
            source.read_rows(&anchors, &[1]),
            Err(SourceError::Replaced)
        ));
        assert!(matches!(source.chats(&anchors), Err(SourceError::Replaced)));
    }
}

#[test]
fn a_file_swapped_between_reads_is_never_read_under_the_old_anchors() {
    let fixture = Fixture::new(&[1, 2, 3], 0);
    let source = fixture.source();
    let old = anchors(&[3, 1], 0);
    assert_eq!(rowids(&source.read_new(&old, 0, 10).unwrap()).0, [1, 2, 3]);

    let replacement = fixture.dir.path().join("replacement.db");
    build(&replacement, &[1, 2, 3, 4], 1000);
    fs::rename(&replacement, fixture.path()).unwrap();

    assert!(matches!(
        source.read_new(&old, 0, 10),
        Err(SourceError::Replaced)
    ));
    let new = anchors(&[4, 1], 1000);
    assert_eq!(rowids(&source.read_new(&new, 3, 10).unwrap()).0, [4]);
}

#[test]
fn reads_follow_order_limits_and_cover_gaps() {
    let fixture = Fixture::new(&[2, 3, 7, 9], 0);
    let source = fixture.source();
    let anchors = anchors(&[9], 0);

    assert_eq!(
        rowids(&source.read_new(&anchors, 0, 2).unwrap()),
        (vec![2, 3], 3, false)
    );
    assert_eq!(
        rowids(&source.read_new(&anchors, 3, 2).unwrap()),
        (vec![7, 9], 9, true)
    );
    assert_eq!(
        rowids(&source.read_new(&anchors, 9, 5).unwrap()),
        (vec![], 9, true)
    );

    assert_eq!(
        rowids(&source.read_history(&anchors, 100, 3).unwrap()),
        (vec![9, 7, 3], 3, false)
    );
    assert_eq!(
        rowids(&source.read_history(&anchors, 3, 3).unwrap()),
        (vec![2], 2, true)
    );

    assert_eq!(
        rowids(&source.read_range(&anchors, 1, 8, 2).unwrap()),
        (vec![2, 3], 3, false)
    );
    assert_eq!(
        rowids(&source.read_range(&anchors, 4, 8, 2).unwrap()),
        (vec![7], 8, true)
    );
    assert_eq!(
        rowids(&source.read_range(&anchors, 3, 7, 2).unwrap()),
        (vec![3, 7], 7, true)
    );

    let batch = source.read_new(&anchors, 0, 1).unwrap().items;
    assert_eq!(batch.chats.len(), 1, "every chat a returned row belongs to");
    assert_eq!(batch.chats[0].guid, fixture::CHAT);

    assert_eq!(
        source.bounds().unwrap(),
        Some(Bounds {
            min_rowid: 2,
            max_rowid: 9
        })
    );
    assert_eq!(Fixture::new(&[], 0).source().bounds().unwrap(), None);
}

#[test]
fn arguments_outside_their_range_are_invalid() {
    let fixture = Fixture::new(&[1], 0);
    let source = fixture.source();
    let invalid = |result: Result<(), SourceError>| {
        assert!(matches!(result, Err(SourceError::InvalidArgument)));
    };
    invalid(source.read_new(&[], 0, 0).map(drop));
    invalid(source.read_history(&[], 10, 1001).map(drop));
    invalid(source.read_range(&[], 0, 10, 5001).map(drop));
    invalid(source.inventory(&[], 0, 0).map(drop));
    invalid(source.read_rows(&[], &[1; 1001]).map(drop));
    invalid(source.read_new(&anchors(&[1; 17], 0), 0, 10).map(drop));
    invalid(source.continuity(&anchors(&[1; 17], 0)).map(drop));
    assert!(source.read_new(&anchors(&[1; 16], 0), 0, 1000).is_ok());
    assert!(source.read_range(&[], 0, 10, 5000).is_ok());
}

#[test]
fn read_rows_skips_rows_that_no_longer_exist() {
    let fixture = Fixture::new(&[2, 3, 7], 0);
    fixture
        .db
        .execute("DELETE FROM message WHERE ROWID = 3", [])
        .unwrap();
    let batch = fixture
        .source()
        .read_rows(&anchors(&[7], 0), &[7, 3, 2, 4])
        .unwrap();
    assert_eq!(
        batch.rows.iter().map(|row| row.rowid).collect::<Vec<_>>(),
        [2, 7]
    );
    assert!(batch.failures.is_empty());
}

#[test]
fn inventory_reports_undecodable_rows_as_failures() {
    let fixture = Fixture::new(&[1, 2, 3], 0);
    fixture
        .db
        .execute(
            "UPDATE message SET text = NULL, attributedBody = ?1 WHERE ROWID = 2",
            params![b"\x04\x0bnot a stream".as_slice()],
        )
        .unwrap();
    let source = fixture.source();
    let anchors = anchors(&[3], 0);
    let inventory = source.inventory(&anchors, 2, 5000).unwrap();
    assert_eq!((inventory.covered_to, inventory.done), (3, true));
    let entries: Vec<_> = inventory.items.entries.iter().map(|e| e.rowid).collect();
    assert_eq!(entries, [3]);
    assert_eq!(inventory.items.failures.len(), 1);
    assert_eq!(inventory.items.failures[0].rowid, 2);
    assert_eq!(
        inventory.items.failures[0].code,
        DecodeErrorCode::AttributedBody
    );
    let read = source.read_new(&anchors, 2, 10).unwrap().items;
    assert_eq!(inventory.items.entries[0].hash, read.rows[0].hash);
    assert_eq!(inventory.items.entries[0].guid, guid(3));
}

#[test]
fn chats_lists_every_chat() {
    let fixture = Fixture::new(&[1], 0);
    let chats = fixture.source().chats(&anchors(&[1], 0)).unwrap();
    assert_eq!(chats.len(), 1);
    assert_eq!(chats[0].members[0].address, fixture::ADDRESS);
}

#[test]
fn unread_lists_received_unread_messages_newest_first() {
    let fixture = Fixture::new(&[1, 2, 3, 4, 5, 6], 0);
    fixture
        .db
        .execute_batch(
            "UPDATE message SET is_finished = 1;
             UPDATE message SET is_read = 1 WHERE ROWID = 2;
             UPDATE message SET is_from_me = 1 WHERE ROWID = 3;
             UPDATE message SET item_type = 1 WHERE ROWID = 4;
             UPDATE message SET is_system_message = 1 WHERE ROWID = 5;",
        )
        .unwrap();
    let unread = fixture.source().unread(&anchors(&[6], 0)).unwrap();
    assert_eq!(unread, [guid(6), guid(1)]);
    let replaced = fixture.source().unread(&anchors(&[6], 9));
    assert!(matches!(replaced, Err(SourceError::Replaced)));
}

#[test]
fn schema_fingerprint_names_the_schema() {
    let a = Fixture::new(&[1], 0).source().schema_fingerprint().unwrap();
    let b = Fixture::new(&[2, 3], 9)
        .source()
        .schema_fingerprint()
        .unwrap();
    assert_eq!(a, b, "rows do not change the schema");
    assert_eq!(a.0.len(), 64);
}

#[test]
fn attachment_availability_uses_file_metadata_and_transfer_state() {
    let fixture = Fixture::new(&[1], 0);
    let present = fixture.dir.path().join("present.jpg");
    fs::write(&present, b"jpeg").unwrap();
    let pending = fixture.dir.path().join("pending.jpg");
    let gone = fixture.dir.path().join("gone.jpg");
    for (rowid, path, state) in [(1, &pending, 0), (2, &gone, 5)] {
        fixture
            .db
            .execute(
                "INSERT INTO attachment (ROWID, guid, filename, transfer_state) VALUES (?1, ?2, ?3, ?4)",
                params![rowid, format!("at_{rowid}"), path.to_str(), state],
            )
            .unwrap();
    }
    let source = fixture.source();
    assert_eq!(
        source.attachment_availability(&present),
        Availability::Available
    );
    assert_eq!(
        source.attachment_availability(&pending),
        Availability::NotDownloaded
    );
    assert_eq!(source.attachment_availability(&gone), Availability::Missing);
    let unknown = fixture.dir.path().join("unknown.jpg");
    assert_eq!(
        source.attachment_availability(&unknown),
        Availability::Missing
    );
}

#[test]
fn a_lock_held_past_the_busy_timeout_is_busy() {
    let fixture = Fixture::new(&[1], 0);
    let source = fixture.source();
    assert_eq!(source.status(), SourceStatus::Ready);
    fixture.db.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert!(matches!(
        source.read_new(&[], 0, 10),
        Err(SourceError::Busy)
    ));
}
