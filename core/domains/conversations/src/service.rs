//! The thumbnail worker: rendering newest request first, LRU eviction, and the last-used flush.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crossbeam_channel::{Receiver, Sender, bounded, select};
use sha2::{Digest, Sha256};
use sm_ids::{AttachmentId, UnixMs};
use sm_infra::{Bus, Db, InfraError, StopToken};
use sm_message_store::MessageStore;

use crate::{ConversationsError, ConversationsEvent, ThumbSize, store};

/// The cache's cap on the total `bytes` of its thumbnails.
pub(crate) const CAP: i64 = 500_000_000;
const FLUSH_EVERY: Duration = Duration::from_secs(30);
/// Failed renders of one thumbnail before it is treated as unrenderable until restart.
const ATTEMPTS: u8 = 3;

pub fn now_ms() -> UnixMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as UnixMs)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the worker renders with: QuickLook, or a test double.
pub(crate) trait Renderer: Send + Sync {
    /// Writes a PNG of `source`, at most `pixels` on its longest side, to `destination`.
    fn render(&self, source: &Path, pixels: u32, destination: &Path) -> Render;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Render {
    Rendered,
    /// QuickLook cannot render this content.
    Unsupported,
    /// Anything else, such as a timeout or a failed save; retried on a later request.
    Failed,
}

/// A thumbnail's identity: the attachment GUID, which survives re-imports, and the size.
type Key = (String, ThumbSize);

pub(crate) struct Job {
    pub attachment: AttachmentId,
    pub guid: String,
    pub size: ThumbSize,
    pub path: PathBuf,
}

#[derive(Default)]
struct State {
    /// Oldest request first; the worker takes from the end.
    queue: Vec<Job>,
    /// Thumbnails QuickLook could not render, until restart.
    unrenderable: HashSet<Key>,
    /// Failed renders so far of thumbnails not yet unrenderable.
    failures: HashMap<Key, u8>,
    /// `last_used_at` updates waiting for the next flush.
    used: HashMap<Key, UnixMs>,
}

pub(crate) struct Inner {
    pub db: Db,
    pub dir: PathBuf,
    pub store: MessageStore,
    pub bus: Bus<ConversationsEvent>,
    renderer: Box<dyn Renderer>,
    state: Mutex<State>,
    wake: (Sender<()>, Receiver<()>),
}

impl Inner {
    pub fn new(db: Db, dir: PathBuf, store: MessageStore, renderer: Box<dyn Renderer>) -> Inner {
        Inner {
            db,
            dir,
            store,
            bus: Bus::new(),
            renderer,
            state: Mutex::default(),
            wake: bounded(1),
        }
    }

    pub fn used(&self, guid: String, size: ThumbSize, at: UnixMs) {
        lock(&self.state).used.insert((guid, size), at);
    }

    pub fn renderable(&self, guid: &str, size: ThumbSize) -> bool {
        !lock(&self.state)
            .unrenderable
            .contains(&(guid.to_owned(), size))
    }

    /// Queues `job` as the newest request, replacing an earlier request for the same thumbnail.
    pub fn queue(&self, job: Job) {
        let mut state = lock(&self.state);
        state
            .queue
            .retain(|queued| (&queued.guid, queued.size) != (&job.guid, job.size));
        state.queue.push(job);
        let _ = self.wake.0.try_send(());
    }
}

pub(crate) fn run(inner: &Inner, commands: &Receiver<()>, stop: &StopToken) {
    let mut flush_at = Instant::now() + FLUSH_EVERY;
    while !stop.is_stopped() {
        if Instant::now() >= flush_at {
            flush(inner);
            flush_at = Instant::now() + FLUSH_EVERY;
        }
        if render_next(inner, now_ms()) {
            continue;
        }
        select! {
            recv(commands) -> command => if command.is_err() { break },
            recv(inner.wake.1) -> _ => {}
            default(flush_at.saturating_duration_since(Instant::now())) => {}
        }
    }
    flush(inner);
}

/// Renders the newest queued request; `false` when none is queued.
pub(crate) fn render_next(inner: &Inner, now: UnixMs) -> bool {
    let Some(job) = lock(&inner.state).queue.pop() else {
        return false;
    };
    if let Err(error) = render(inner, job, now) {
        tracing::warn!(?error, "thumbnail not stored");
    }
    true
}

/// Renders into a staged file, then stores the row, evicts to the cap, and moves the file into
/// place in one transaction; evicted files are deleted after it commits.
fn render(inner: &Inner, job: Job, now: UnixMs) -> Result<(), ConversationsError> {
    let Job {
        attachment,
        guid,
        size,
        path,
    } = job;
    if inner
        .db
        .read(|tx| store::file_name(tx, &guid, size))?
        .is_some()
    {
        return Ok(());
    }
    let name = file_name(&guid, size);
    let (file, staged) = (
        inner.dir.join(&name),
        inner.dir.join(format!("{name}.part")),
    );
    let rendered = inner.renderer.render(&path, size.pixels(), &staged);
    let bytes = fs::metadata(&staged).map_or(0, |metadata| metadata.len() as i64);
    if rendered != Render::Rendered || bytes == 0 {
        let _ = fs::remove_file(&staged);
        let mut state = lock(&inner.state);
        let key = (guid, size);
        let failures = state.failures.entry(key.clone()).or_default();
        *failures += 1;
        if rendered == Render::Unsupported || *failures >= ATTEMPTS {
            state.failures.remove(&key);
            state.unrenderable.insert(key);
        }
        return Ok(());
    }
    // Buffered uses count before eviction picks the least recently used.
    let used = std::mem::take(&mut lock(&inner.state).used);
    let committed = inner.db.write({
        let (file, staged) = (file.clone(), staged.clone());
        move |tx| {
            store::touch(tx, &used)?;
            store::insert(tx, &guid, size, &name, bytes, now)?;
            let evicted = store::evict(tx, CAP)?;
            fs::rename(&staged, &file).map_err(InfraError::from)?;
            Ok::<_, InfraError>(evicted)
        }
    });
    match committed {
        Ok(evicted) => {
            for name in evicted {
                let _ = fs::remove_file(inner.dir.join(name));
            }
            inner
                .bus
                .emit(ConversationsEvent::ThumbnailReady { attachment, size });
            Ok(())
        }
        Err(error) => {
            let _ = fs::remove_file(staged);
            let _ = fs::remove_file(file);
            Err(error.into())
        }
    }
}

/// Writes the buffered `last_used_at` updates in one transaction.
pub(crate) fn flush(inner: &Inner) {
    let used = std::mem::take(&mut lock(&inner.state).used);
    if used.is_empty() {
        return;
    }
    if let Err(error) = inner.db.write(move |tx| store::touch(tx, &used)) {
        tracing::warn!(?error, "thumbnail use not stored");
    }
}

/// Hex SHA-256 of the attachment GUID and size: never the attachment's name.
pub(crate) fn file_name(guid: &str, size: ThumbSize) -> String {
    let digest = Sha256::digest(format!("{guid}:{}", size.name()));
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{hex}.png")
}

impl ThumbSize {
    /// The `size` column's value.
    pub(crate) fn name(self) -> &'static str {
        match self {
            ThumbSize::Small => "small",
            ThumbSize::Large => "large",
        }
    }

    fn pixels(self) -> u32 {
        match self {
            ThumbSize::Small => 128,
            ThumbSize::Large => 512,
        }
    }
}
