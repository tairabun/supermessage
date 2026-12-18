//! The import worker (scheduling, batches, reconciliation, wipe) and contact names.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    ops::RangeInclusive,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crossbeam_channel::{Receiver, bounded, never, select};
use rusqlite::Transaction;
use sm_contacts::{Access, Contact, Contacts, normalize};
use sm_ids::{ConversationId, MessageId, UnixMs};
use sm_infra::{Bus, Db, InfraError, StopToken};
use sm_search::{IndexChange, LinkText, Search, SearchError};
use sm_source::{
    Continuity, Source, SourceError, SourceEvent, SourceStatus,
    model::{Batch, ChatRow, DecodedRow, RowId, Sender, Service},
};

use crate::{
    ImportCommand, StoreError, StoreEvent,
    domain::{
        apply::{self, Change},
        merge, reactions,
    },
    store::{self, Cursor, Generation, Touched},
};

const NEW_BATCH: u32 = 1000;
const HISTORY_BATCH: u32 = 1000;
const RANGE_BATCH: u32 = 5000;
const ROWS_BATCH: usize = 1000;
const RETRIES: usize = 1000;
const DAY: UnixMs = 24 * 60 * 60 * 1000;
const REFRESH_EVERY: Duration = Duration::from_secs(60);
const COVERAGE_EVERY: Duration = Duration::from_secs(1);
const STATUS_POLL: Duration = Duration::from_secs(2);
const RETRY_AFTER: Duration = Duration::from_secs(5);

pub fn now_ms() -> UnixMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as UnixMs)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) struct Inner {
    pub db: Db,
    pub source: Source,
    pub search: Search,
    pub contacts: Contacts,
    pub bus: Bus<StoreEvent>,
    /// Keep message GUIDs out of the events logged and forwarded to the webview.
    pub local_reads: Bus<(String, UnixMs)>,
    /// Contacts by normalized address (`None` when unmatched), filled as addresses appear and
    /// replaced by [`refresh_names`].
    names: Mutex<HashMap<String, Option<Contact>>>,
    coverage: Mutex<Throttle>,
    /// Wakes the idle worker to emit a `CoverageChanged` the throttle held back.
    wake: (crossbeam_channel::Sender<()>, Receiver<()>),
}

/// `CoverageChanged` at most once per second.
#[derive(Default)]
struct Throttle {
    last: Option<Instant>,
    pending: bool,
}

impl Inner {
    pub fn new(db: Db, source: Source, search: Search, contacts: Contacts) -> Inner {
        Inner {
            db,
            source,
            search,
            contacts,
            bus: Bus::new(),
            local_reads: Bus::new(),
            names: Mutex::default(),
            coverage: Mutex::default(),
            wake: bounded(1),
        }
    }

    pub fn changed(&self, conversations: Vec<ConversationId>) {
        if !conversations.is_empty() {
            self.bus.emit(StoreEvent::Changed { conversations });
        }
    }

    pub fn coverage_changed(&self) {
        lock(&self.coverage).pending = true;
        if self.flush_coverage().is_some() {
            let _ = self.wake.0.try_send(());
        }
    }

    /// Emits a pending `CoverageChanged` once a second has passed since the last; otherwise
    /// returns when it will be due.
    fn flush_coverage(&self) -> Option<Instant> {
        let mut throttle = lock(&self.coverage);
        let now = Instant::now();
        let due = throttle
            .pending
            .then(|| throttle.last.map_or(now, |last| last + COVERAGE_EVERY))?;
        if due > now {
            return Some(due);
        }
        *throttle = Throttle {
            last: Some(now),
            pending: false,
        };
        self.bus.emit(StoreEvent::CoverageChanged);
        None
    }

    /// The contacts of `addresses` by normalized address, from the cache or Contacts.
    fn contacts_for<'a>(
        &self,
        addresses: impl Iterator<Item = &'a str>,
    ) -> HashMap<String, Contact> {
        let wanted: BTreeSet<String> = addresses.map(normalize).collect();
        let mut cache = lock(&self.names);
        let missing: Vec<&str> = wanted
            .iter()
            .filter(|address| !cache.contains_key(*address))
            .map(String::as_str)
            .collect();
        if !missing.is_empty()
            && let Ok(found) = self.contacts.lookup(missing.iter().copied())
        {
            for address in missing {
                cache.insert(address.to_owned(), found.get(address).cloned());
            }
        }
        wanted
            .into_iter()
            .filter_map(|address| {
                let contact = cache.get(&address)?.clone()?;
                Some((address, contact))
            })
            .collect()
    }
}

/// Refreshes every participant's contact in one transaction; cleared unless access is authorized.
pub(crate) fn refresh_names(inner: &Inner) -> Result<(), StoreError> {
    let mut cached_names = lock(&inner.names);
    let participants = inner.db.read(store::participants)?;
    inner.contacts.invalidate();
    let found = inner
        .contacts
        .lookup(participants.iter().map(|(_, address)| address.as_str()))?;
    let mut contacts: Vec<(i64, Option<Contact>)> = participants
        .iter()
        .map(|(id, address)| (*id, found.get(&normalize(address)).cloned()))
        .collect();
    let names: HashMap<String, Option<Contact>> = participants
        .iter()
        .map(|(_, address)| {
            let address = normalize(address);
            let contact = found.get(&address).cloned();
            (address, contact)
        })
        .collect();
    let access = inner.contacts.clone();
    let (conversations, authorized) = inner.db.write(move |tx| {
        let authorized = access.access() == Access::Authorized;
        if !authorized {
            contacts.iter_mut().for_each(|(_, contact)| *contact = None);
        }
        Ok::<_, StoreError>((store::set_contacts(tx, &contacts)?, authorized))
    })?;
    *cached_names = if authorized {
        names
    } else {
        names.into_keys().map(|address| (address, None)).collect()
    };
    inner.changed(conversations);
    Ok(())
}

/// The import worker's loop: one unit of work per step until stopped.
pub(crate) fn run(inner: &Inner, commands: &Receiver<ImportCommand>, stop: &StopToken) {
    let mut import = Import {
        inner,
        commands,
        source_events: inner.source.events(),
        contact_changes: inner.contacts.changes(),
        ready: false,
        retried: false,
        contacts: ContactSync::new(Instant::now()),
        refresh_at: Instant::now(),
    };
    while !stop.is_stopped() {
        match import.step(stop) {
            Ok(()) => {}
            Err(StoreError::Source(SourceError::Replaced)) => {
                (import.ready, import.retried) = (false, false);
                if let Err(error) = wipe(inner) {
                    tracing::error!(code = error.code(), "wipe failed");
                    import.wait(RETRY_AFTER);
                }
            }
            Err(error) => {
                tracing::warn!(code = error.code(), "import paused");
                import.wait(RETRY_AFTER);
            }
        }
    }
}

/// Contacts have their own deadline, so a missed notification or an unreadable chat.db cannot
/// leave names stale. A failed enumeration keeps the last good names and retries independently
/// of message import.
pub(crate) struct ContactSync {
    access: Option<Access>,
    next: Instant,
}

impl ContactSync {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            access: None,
            next: now,
        }
    }

    fn invalidate(&mut self) {
        self.next = Instant::now();
    }

    pub(crate) fn refresh(&mut self, inner: &Inner, now: Instant) -> Result<(), StoreError> {
        let access = inner.contacts.access();
        if self.access == Some(access) && now < self.next {
            return Ok(());
        }
        match refresh_names(inner) {
            Ok(()) => self.next = now + REFRESH_EVERY,
            Err(error @ StoreError::Contacts(_)) => {
                tracing::warn!(code = error.code(), "contact names did not refresh");
                self.next = now + RETRY_AFTER;
            }
            Err(error) => return Err(error),
        }
        // Coverage carries the access, so it changes only with the access, not on each refresh.
        if self.access != Some(access) {
            inner.coverage_changed();
        }
        self.access = Some(access);
        Ok(())
    }
}

struct Import<'a> {
    inner: &'a Inner,
    commands: &'a Receiver<ImportCommand>,
    source_events: Receiver<SourceEvent>,
    contact_changes: Receiver<()>,
    /// Step 2 passed for the current generation and `Ready` was emitted.
    ready: bool,
    /// Step 3 ran for the current generation.
    retried: bool,
    contacts: ContactSync,
    refresh_at: Instant,
}

impl Import<'_> {
    fn step(&mut self, stop: &StopToken) -> Result<(), StoreError> {
        let inner = self.inner;
        // Names need no source: a revocation clears them even while chat.db is unreadable.
        self.drain();
        self.contacts.refresh(inner, Instant::now())?;
        if inner.source.status() != SourceStatus::Ready {
            self.wait(STATUS_POLL);
            return Ok(());
        }
        if !self.ready {
            open(inner, now_ms())?;
            self.ready = true;
            inner.bus.emit(StoreEvent::Ready);
        }
        if !self.retried {
            retry_failures(inner, now_ms())?;
            self.retried = true;
        }
        if Instant::now() >= self.refresh_at {
            refresh(inner, stop, now_ms())?;
            self.refresh_at = Instant::now() + REFRESH_EVERY;
            return Ok(());
        }
        let (generation, _) = current(inner)?;
        if generation.history_completed_at.is_none() {
            return backfill(inner, now_ms());
        }
        if reconcile_due(&generation, now_ms()) {
            return reconcile(inner, now_ms());
        }
        let due = inner
            .flush_coverage()
            .map_or(self.refresh_at, |due| due.min(self.refresh_at))
            .min(self.contacts.next)
            .min(Instant::now() + STATUS_POLL);
        self.wait(due.saturating_duration_since(Instant::now()));
        Ok(())
    }

    /// Notes pending signals without blocking, so a due refresh outranks the next unit.
    fn drain(&mut self) {
        let refresh = self.commands.try_iter().count()
            + self
                .source_events
                .try_iter()
                .filter(|event| *event == SourceEvent::Changed)
                .count();
        if refresh > 0 {
            self.refresh_at = Instant::now();
        }
        if self.contact_changes.try_iter().count() > 0 {
            self.contacts.invalidate();
        }
    }

    /// Blocks until a signal or `timeout`; returns at once when the worker stops, which
    /// disconnects `commands`. A disconnected event channel is never selected again.
    fn wait(&mut self, timeout: Duration) {
        select! {
            recv(self.commands) -> command => if let Ok(ImportCommand::Refresh) = command {
                self.refresh_at = Instant::now();
            },
            recv(self.source_events) -> event => match event {
                Ok(SourceEvent::Changed) => self.refresh_at = Instant::now(),
                Ok(SourceEvent::StatusChanged(_)) => {}
                Err(_) => self.source_events = never(),
            },
            recv(self.contact_changes) -> change => match change {
                Ok(()) => self.contacts.invalidate(),
                Err(_) => self.contact_changes = never(),
            },
            recv(self.inner.wake.1) -> _ => {}
            default(timeout) => {}
        }
    }
}

/// Step 2: checks the generation's anchors and corrects its conversations' `last_message_at`, or
/// creates one at the newest `chat.db` row.
pub(crate) fn open(inner: &Inner, now: UnixMs) -> Result<(), StoreError> {
    if let Some(generation) = inner.db.read(store::generation)? {
        let anchors = inner.db.read(|tx| store::anchors(tx, generation.id))?;
        return match inner.source.continuity(&anchors)? {
            Continuity::Same => {
                inner.changed(inner.db.write(store::refresh_last_message_at)?);
                Ok(())
            }
            Continuity::Replaced => Err(SourceError::Replaced.into()),
        };
    }
    let fingerprint = inner.source.schema_fingerprint()?.0;
    let newest = Unit::new(
        inner.source.read_history(&[], RowId::MAX, 1)?.items,
        Cursor::Unchanged,
    )
    .present;
    let (rowid, anchor) = newest
        .into_iter()
        .next()
        .map_or((0, None), |(rowid, guid)| {
            (rowid, guid.map(|guid| sm_source::Anchor { rowid, guid }))
        });
    inner
        .db
        .write(move |tx| store::create_generation(tx, &fingerprint, rowid, anchor.as_ref(), now))?;
    inner.coverage_changed();
    Ok(())
}

/// Deletes the generation (cascading to every table and search document), ends search sessions,
/// whose ids the next generation reuses, and emits `Reset`.
pub(crate) fn wipe(inner: &Inner) -> Result<(), StoreError> {
    inner.db.write(store::delete_generation)?;
    inner.search.clear_sessions();
    inner.bus.emit(StoreEvent::Reset);
    inner.coverage_changed();
    Ok(())
}

/// The generation and its anchors, newest first. A missing generation restarts import as a
/// replaced `chat.db` does.
fn current(inner: &Inner) -> Result<(Generation, Vec<sm_source::Anchor>), StoreError> {
    inner.db.read(|tx| {
        let generation = store::generation(tx)?.ok_or(SourceError::Replaced)?;
        let anchors = store::anchors(tx, generation.id)?;
        Ok((generation, anchors))
    })
}

/// Step 3: re-reads up to 1000 recorded decode failures.
pub(crate) fn retry_failures(inner: &Inner, now: UnixMs) -> Result<(), StoreError> {
    let (generation, anchors) = current(inner)?;
    let rowids = inner
        .db
        .read(|tx| store::failed_rowids(tx, generation.id, RETRIES))?;
    if rowids.is_empty() {
        return Ok(());
    }
    let mut unit = Unit::new(
        inner.source.read_rows(&anchors, &rowids)?,
        Cursor::Unchanged,
    );
    // `read_rows` reads exactly these rows, so one missing from the batch is gone.
    unit.covered = rowids.iter().map(|&rowid| rowid..=rowid).collect();
    commit(inner, generation.id, unit, now)
}

/// New rows until done, then `chat.db`'s unread marks, then a re-read of the last 24 hours for
/// edits, unsends, receipts, and deletions.
pub(crate) fn refresh(inner: &Inner, stop: &StopToken, now: UnixMs) -> Result<(), StoreError> {
    loop {
        let (generation, anchors) = current(inner)?;
        let read = inner
            .source
            .read_new(&anchors, generation.live_cursor, NEW_BATCH)?;
        if read.covered_to > generation.live_cursor {
            let unit = Unit::new(read.items, Cursor::Live(read.covered_to));
            commit(inner, generation.id, unit, now)?;
        }
        if read.done || stop.is_stopped() {
            break;
        }
    }
    let (generation, anchors) = current(inner)?;
    sync_unread(inner, generation.id, &anchors)?;
    let since = inner
        .db
        .read(|tx| store::lowest_rowid_since(tx, generation.id, now - DAY))?;
    let Some(mut from) = since else {
        return Ok(());
    };
    while from <= generation.live_cursor && !stop.is_stopped() {
        let read = inner
            .source
            .read_range(&anchors, from, generation.live_cursor, RANGE_BATCH)?;
        let mut unit = Unit::new(read.items, Cursor::Unchanged);
        unit.covered.push(from..=read.covered_to);
        commit(inner, generation.id, unit, now)?;
        if read.done {
            break;
        }
        from = read.covered_to + 1;
    }
    Ok(())
}

/// One batch of history below the history cursor, newest first.
pub(crate) fn backfill(inner: &Inner, now: UnixMs) -> Result<(), StoreError> {
    let (generation, anchors) = current(inner)?;
    let read = inner
        .source
        .read_history(&anchors, generation.history_cursor, HISTORY_BATCH)?;
    let cursor = Cursor::History {
        before: read.covered_to,
        done: read.done,
    };
    commit(inner, generation.id, Unit::new(read.items, cursor), now)?;
    // Rows imported by backfill take their marks now, not at the next refresh.
    sync_unread(inner, generation.id, &anchors)
}

/// Mirrors `chat.db`'s unread marks onto the stored messages.
fn sync_unread(
    inner: &Inner,
    generation: i64,
    anchors: &[sm_source::Anchor],
) -> Result<(), StoreError> {
    let unread = inner.source.unread(anchors)?;
    let conversations = inner
        .db
        .write(move |tx| store::set_unread(tx, generation, &unread))?;
    inner.changed(conversations);
    Ok(())
}

/// Once backfill completes, then 24 h after the last pass, or while a pass runs.
pub(crate) fn reconcile_due(generation: &Generation, now: UnixMs) -> bool {
    generation.history_completed_at.is_some()
        && (generation.reconcile_cursor.is_some()
            || generation
                .last_reconciled_at
                .is_none_or(|at| now >= at + DAY))
}

/// One unit of a full pass: first every chat, then one inventory chunk.
pub(crate) fn reconcile(inner: &Inner, now: UnixMs) -> Result<(), StoreError> {
    let (generation, anchors) = current(inner)?;
    let Some(from) = generation.reconcile_cursor else {
        let chats = inner.source.chats(&anchors)?;
        let mut unit = Unit::new(
            Batch {
                chats,
                ..Batch::default()
            },
            Cursor::Reconcile(Some(0)),
        );
        unit.all_chats = true;
        return commit(inner, generation.id, unit, now);
    };
    let read = inner.source.inventory(&anchors, from, RANGE_BATCH)?;
    let stored = inner
        .db
        .read(|tx| store::stored_hashes(tx, generation.id, from..=read.covered_to))?;
    let changed: Vec<RowId> = read
        .items
        .entries
        .iter()
        .filter(|entry| {
            stored.get(&entry.rowid).is_none_or(|(guid, hash)| {
                *guid != entry.guid || hash.as_slice() != entry.hash.as_slice()
            })
        })
        .map(|entry| entry.rowid)
        .collect();
    let mut batch = Batch {
        failures: read.items.failures,
        ..Batch::default()
    };
    for rowids in changed.chunks(ROWS_BATCH) {
        let rows = inner.source.read_rows(&anchors, rowids)?;
        batch.rows.extend(rows.rows);
        batch.failures.extend(rows.failures);
        batch.chats.extend(rows.chats);
    }
    let mut unit = Unit::new(
        batch,
        Cursor::Reconcile((!read.done).then_some(read.covered_to + 1)),
    );
    for entry in read.items.entries {
        // `read_rows` read later than the inventory; its GUID wins.
        unit.present.entry(entry.rowid).or_insert(Some(entry.guid));
    }
    // The last chunk also covers everything above it: no row exists there.
    unit.covered.push(
        from..=if read.done {
            RowId::MAX
        } else {
            read.covered_to
        },
    );
    commit(inner, generation.id, unit, now)
}

/// What one write transaction applies.
pub(crate) struct Unit {
    batch: Batch,
    /// Every row the read saw, with its GUID when known.
    present: BTreeMap<RowId, Option<String>>,
    /// Complete reads: stored rows in these ranges absent from `present` are deleted.
    covered: Vec<RangeInclusive<RowId>>,
    /// The batch holds every chat in `chat.db`, so stored chats absent from it are deleted.
    all_chats: bool,
    cursor: Cursor,
}

impl Unit {
    fn new(batch: Batch, cursor: Cursor) -> Unit {
        let rows = batch
            .rows
            .iter()
            .map(|row| (row.rowid, Some(row.guid.clone())));
        let failures = batch.failures.iter().map(|f| (f.rowid, f.guid.clone()));
        Unit {
            present: rows.chain(failures).collect(),
            batch,
            covered: Vec::new(),
            all_chats: false,
            cursor,
        }
    }
}

/// Applies `unit` in one write transaction, then emits `Changed` and `CoverageChanged`.
fn commit(inner: &Inner, generation: i64, unit: Unit, now: UnixMs) -> Result<(), StoreError> {
    let members = unit.batch.chats.iter().flat_map(|chat| &chat.members);
    let senders = unit.batch.rows.iter().filter_map(|row| match &row.sender {
        Sender::Handle { address, .. } => Some(address.as_str()),
        Sender::Me => None,
    });
    let contacts = inner.contacts_for(members.map(|member| member.address.as_str()).chain(senders));
    let (search, access) = (inner.search.clone(), inner.contacts.clone());
    let (conversations, changed) = inner.db.write(move |tx| {
        // Checked again inside the transaction: names looked up before a revocation, whose
        // refresh may already have committed, must not be written after it.
        let contacts = match access.access() {
            Access::Authorized => contacts,
            _ => HashMap::new(),
        };
        apply(tx, &search, generation, &unit, &contacts, now)
    })?;
    inner.changed(conversations);
    if changed {
        inner.coverage_changed();
    }
    Ok(())
}

fn apply(
    tx: &Transaction,
    search: &Search,
    generation: i64,
    unit: &Unit,
    contacts: &HashMap<String, Contact>,
    now: UnixMs,
) -> Result<(Vec<ConversationId>, bool), StoreError> {
    let before = tx.total_changes();
    let mut touched = Touched::default();
    for chat in &unit.batch.chats {
        apply_chat(tx, generation, chat, contacts, &mut touched)?;
    }
    if unit.all_chats {
        let keep = unit.batch.chats.iter().map(|c| c.guid.as_str()).collect();
        for group in store::delete_chats_except(tx, generation, &keep, &mut touched)? {
            regroup(tx, generation, &group, &mut touched)?;
        }
    }
    for row in &unit.batch.rows {
        apply_row(tx, search, generation, row, contacts, &mut touched)?;
    }
    for failure in &unit.batch.failures {
        store::record_failure(tx, generation, failure, now)?;
        if let Some(message) = store::quarantine(tx, generation, failure.rowid, &mut touched)? {
            index(
                search,
                tx,
                &[IndexChange::MessageText {
                    message,
                    text: None,
                }],
            )?;
        }
    }
    for range in &unit.covered {
        store::delete_absent(tx, generation, range, &unit.present, &mut touched)?;
    }
    store::update_last_message_at(tx, &touched)?;
    let seen: Vec<(RowId, &str)> = unit
        .present
        .iter()
        .filter_map(|(rowid, guid)| Some((*rowid, guid.as_deref()?)))
        .collect();
    store::update_anchors(tx, generation, &seen)?;
    store::set_cursor(tx, generation, unit.cursor, now)?;
    let conversations = touched.conversations.into_iter().map(ConversationId);
    Ok((conversations.collect(), tx.total_changes() > before))
}

fn participant(
    tx: &Transaction,
    generation: i64,
    address: &str,
    service: &Service,
    contacts: &HashMap<String, Contact>,
) -> Result<i64, InfraError> {
    let contact = contacts.get(&normalize(address));
    store::put_participant(tx, generation, address, service, contact)
}

/// Upserts a changed chat and groups it into its conversation, then re-keys the lookup groups it
/// joined or left, since a group is keyed by its lowest stored GUID.
fn apply_chat(
    tx: &Transaction,
    generation: i64,
    chat: &ChatRow,
    contacts: &HashMap<String, Contact>,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let stored = store::chat(tx, generation, &chat.guid)?;
    if stored
        .as_ref()
        .is_some_and(|stored| stored.hash == chat.hash)
    {
        return Ok(());
    }
    let members = chat
        .members
        .iter()
        .map(|member| participant(tx, generation, &member.address, &member.service, contacts))
        .collect::<Result<Vec<_>, _>>()?;
    let group = chat.lookup_group.as_deref().filter(|_| chat.is_group);
    let linked: Vec<String> = match group {
        Some(group) => store::linked_chats(tx, generation, group)?
            .into_iter()
            .map(|linked| linked.guid)
            .collect(),
        None => Vec::new(),
    };
    let key = merge::key(chat, &linked);
    let conversation = store::put_conversation(tx, generation, &key, chat.is_group)?;
    store::put_chat(tx, generation, chat, conversation, &members, touched)?;
    let left = stored.as_ref().and_then(|stored| stored.group.clone());
    if let Some(stored) = stored.filter(|stored| stored.conversation != conversation) {
        store::move_chat(tx, stored.id, stored.conversation, conversation, touched)?;
    }
    for group in group.into_iter().chain(left.as_deref()) {
        regroup(tx, generation, group, touched)?;
    }
    Ok(())
}

/// Moves every stored group chat sharing `lookup_group` into the conversation keyed by their
/// lowest GUID.
fn regroup(
    tx: &Transaction,
    generation: i64,
    lookup_group: &str,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    let chats = store::linked_chats(tx, generation, lookup_group)?;
    let Some(key) = merge::group_key(chats.iter().map(|chat| chat.guid.as_str())) else {
        return Ok(());
    };
    let conversation = store::put_conversation(tx, generation, &key, true)?;
    for chat in chats
        .iter()
        .filter(|chat| chat.conversation != conversation)
    {
        store::move_chat(tx, chat.id, chat.conversation, conversation, touched)?;
    }
    Ok(())
}

fn apply_row(
    tx: &Transaction,
    search: &Search,
    generation: i64,
    row: &DecodedRow,
    contacts: &HashMap<String, Contact>,
    touched: &mut Touched,
) -> Result<(), StoreError> {
    store::delete_failure(tx, generation, row.rowid)?;
    let sender = |tx| match &row.sender {
        Sender::Me => Ok(None),
        Sender::Handle { address, service } => {
            participant(tx, generation, address, service, contacts).map(Some)
        }
    };
    match apply::change(row) {
        Change::Delete => store::delete_message(tx, generation, &row.guid, touched)?,
        Change::Reaction(reaction) => {
            let sender = sender(tx)?;
            let stored = store::reaction_rowid(tx, generation, &reaction, sender)?;
            if reactions::supersedes(stored, reaction.rowid) {
                store::put_reaction(tx, generation, &reaction, sender, touched)?;
            }
        }
        Change::Message(message) => {
            let stored = store::message_hash(tx, generation, &row.guid)?;
            if stored.as_deref() == Some(row.hash.as_slice()) {
                return Ok(());
            }
            let chats = store::chat_ids(tx, generation, message.chats)?;
            let id =
                store::put_message(tx, generation, row, &message, sender(tx)?, &chats, touched)?;
            let id = MessageId(id);
            let mut changes = vec![IndexChange::MessageText {
                message: id,
                text: message.body.map(str::to_owned),
            }];
            let attachments = store::put_attachments(tx, id.0, message.attachments)?;
            changes.extend(attachments.into_iter().zip(message.attachments).map(
                |(attachment, decoded)| IndexChange::AttachmentName {
                    attachment,
                    message: id,
                    name: decoded.name.clone(),
                },
            ));
            let links = store::put_links(tx, id.0, &message.links)?;
            changes.extend(
                links
                    .into_iter()
                    .zip(&message.links)
                    .map(|(link, decoded)| IndexChange::Link {
                        link,
                        message: id,
                        text: Some(LinkText {
                            url: decoded.url.to_owned(),
                            domain: decoded.domain.clone(),
                            title: decoded.title.map(str::to_owned),
                            site_name: decoded.site_name.map(str::to_owned),
                        }),
                    }),
            );
            index(search, tx, &changes)?;
        }
    }
    Ok(())
}

/// Search's `index` fails only on the database.
fn index(search: &Search, tx: &Transaction, changes: &[IndexChange]) -> Result<(), StoreError> {
    search.index(tx, changes).map_err(|error| match error {
        SearchError::Db(error) => error.into(),
        _ => InfraError::Sqlite(rusqlite::ErrorCode::Unknown).into(),
    })
}
