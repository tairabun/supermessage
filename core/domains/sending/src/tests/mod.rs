//! The queue, submission, and observation against a synthetic `chat.db` imported by a real
//! `MessageStore`, a temporary app database, and a fake [`Automation`] that never sends anything.
//! Units run with an explicit `now`, so windows and timeouts are deterministic.

mod queue;
mod worker;

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, Sender, bounded};
use rusqlite::{Connection, params};
use sm_contacts::{Contacts, fake::FakeContacts};
use sm_ids::{ConversationKey, UnixMs};
use sm_imessage_db::fixture::{self, SENT_AT, apple_ns, guid};
use sm_infra::{Db, InfraError, Paths, Worker};
use sm_message_store::{HistoryProgress, ImportCommand, MessageStore};
use sm_messages_automation::{
    ActionError, Automation, AutomationError, AutomationStatus, Recipient,
};
use sm_search::Search;
use sm_source::Source;
use tempfile::TempDir;

use crate::{OperationId, OperationState, Sending, SendingEvent, store};

/// The conversation of fixture chat 1.
const DM: &str = "dm:+15555550101";
/// An attempt time a minute after the fixture's first message.
const T: UnixMs = SENT_AT + 60_000;

fn dm() -> ConversationKey {
    ConversationKey(DM.into())
}

fn id(name: &str) -> OperationId {
    OperationId(name.into())
}

/// Records every send; answers with queued results (else `Ok`); can hold a send until released.
#[derive(Clone, Default)]
struct FakeAutomation(Arc<FakeState>);

/// A chat by its GUID, or a person as `"<account>:<handle>"`.
fn recipient(to: Recipient) -> String {
    match to {
        Recipient::Chat(guid) => guid.into(),
        Recipient::Person { account, handle } => format!("{account:?}:{handle}"),
    }
}

/// The fixture conversation's one other person, on iMessage.
const PERSON: &str = "IMessage:+15555550101";

#[derive(Default)]
struct FakeState {
    results: Mutex<VecDeque<Result<(), AutomationError>>>,
    sent: Mutex<Vec<(String, String)>>,
    /// The GUID of the message each `mark_read` was asked to show its conversation by.
    read: Mutex<Vec<String>>,
    /// While set, a send signals `entered` and waits on `release`.
    gate: Mutex<Option<(Sender<()>, Receiver<()>)>>,
}

impl FakeAutomation {
    fn answer(&self, result: Result<(), AutomationError>) {
        self.0.results.lock().unwrap().push_back(result);
    }

    /// `(chat GUID, or "<account>:<handle>" for a person, body or file)` of every send so far.
    fn sent(&self) -> Vec<(String, String)> {
        self.0.sent.lock().unwrap().clone()
    }

    /// The message of each conversation marked read in Messages so far.
    fn read(&self) -> Vec<String> {
        self.0.read.lock().unwrap().clone()
    }

    /// Holds the next sends: returns a receiver of their start and a sender that releases each.
    fn hold(&self) -> (Receiver<()>, Sender<()>) {
        let (entered, started) = bounded(8);
        let (release, released) = bounded(8);
        *self.0.gate.lock().unwrap() = Some((entered, released));
        (started, release)
    }
}

impl Automation for FakeAutomation {
    fn status(&self) -> AutomationStatus {
        AutomationStatus::NotAsked
    }

    fn request(&self) -> AutomationStatus {
        AutomationStatus::Granted
    }

    fn send(&self, to: Recipient, body: &str) -> Result<(), AutomationError> {
        let gate = self.0.gate.lock().unwrap().clone();
        if let Some((entered, released)) = gate {
            entered.send(()).unwrap();
            released.recv().unwrap();
        }
        self.0
            .sent
            .lock()
            .unwrap()
            .push((recipient(to), body.into()));
        self.0.results.lock().unwrap().pop_front().unwrap_or(Ok(()))
    }

    fn send_file(&self, to: Recipient, file: &Path) -> Result<(), AutomationError> {
        self.send(to, file.to_str().unwrap())
    }

    fn accessibility(&self, _prompt: bool) -> bool {
        true
    }

    fn message_actions(&self, guid: &str) -> Result<Vec<String>, ActionError> {
        // The fixture conversation's received message is one Messages shows too.
        match guid {
            "known" => Ok(vec!["Heart".into(), "Reply…".into()]),
            _ if guid == fixture::guid(1) => Ok(vec!["Reply…".into()]),
            _ => Err(ActionError::NotShown),
        }
    }

    fn perform_message_action(&self, guid: &str, action: &str) -> Result<(), ActionError> {
        if self
            .message_actions(guid)?
            .iter()
            .any(|known| known == action)
        {
            Ok(())
        } else {
            Err(ActionError::Unavailable)
        }
    }

    fn tapback_emoji(&self, guid: &str, emoji: &str) -> Result<(), ActionError> {
        self.perform_message_action(guid, if emoji == "👍" { "Heart" } else { emoji })
    }

    fn reply(&self, guid: &str, _body: &str, _mentions: &[&str]) -> Result<(), ActionError> {
        if guid == "unconfirmed" {
            return Err(ActionError::Unconfirmed);
        }
        self.perform_message_action(guid, "Reply…")
    }

    fn edit(&self, guid: &str, body: &str) -> Result<(), ActionError> {
        self.reply(guid, body, &[])
    }

    /// Recorded as a send to the message shown, of the body and its mentions.
    fn mention(&self, guid: &str, body: &str, mentions: &[&str]) -> Result<(), ActionError> {
        let sent = (guid.into(), format!("{body} {mentions:?}"));
        self.0.sent.lock().unwrap().push(sent);
        Ok(())
    }

    fn prepare_conversation(&self, _addresses: &[&str]) -> Result<(), ActionError> {
        Ok(())
    }

    /// Messages may or may not have sent to a conversation with this one address.
    fn start_conversation(&self, addresses: &[&str], _body: &str) -> Result<(), ActionError> {
        match addresses {
            ["+15555550199"] => Err(ActionError::Unconfirmed),
            _ => Ok(()),
        }
    }

    /// Records the message the group is shown by, and the address; answers as a conversation
    /// started with that one address would.
    fn add_member(&self, guid: &str, address: &str) -> Result<(), ActionError> {
        let added = (guid.into(), address.into());
        self.0.sent.lock().unwrap().push(added);
        self.start_conversation(&[address], "")
    }

    fn mark_read(&self, guid: &str) -> Result<(), ActionError> {
        self.0.read.lock().unwrap().push(guid.into());
        Ok(())
    }
}

struct Harness {
    _home: TempDir,
    _dir: TempDir,
    chat: Connection,
    db: Db,
    store: MessageStore,
    import: Option<Worker<ImportCommand>>,
    automation: FakeAutomation,
    sending: Sending,
}

impl Harness {
    /// A `chat.db` holding fixture chat 1 with one received message; nothing imported yet.
    fn new() -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let chat_db = dir.path().join("chat.db");
        let chat = fixture::create(&chat_db);
        fixture::message(&chat, 1, &guid(1));
        let home = tempfile::tempdir().unwrap();
        let db = Db::open(&Paths::resolve_in(home.path(), "app.test").unwrap()).unwrap();
        let store = MessageStore::new(
            db.clone(),
            Source::open(chat_db),
            Search::new(db.clone()),
            Contacts::new(FakeContacts::default()),
        );
        let automation = FakeAutomation::default();
        let outgoing = home.path().join("outgoing");
        std::fs::create_dir(&outgoing).unwrap();
        let sending =
            Sending::with_automation(db.clone(), outgoing, store.clone(), automation.clone());
        Harness {
            _home: home,
            _dir: dir,
            chat,
            db,
            store,
            import: None,
            automation,
            sending,
        }
    }

    /// Starts the import worker and waits until history is imported.
    fn imported() -> Harness {
        let mut h = Harness::new();
        h.import = Some(h.store.start());
        wait_until(|| {
            matches!(
                h.store.coverage().map(|c| c.history),
                Ok(HistoryProgress::Complete { .. })
            ) && h.store.send_target(&dm()).is_ok()
        });
        h
    }

    /// The user's message `rowid` with `body` in chat 1 at `sent_at`, imported.
    fn sent_message(&self, rowid: i64, body: &str, sent_at: UnixMs) {
        self.insert_message(rowid, body, sent_at);
        self.import(rowid, sent_at);
    }

    fn insert_message(&self, rowid: i64, body: &str, sent_at: UnixMs) {
        self.chat
            .execute(
                "INSERT INTO message (ROWID, guid, text, handle_id, service, date, date_read,
                     date_delivered, is_from_me)
                 VALUES (?1, ?2, ?3, 1, 'iMessage', ?4, 0, 0, 1)",
                params![rowid, guid(rowid), body, apple_ns(sent_at)],
            )
            .unwrap();
        self.chat
            .execute(
                "INSERT INTO chat_message_join (chat_id, message_id) VALUES (1, ?1)",
                [rowid],
            )
            .unwrap();
    }

    /// Has Messages mark the received message `rowid` of chat 1 unread, and waits until the store
    /// finds it the newest it marks so: a fixture message is unfinished, which Messages never
    /// counts unread.
    fn unread(&self, rowid: i64) {
        self.chat
            .execute(
                "UPDATE message SET is_finished = 1 WHERE ROWID = ?1",
                [rowid],
            )
            .unwrap();
        self.import.as_ref().unwrap().send(ImportCommand::Refresh);
        wait_until(|| {
            let newest = self.store.unread_in_messages(&guid(1), UnixMs::MAX);
            newest.is_ok_and(|newest| newest == Some(guid(rowid)))
        });
    }

    /// Imports the user's message `rowid`, sent at `sent_at`.
    fn import(&self, rowid: i64, sent_at: UnixMs) {
        self.import.as_ref().unwrap().send(ImportCommand::Refresh);
        let at = (sent_at - 1, sent_at + 1);
        wait_until(|| {
            self.store
                .sent_messages(&dm(), at.0, at.1)
                .is_ok_and(|sent| sent.iter().any(|m| m.guid == guid(rowid)))
        });
    }

    /// Where the file `name` of the send `id` is staged.
    fn staged(&self, id: &str, name: &str) -> PathBuf {
        self.sending.0.outgoing.join(id).join(name)
    }

    /// Stages `photo.png` for the send `name` and queues it.
    fn send_photo(&self, name: &str) -> PathBuf {
        let s = &self.sending;
        s.attach_data(&id(name), "photo.png", b"png").unwrap();
        s.send_attachment(&id(name), &dm()).unwrap();
        self.staged(name, "photo.png")
    }

    /// The user's message `rowid` in chat 1 at `sent_at` holding only the attachment `file`,
    /// imported.
    fn sent_file(&self, rowid: i64, file: &str, sent_at: UnixMs) {
        self.insert_message(rowid, "\u{FFFC}", sent_at);
        self.chat
            .execute(
                "INSERT INTO attachment (ROWID, guid, filename, transfer_name) VALUES (?1, ?2, ?3, ?3)",
                params![rowid, format!("at_{rowid}"), file],
            )
            .unwrap();
        self.chat
            .execute(
                "INSERT INTO message_attachment_join VALUES (?1, ?1)",
                [rowid],
            )
            .unwrap();
        self.import(rowid, sent_at);
    }

    fn row(&self, name: &str) -> store::Row {
        self.db
            .read(|tx| store::operation(tx, &id(name)))
            .unwrap()
            .unwrap()
    }

    fn state(&self, name: &str) -> OperationState {
        self.row(name).state
    }

    /// `(state, failure_code, observed_message_guid)` as stored.
    fn stored(&self, name: &str) -> (String, Option<String>, Option<String>) {
        self.db
            .read(|tx| {
                Ok::<_, InfraError>(tx.query_row(
                    "SELECT state, failure_code, observed_message_guid FROM outgoing_operation
                     WHERE id = ?1",
                    [name],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )?)
            })
            .unwrap()
    }

    fn exec(&self, sql: &str) {
        self.db
            .write({
                let sql = sql.to_owned();
                move |tx| Ok::<_, InfraError>(tx.execute_batch(&sql)?)
            })
            .unwrap();
    }

    fn count(&self) -> i64 {
        self.db
            .read(|tx| {
                Ok::<_, InfraError>(tx.query_row(
                    "SELECT count(*) FROM outgoing_operation",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap()
    }

    fn submit(&self, now: UnixMs) -> bool {
        submit(&self.sending, now)
    }

    fn observe(&self, now: UnixMs) {
        crate::service::observe(&self.sending.0, now).unwrap();
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.import.take().into_iter().for_each(Worker::stop);
    }
}

/// Runs one submission at `now`; usable from another thread.
fn submit(sending: &Sending, now: UnixMs) -> bool {
    let attempted = crate::service::submit_next(&sending.0, &|| now).unwrap();
    attempted
        .map(|a| a.record(&sending.0, now).unwrap())
        .is_some()
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits up to 20 s for an `OperationChanged` of `name` to `state`.
fn expect(events: &Receiver<SendingEvent>, name: &str, state: OperationState) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while let Ok(SendingEvent::OperationChanged {
        id: got, state: s, ..
    }) = events.recv_deadline(deadline)
    {
        if got == id(name) && s == state {
            return;
        }
    }
    panic!("no {state:?} event for {name}");
}
