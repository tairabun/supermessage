//! The send worker: startup recovery, serialized submission, observation, and the reset rule.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crossbeam_channel::{Receiver, Select, Sender, bounded};
use sm_ids::{ConversationKey, UnixMs};
use sm_infra::{Bus, Db, StopToken};
use sm_message_store::{MessageStore, SendTarget, StoreError, StoreEvent};
use sm_messages_automation::{Automation, AutomationError, Recipient};

use crate::{
    FailureCode, OperationId, OperationState, SendingError, SendingEvent,
    domain::{
        self, Transition,
        observe::{self, Open},
    },
    store::{self, Row},
};

const OBSERVE_EVERY: Duration = Duration::from_secs(5);
const RETRY_AFTER: Duration = Duration::from_secs(5);

pub fn now_ms() -> UnixMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as UnixMs)
}

/// The store's error, with an unknown conversation as sending's own `NotFound`.
pub fn unknown(error: StoreError) -> SendingError {
    match error {
        StoreError::NotFound => SendingError::NotFound,
        error => error.into(),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct Inner {
    pub db: Db,
    /// Where the files being sent are staged.
    pub outgoing: PathBuf,
    /// The files dropped on the window or chosen in its open panel, and not attached yet.
    offered: Mutex<Vec<PathBuf>>,
    pub store: MessageStore,
    pub automation: Box<dyn Automation>,
    pub bus: Bus<SendingEvent>,
    /// Subscribed at construction, before any import worker starts, so `Ready` is never missed.
    store_events: Receiver<StoreEvent>,
    local_reads: Receiver<(String, UnixMs)>,
    pause: Mutex<Pause>,
    /// Notified when a submission records its result.
    idle: Condvar,
    wake: (Sender<()>, Receiver<()>),
    /// A `sending-worker` thread is running; a second would split the store events and overlap
    /// submissions.
    pub running: AtomicBool,
}

/// The worker takes an operation only while `count` is zero, and holds `submitting` from taking it
/// until its automation result is recorded.
#[derive(Default)]
struct Pause {
    count: usize,
    submitting: bool,
}

/// The submission in progress; ends when dropped.
struct Submission<'a>(&'a Inner);

impl Drop for Submission<'_> {
    fn drop(&mut self) {
        lock(&self.0.pause).submitting = false;
        self.0.idle.notify_all();
    }
}

impl Inner {
    pub fn new(
        db: Db,
        outgoing: PathBuf,
        store: MessageStore,
        automation: Box<dyn Automation>,
    ) -> Inner {
        Inner {
            db,
            outgoing,
            offered: Mutex::default(),
            store_events: store.events(),
            local_reads: store.local_reads(),
            store,
            automation,
            bus: Bus::new(),
            pause: Mutex::default(),
            idle: Condvar::new(),
            wake: bounded(1),
            running: AtomicBool::new(false),
        }
    }

    pub fn offered(&self, files: &[PathBuf]) {
        lock(&self.offered).extend_from_slice(files);
    }

    /// Whether `file` was offered and not attached since; it is not any longer.
    pub fn take_offered(&self, file: &Path) -> bool {
        let mut offered = lock(&self.offered);
        let found = offered.iter().position(|offered| offered == file);
        found.map(|index| offered.swap_remove(index)).is_some()
    }

    /// Makes the worker look for queued operations now.
    pub fn wake(&self) {
        let _ = self.wake.0.try_send(());
    }

    pub fn emit(&self, id: OperationId, conversation: ConversationKey, state: OperationState) {
        self.bus.emit(SendingEvent::OperationChanged {
            id,
            conversation,
            state,
        });
    }

    /// One transition in its own transaction, then `OperationChanged`; `false` when the operation
    /// is missing or its state forbids it.
    pub fn transition(
        &self,
        id: &OperationId,
        transition: Transition,
        now: UnixMs,
    ) -> Result<bool, SendingError> {
        let state = transition.to();
        let key = id.clone();
        let changed = self
            .db
            .write(move |tx| store::transition(tx, &key, &transition, now))?;
        let applied = changed.is_some();
        if let Some(conversation) = changed {
            self.emit(id.clone(), conversation, state);
        }
        Ok(applied)
    }

    pub fn send_target(&self, conversation: &ConversationKey) -> Result<SendTarget, SendingError> {
        self.store.send_target(conversation).map_err(unknown)
    }

    pub fn pause(&self, timeout: Duration) -> Result<(), SendingError> {
        let mut pause = lock(&self.pause);
        pause.count += 1;
        let (mut pause, waited) = self
            .idle
            .wait_timeout_while(pause, timeout, |pause| pause.submitting)
            .unwrap_or_else(PoisonError::into_inner);
        if waited.timed_out() {
            pause.count -= 1;
            drop(pause);
            self.wake();
            return Err(SendingError::Busy);
        }
        Ok(())
    }

    pub fn resume(&self) {
        lock(&self.pause).count -= 1;
        self.wake();
    }

    /// `None` while paused.
    fn begin_submission(&self) -> Option<Submission<'_>> {
        let mut pause = lock(&self.pause);
        if pause.count > 0 {
            return None;
        }
        pause.submitting = true;
        Some(Submission(self))
    }
}

/// The worker's loop until stopped: recovery, then the first `Ready`, then submissions and
/// observation.
pub(crate) fn run(inner: &Inner, commands: &Receiver<()>, stop: &StopToken) {
    struct Running<'a>(&'a Inner);
    impl Drop for Running<'_> {
        fn drop(&mut self) {
            self.0.running.store(false, Ordering::Release);
        }
    }
    let _running = Running(inner);
    let mut worker = SendWorker {
        inner,
        commands,
        recovered: false,
        ready: false,
        observe_at: Instant::now(),
        attempted: None,
    };
    while !stop.is_stopped() {
        if let Err(error) = worker.step() {
            tracing::warn!(?error, "sending paused");
            worker.back_off();
        }
    }
}

struct SendWorker<'a> {
    inner: &'a Inner,
    commands: &'a Receiver<()>,
    recovered: bool,
    /// The first `StoreEvent::Ready` arrived.
    ready: bool,
    observe_at: Instant,
    /// An attempt whose result is not recorded yet; recorded before anything else is submitted.
    attempted: Option<Attempted<'a>>,
}

impl SendWorker<'_> {
    fn step(&mut self) -> Result<(), SendingError> {
        let inner = self.inner;
        if !self.recovered {
            recover(inner, now_ms())?;
            self.recovered = true;
        }
        if let Some(attempted) = &self.attempted {
            attempted.record(inner, now_ms())?;
            let requeued = attempted.outcome == Outcome::Requeue;
            self.attempted = None;
            if requeued {
                // The store or database failed before automation: try again after a pause.
                self.back_off();
                return Ok(());
            }
        }
        self.commands.try_iter().for_each(drop);
        inner.wake.1.try_iter().for_each(drop);
        while let Ok(event) = inner.store_events.try_recv() {
            match event {
                StoreEvent::Ready => self.ready = true,
                StoreEvent::Changed { .. } => self.observe_at = Instant::now(),
                StoreEvent::Reset => fail_replaced(inner, now_ms())?,
                StoreEvent::CoverageChanged => {}
            }
        }
        if !self.ready {
            self.wait(OBSERVE_EVERY);
            return Ok(());
        }
        if Instant::now() >= self.observe_at {
            observe(inner, now_ms())?;
            self.observe_at = Instant::now() + OBSERVE_EVERY;
        }
        match submit_next(inner, &now_ms)? {
            Some(attempted) => self.attempted = Some(attempted),
            // Recheck for sends between reads: each Messages action can take seconds.
            None => match inner.local_reads.try_recv() {
                Ok((guid, by)) => read_in_messages(inner, &guid, by),
                Err(_) => self.wait(self.observe_at.saturating_duration_since(Instant::now())),
            },
        }
        Ok(())
    }

    /// Blocks for `RETRY_AFTER` or until stopped; pending events and wakes wait, so a failing
    /// database is never retried in a busy loop.
    fn back_off(&self) {
        let mut select = Select::new();
        select.recv(self.commands);
        let _ = select.ready_timeout(RETRY_AFTER);
    }

    /// Blocks until a store event, a wake, a stop, or `timeout`, consuming nothing.
    fn wait(&self, timeout: Duration) {
        let mut select = Select::new();
        select.recv(&self.inner.store_events);
        if self.ready {
            select.recv(&self.inner.local_reads);
        }
        select.recv(&self.inner.wake.1);
        select.recv(self.commands);
        let _ = select.ready_timeout(timeout);
    }
}

/// At startup, every `attempting` operation becomes `unknown` in one transaction: it may have been
/// sent, so it is never resent.
pub(crate) fn recover(inner: &Inner, now: UnixMs) -> Result<(), SendingError> {
    let recovered = inner.db.write(move |tx| {
        let rows = store::in_state(tx, OperationState::Attempting)?;
        for row in &rows {
            store::transition(tx, &row.id, &Transition::Unknown, now)?;
        }
        Ok::<_, SendingError>(rows)
    })?;
    for row in recovered {
        inner.emit(row.id, row.conversation, OperationState::Unknown);
    }
    Ok(())
}

/// On `StoreEvent::Reset`: every `queued` operation not queued against the current generation
/// fails with `source_replaced`.
pub(crate) fn fail_replaced(inner: &Inner, now: UnixMs) -> Result<(), SendingError> {
    for row in inner
        .db
        .read(|tx| store::in_state(tx, OperationState::Queued))?
    {
        let current = match inner.store.send_target(&row.conversation) {
            Ok(target) => target.generation == row.generation,
            Err(StoreError::NotFound) => false,
            Err(error) => return Err(error.into()),
        };
        if !current {
            let replaced = Transition::Fail(FailureCode::SourceReplaced);
            inner.transition(&row.id, replaced, now)?;
        }
    }
    Ok(())
}

/// What an attempt ended with, recorded in its own transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// Automation never ran: back to `queued`.
    Requeue,
    /// Automation reported success at this time; stays `attempting` until observed.
    Submitted(UnixMs),
    Transition(Transition),
}

/// A taken operation and its outcome. Holds the submission (so `pause_submissions` waits) until
/// [`Attempted::record`] succeeds; automation never runs for it again.
pub(crate) struct Attempted<'a> {
    _submission: Submission<'a>,
    id: OperationId,
    pub outcome: Outcome,
}

impl Attempted<'_> {
    pub fn record(&self, inner: &Inner, now: UnixMs) -> Result<(), SendingError> {
        let transition = match &self.outcome {
            Outcome::Requeue => Transition::Requeue,
            Outcome::Transition(transition) => transition.clone(),
            Outcome::Submitted(at) => {
                let (id, at) = (self.id.clone(), *at);
                return Ok(inner
                    .db
                    .write(move |tx| store::set_submitted(tx, &id, at))?);
            }
        };
        inner.transition(&self.id, transition, now)?;
        Ok(())
    }
}

/// Takes the oldest `queued` operation unless paused and attempts it; `None` when none was taken.
/// `clock` gives `attempted_at` and `submitted_at`.
pub(crate) fn submit_next<'a>(
    inner: &'a Inner,
    clock: &dyn Fn() -> UnixMs,
) -> Result<Option<Attempted<'a>>, SendingError> {
    let Some(submission) = inner.begin_submission() else {
        return Ok(None);
    };
    let now = clock();
    let taken = inner.db.write(move |tx| {
        let Some(row) = store::in_state(tx, OperationState::Queued)?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        store::transition(tx, &row.id, &Transition::Attempt, now)?;
        Ok::<_, SendingError>(Some(row))
    })?;
    let Some(row) = taken else {
        return Ok(None);
    };
    inner.emit(
        row.id.clone(),
        row.conversation.clone(),
        OperationState::Attempting,
    );
    let outcome = attempt(inner, &row, clock).unwrap_or_else(|error| {
        tracing::warn!(?error, "attempt requeued before automation");
        Outcome::Requeue
    });
    Ok(Some(Attempted {
        _submission: submission,
        id: row.id,
        outcome,
    }))
}

/// Revalidates the target and runs automation. An error means automation did not run.
fn attempt(inner: &Inner, row: &Row, clock: &dyn Fn() -> UnixMs) -> Result<Outcome, SendingError> {
    let fail = |code| Ok(Outcome::Transition(Transition::Fail(code)));
    let target = match inner.store.send_target(&row.conversation) {
        Ok(target) => target,
        Err(StoreError::NotFound) => return fail(FailureCode::TargetMissing),
        Err(error) => return Err(error.into()),
    };
    if target.generation != row.generation {
        return fail(FailureCode::SourceReplaced);
    }
    if target.recipients != row.recipients {
        return fail(FailureCode::RecipientsChanged);
    }
    let file = row.attachment.as_deref().map(Path::new);
    // Messages reports success for a file it cannot read, so one no longer staged is never sent.
    if file.is_some_and(|file| !file.is_file()) {
        return fail(FailureCode::AutomationFailed);
    }
    let (id, chat, now) = (row.id.clone(), target.chat_guid.clone(), clock());
    inner
        .db
        .write(move |tx| store::set_target(tx, &id, &chat, now))?;
    let send = |to: Recipient| match file {
        Some(file) => inner.automation.send_file(to, file),
        None => inner.automation.send(to, &row.body),
    };
    // Messages has no chat it has not loaded, and says so only when nothing was sent: a one-to-one
    // chat is still reached through its person.
    let sent = send(Recipient::Chat(&target.chat_guid)).or_else(|error| {
        match (error, domain::person(&target)) {
            (AutomationError::ChatNotFound, Some(person)) => send(person),
            _ => Err(error),
        }
    });
    Ok(match sent {
        Ok(()) => Outcome::Submitted(clock()),
        Err(error) => {
            tracing::warn!(?error, "automation did not submit");
            Outcome::Transition(domain::after_automation(error))
        }
    })
}

/// Clears, in Messages, the unread marks of the conversation the message `guid` is in, as
/// long as the newest unread message is no later than the local read or send. Check again
/// here because more messages may have arrived while the worker was busy. A failure is
/// logged; the local read or send stands either way.
pub(crate) fn read_in_messages(inner: &Inner, guid: &str, by: UnixMs) {
    let newest = match inner.store.unread_in_messages(guid, by) {
        Ok(Some(newest)) => newest,
        Ok(None) | Err(StoreError::NotFound) => return,
        Err(error) => {
            tracing::warn!(code = error.code(), "unread marks not read");
            return;
        }
    };
    if let Err(error) = inner.automation.mark_read(&newest) {
        tracing::warn!(?error, "conversation left unread in Messages");
    }
}

/// Matches operations awaiting observation against the user's imported messages, per
/// conversation and in order, then moves submissions older than 60 s to `unknown`; the
/// conversation of each send observed is then marked read in Messages (`read_in_messages`).
pub(crate) fn observe(inner: &Inner, now: UnixMs) -> Result<(), SendingError> {
    let rows = inner.db.read(store::awaiting_observation)?;
    let mut conversations: HashMap<&ConversationKey, Vec<&Row>> = HashMap::new();
    for row in &rows {
        conversations
            .entry(&row.conversation)
            .or_default()
            .push(row);
    }
    for (conversation, rows) in conversations {
        // Only the current generation's messages are in the store, so they are evidence only for
        // operations queued against it; an older `unknown` operation stays `unknown`.
        let generation = match inner.store.send_target(conversation) {
            Ok(target) => target.generation,
            Err(StoreError::NotFound) => continue,
            Err(error) => return Err(error.into()),
        };
        let mut open = Vec::with_capacity(rows.len());
        for row in rows.into_iter().filter(|row| row.generation == generation) {
            let window = row
                .attempted_at
                .and_then(|attempted_at| observe::window(attempted_at, now));
            let messages =
                match window.map(|(from, to)| inner.store.sent_messages(conversation, from, to)) {
                    None | Some(Err(StoreError::NotFound)) => Vec::new(),
                    Some(result) => result?,
                };
            // A staged path always ends in the file's name; one that did not would match nothing.
            let name = |path| Path::new(path).file_name().and_then(|name| name.to_str());
            open.push(Open {
                id: &row.id,
                body: &row.body,
                attachment: row
                    .attachment
                    .as_deref()
                    .map(|path| name(path).unwrap_or(path)),
                messages,
            });
        }
        let guids = open
            .iter()
            .flat_map(|o| o.messages.iter().map(|m| m.guid.as_str()));
        let claimed = inner.db.read(|tx| store::claimed(tx, guids))?;
        let sent_at = |guid: &str| {
            let mut messages = open.iter().flat_map(|o| o.messages.iter());
            messages.find(|m| m.guid == guid).map(|m| m.sent_at)
        };
        // The newest message this pass observes in the conversation, and when it was sent.
        let mut newest: Option<(String, UnixMs)> = None;
        for (id, guid) in observe::match_in_order(&open, &claimed) {
            let at = sent_at(&guid);
            if inner.transition(id, Transition::Observe(guid.clone()), now)?
                && let Some(at) = at
                && newest.as_ref().is_none_or(|(_, newest)| at >= *newest)
            {
                newest = Some((guid, at));
            }
        }
        if let Some((guid, at)) = newest {
            read_in_messages(inner, &guid, at);
        }
    }
    for row in &rows {
        if let (OperationState::Attempting, Some(submitted_at)) = (row.state, row.submitted_at)
            && observe::timed_out(submitted_at, now)
        {
            // An operation observed above refuses this transition.
            inner.transition(&row.id, Transition::Unknown, now)?;
        }
    }
    Ok(())
}
