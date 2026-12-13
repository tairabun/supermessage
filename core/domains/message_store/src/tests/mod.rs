//! The import schedule and reads against synthetic `chat.db` fixtures, a temporary app database,
//! and the Contacts double. Units run with an explicit `now`, so every step is deterministic.

mod import;
mod reads;
mod worker;

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crossbeam_channel::Receiver;
use rusqlite::{Connection, ToSql, params, types::FromSql};
use sm_contacts::{Contacts, fake::FakeContacts};
use sm_ids::{ConversationId, ConversationKey};
use sm_imessage_db::fixture::{self, SENT_AT, guid};
use sm_infra::{Db, InfraError, Paths, StopToken};
use sm_search::Search;
use sm_source::{Source, SourceError};
use tempfile::TempDir;

use crate::{MessageStore, StoreError, StoreEvent, service, store};

const HOUR: i64 = 3_600_000;
/// An hour after the fixture's first message: every fixture row is inside the 24-hour recheck.
const NOW: i64 = SENT_AT + HOUR;
/// Three days later: no fixture row is rechecked, and a reconciliation pass is due again.
const LATER: i64 = SENT_AT + 72 * HOUR;
/// The conversation of fixture chat 1.
const DM: &str = "dm:+15555550101";
/// `message_summary_info` of a fully unsent one-part message: `{otr: {0: {}}, rp: [0]}`.
const UNSENT: &[u8] = b"\x62\x70\x6c\x69\x73\x74\x30\x30\xd2\x01\x02\x03\x06\x53\x6f\x74\x72\x52\x72\x70\xd1\x04\x05\x51\x30\xd0\xa1\x07\x10\x00\x08\x0d\x11\x14\x17\x19\x1a\x1c\x00\x00\x00\x00\x00\x00\x01\x01\x00\x00\x00\x00\x00\x00\x00\x08\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x1e";

struct Harness {
    _home: TempDir,
    dir: TempDir,
    chat: Connection,
    db: Db,
    contacts: FakeContacts,
    store: MessageStore,
}

impl Harness {
    /// A `chat.db` holding fixture handle 1, chat 1, and messages `rowids`.
    fn new(rowids: impl IntoIterator<Item = i64>) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let chat = fixture::create(&dir.path().join("chat.db"));
        Harness::with(dir, chat).messages(rowids)
    }

    fn with(dir: TempDir, chat: Connection) -> Harness {
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&Paths::resolve_in(home.path(), "app.test").unwrap()).unwrap();
        let contacts = FakeContacts::default();
        let store = new_store(&db, &dir.path().join("chat.db"), &contacts);
        Harness {
            _home: home,
            dir,
            chat,
            db,
            contacts,
            store,
        }
    }

    fn path(&self) -> PathBuf {
        self.dir.path().join("chat.db")
    }

    /// A new `MessageStore` over the same databases, as after a relaunch.
    fn relaunch(&mut self) {
        self.store = new_store(&self.db, &self.path(), &self.contacts);
    }

    /// Received plain-text messages "message <rowid>" from handle 1 in chat 1, in one transaction.
    fn messages(self, rowids: impl IntoIterator<Item = i64>) -> Harness {
        self.chat.execute_batch("BEGIN").unwrap();
        for rowid in rowids {
            fixture::message(&self.chat, rowid, &guid(rowid));
        }
        self.chat.execute_batch("COMMIT").unwrap();
        self
    }

    fn set(&self, rowid: i64, column: &str, value: &dyn ToSql) -> &Self {
        self.chat
            .execute(
                &format!("UPDATE message SET {column} = ?1 WHERE ROWID = ?2"),
                params![value, rowid],
            )
            .unwrap();
        self
    }

    fn exec(&self, sql: &str) {
        self.chat.execute_batch(sql).unwrap();
    }

    /// Runs every due unit of the schedule to idle, wiping on a replaced `chat.db` as the worker
    /// does.
    fn sync(&self, now: i64) {
        let inner = &self.store.0;
        if let Err(StoreError::Source(SourceError::Replaced)) = service::open(inner, now) {
            service::wipe(inner).unwrap();
            service::open(inner, now).unwrap();
        }
        service::retry_failures(inner, now).unwrap();
        service::refresh(inner, &StopToken::default(), now).unwrap();
        while self.step(now) {}
    }

    /// One backfill or reconciliation unit, when one is due.
    fn step(&self, now: i64) -> bool {
        let inner = &self.store.0;
        let generation = self.generation();
        if generation.history_completed_at.is_none() {
            service::backfill(inner, now).unwrap();
        } else if service::reconcile_due(&generation, now) {
            service::reconcile(inner, now).unwrap();
        } else {
            return false;
        }
        true
    }

    fn generation(&self) -> store::Generation {
        self.db.read(store::generation).unwrap().unwrap()
    }

    fn query<T: FromSql + Send + 'static>(&self, sql: &str, params: impl rusqlite::Params) -> T {
        self.db
            .read(|tx| Ok::<_, InfraError>(tx.query_row(sql, params, |row| row.get(0))?))
            .unwrap()
    }

    /// `(source_rowid, state, body)` of every stored message.
    fn stored(&self) -> Vec<(i64, String, Option<String>)> {
        self.db
            .read(|tx| {
                let mut statement = tx.prepare(
                    "SELECT source_rowid, state, body FROM message ORDER BY source_rowid",
                )?;
                let rows = statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok::<_, InfraError>(rows)
            })
            .unwrap()
    }

    fn rowids(&self) -> Vec<i64> {
        self.stored().into_iter().map(|(rowid, ..)| rowid).collect()
    }

    /// Search documents of the stored message from `rowid`.
    fn documents(&self, rowid: i64) -> i64 {
        self.query(
            "SELECT count(*) FROM search_document d JOIN message m ON m.id = d.message_id
             WHERE m.source_rowid = ?1",
            [rowid],
        )
    }

    /// Documents whose indexed text matches an FTS5 query.
    fn matches(&self, query: &str) -> i64 {
        self.query(
            "SELECT count(*) FROM search_text WHERE search_text MATCH ?1",
            [query],
        )
    }

    fn conversation(&self, key: &str) -> ConversationId {
        self.store
            .conversation_by_key(&ConversationKey(key.into()))
            .unwrap()
            .id
    }
}

fn new_store(db: &Db, chat_db: &Path, contacts: &FakeContacts) -> MessageStore {
    MessageStore::new(
        db.clone(),
        Source::open(chat_db.to_owned()),
        Search::new(db.clone()),
        Contacts::new(contacts.clone()),
    )
}

/// Waits up to 20 s for an event matching `want`.
fn expect(events: &Receiver<StoreEvent>, want: impl Fn(&StoreEvent) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Ok(event) = events.recv_deadline(deadline) {
        if want(&event) {
            return;
        }
    }
    panic!("no matching event");
}
