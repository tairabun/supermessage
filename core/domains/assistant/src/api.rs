use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use crossbeam_channel::{Receiver, Sender, unbounded};
use serde::Serialize;
use sm_ids::UnixMs;
use sm_infra::{Bus, Db, InfraError};
use sm_message_store::{MessageStore, StoreError};
use sm_model_api::{Endpoint, ModelApi, ModelError};
use sm_search::Search;

use crate::{
    domain,
    items::Item,
    keychain::{KeyStore, Keychain},
    store,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub struct ChatItem {
    pub id: i64,
    pub created_at: UnixMs,
    /// From an earlier generation: shown, never sent, and its citations do not open.
    pub stale: bool,
    pub item: Item,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub enum RunState {
    Idle,
    Running,
    /// The chat ends in a turn with no answer; `code` is why, when this run failed.
    Unfinished {
        code: Option<String>,
    },
}

/// One page of the chat, oldest first; `older` is the cursor for the page before it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub struct Chat {
    pub state: RunState,
    pub items: Vec<ChatItem>,
    pub older: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssistantEvent {
    /// An item was stored, or a run started, ended, or was stopped.
    Changed,
    /// The step in progress has this text so far.
    Delta { text: String },
    /// The reader chose another model or key, or the key was forgotten.
    ModelChanged,
}

/// The reader's model, as Settings shows it. The key itself never leaves the Keychain and memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
pub struct ModelSettings {
    pub base_url: String,
    pub model: String,
    pub has_key: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum AssistantError {
    /// A run is in progress.
    #[error("busy")]
    Busy,
    /// Empty text or text too long, nothing to retry, or a model setting that is not one.
    #[error("invalid argument")]
    InvalidArgument,
    /// No model is chosen yet, or it has no API key.
    #[error("not configured")]
    NotConfigured,
    /// No connection to the model's endpoint, or no answer in time.
    #[error("offline")]
    Offline,
    /// The endpoint refused the key (401 or 403).
    #[error("unauthorized")]
    Unauthorized,
    /// The endpoint has no such URL or model (404).
    #[error("not found")]
    NotFound,
    /// The endpoint said to slow down (429).
    #[error("rate limited")]
    RateLimited,
    /// Another status, a response that is not a completion, a completion cut short, or a tool
    /// call that fits no tool.
    #[error("model")]
    Model,
    /// The API key could not be saved in the Keychain.
    #[error("keychain")]
    Keychain,
    #[error("store")]
    Store(#[from] StoreError),
    #[error("db")]
    Db(#[from] InfraError),
}

impl AssistantError {
    /// Its code; commands and logs report only it.
    pub fn code(&self) -> &'static str {
        match self {
            AssistantError::Busy => "assistant.busy",
            AssistantError::InvalidArgument => "assistant.invalid_argument",
            AssistantError::NotConfigured => "assistant.not_configured",
            AssistantError::Offline => "assistant.offline",
            AssistantError::Unauthorized => "assistant.unauthorized",
            AssistantError::NotFound => "assistant.not_found",
            AssistantError::RateLimited => "assistant.rate_limited",
            AssistantError::Model => "assistant.model",
            AssistantError::Keychain => "assistant.keychain",
            AssistantError::Store(error) => error.code(),
            AssistantError::Db(_) => "assistant.db",
        }
    }

    /// Whether the same request may work when tried again.
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            AssistantError::Offline | AssistantError::RateLimited | AssistantError::Model
        )
    }
}

impl From<ModelError> for AssistantError {
    fn from(error: ModelError) -> Self {
        match error {
            // Checked when it was saved; a stored URL that is not one is no model at all.
            ModelError::InvalidEndpoint => AssistantError::NotConfigured,
            ModelError::Offline => AssistantError::Offline,
            ModelError::Unauthorized => AssistantError::Unauthorized,
            ModelError::NotFound => AssistantError::NotFound,
            ModelError::RateLimited => AssistantError::RateLimited,
            ModelError::Status(_) | ModelError::Malformed => AssistantError::Model,
        }
    }
}

pub(crate) struct Shared {
    pub running: AtomicBool,
    pub stop: AtomicBool,
    /// Why the last run failed, until the next one starts.
    pub failure: Mutex<Option<&'static str>>,
}

/// A cheap `Clone` handle.
#[derive(Clone)]
pub struct Assistant {
    pub(crate) db: Db,
    pub(crate) search: Search,
    pub(crate) store: MessageStore,
    pub(crate) api: ModelApi,
    pub(crate) keys: Arc<dyn KeyStore>,
    /// The key as last read from or written to `keys`; read once, when first needed.
    pub(crate) key: Arc<Mutex<Option<Option<String>>>>,
    pub(crate) bus: Arc<Bus<AssistantEvent>>,
    pub(crate) shared: Arc<Shared>,
    /// Wakes the worker to run.
    pub(crate) wake: (Sender<()>, Receiver<()>),
}

pub(crate) fn now() -> UnixMs {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as UnixMs)
}

impl Assistant {
    /// Calls the reader's model through `api`, with its key in the Keychain.
    pub fn new(db: Db, search: Search, store: MessageStore, api: ModelApi) -> Assistant {
        Assistant::with_keys(db, search, store, api, Keychain)
    }

    /// As [`Assistant::new`], with the key kept elsewhere.
    pub fn with_keys(
        db: Db,
        search: Search,
        store: MessageStore,
        api: ModelApi,
        keys: impl KeyStore + 'static,
    ) -> Assistant {
        Assistant {
            db,
            search,
            store,
            api,
            keys: Arc::new(keys),
            key: Arc::default(),
            bus: Arc::new(Bus::new()),
            shared: Arc::new(Shared {
                running: AtomicBool::new(false),
                stop: AtomicBool::new(false),
                failure: Mutex::default(),
            }),
            wake: unbounded(),
        }
    }

    pub fn events(&self) -> Receiver<AssistantEvent> {
        self.bus.subscribe()
    }

    /// The reader's model; `None` until one is chosen.
    pub fn model(&self) -> Result<Option<ModelSettings>, AssistantError> {
        let model = self.db.read(store::model)?;
        Ok(model.map(|(base_url, model)| ModelSettings {
            base_url,
            model,
            has_key: self.api_key().is_some(),
        }))
    }

    /// Chooses the model. `api_key` replaces the stored key when it is given, and keeps it when
    /// not. `InvalidArgument` for a URL that is not HTTPS, an empty model, or no key at all.
    pub fn set_model(
        &self,
        base_url: &str,
        model: &str,
        api_key: Option<&str>,
    ) -> Result<(), AssistantError> {
        let base_url =
            sm_model_api::base_url(base_url).map_err(|_| AssistantError::InvalidArgument)?;
        let model = model.trim().to_owned();
        let api_key = api_key.map(str::trim);
        let keyless = match api_key {
            Some(key) => key.is_empty(),
            None => self.api_key().is_none(),
        };
        if model.is_empty() || keyless {
            return Err(AssistantError::InvalidArgument);
        }
        if let Some(key) = api_key {
            if !self.keys.save(key) {
                return Err(AssistantError::Keychain);
            }
            *self.key.lock().unwrap_or_else(PoisonError::into_inner) = Some(Some(key.into()));
        }
        self.db
            .write(move |tx| store::set_model(tx, &base_url, &model))?;
        self.bus.emit(AssistantEvent::ModelChanged);
        Ok(())
    }

    /// Forgets the API key, as Delete Local Data does: the model it belongs to goes with the
    /// database.
    pub fn forget_api_key(&self) {
        self.keys.clear();
        *self.key.lock().unwrap_or_else(PoisonError::into_inner) = Some(None);
        self.bus.emit(AssistantEvent::ModelChanged);
    }

    fn api_key(&self) -> Option<String> {
        self.key
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(|| self.keys.load())
            .clone()
    }

    /// Where a step goes: the chosen model, with its key.
    pub(crate) fn endpoint(&self) -> Result<Endpoint, AssistantError> {
        let (base_url, model) = self
            .db
            .read(store::model)?
            .ok_or(AssistantError::NotConfigured)?;
        Ok(Endpoint {
            base_url,
            model,
            api_key: self.api_key().ok_or(AssistantError::NotConfigured)?,
        })
    }

    /// The `limit` (1..=200) newest items with an id below `before`, oldest first.
    pub fn chat(&self, before: Option<i64>, limit: u16) -> Result<Chat, AssistantError> {
        if !(1..=200).contains(&limit) {
            return Err(AssistantError::InvalidArgument);
        }
        // Read before the items: a run that ends meanwhile then still reads as running, and the
        // event at its end brings the reader back, never as a turn left unanswered.
        let running = self.shared.running.load(Ordering::Acquire);
        let generation = self.store.generation()?;
        let (last_turn, mut rows) = self.db.read(|tx| {
            Ok::<_, InfraError>((
                store::last_turn(tx, generation)?,
                store::page(tx, generation, before, limit + 1)?,
            ))
        })?;
        let older = (rows.len() > usize::from(limit))
            .then(|| rows.truncate(limit.into()))
            .and_then(|()| rows.last().map(|row| row.0));
        let state = if running {
            RunState::Running
        } else if domain::unfinished(last_turn.as_ref()) {
            RunState::Unfinished {
                code: self.failure().map(Into::into),
            }
        } else {
            RunState::Idle
        };
        let items = rows
            .into_iter()
            .rev()
            .map(|(id, created_at, stale, item)| ChatItem {
                id,
                created_at,
                stale,
                item,
            })
            .collect();
        Ok(Chat {
            state,
            items,
            older,
        })
    }

    /// Stores the reader's message and starts a run.
    pub fn ask(&self, text: String) -> Result<(), AssistantError> {
        let text = text.trim().to_owned();
        if text.is_empty() || text.chars().count() > domain::MAX_QUESTION {
            return Err(AssistantError::InvalidArgument);
        }
        self.begin(|_| true)?;
        let generation = self.store.generation();
        let stored = generation
            .map_err(AssistantError::from)
            .and_then(|generation| {
                let at = now();
                Ok(self
                    .db
                    .write(move |tx| store::append(tx, generation, at, &Item::User { text }))?)
            });
        self.started(stored)
    }

    /// Starts a run from where the chat stands, when it ends in a turn with no answer.
    pub fn retry(&self) -> Result<(), AssistantError> {
        self.begin(domain::unfinished)?;
        self.started(Ok(()))
    }

    /// Ends the run in progress between two lines of a response; the step under way stores nothing.
    pub fn stop(&self) {
        self.shared.stop.store(true, Ordering::Release);
    }

    /// Claims the run, when none is in progress and `allowed` by where the chat stands.
    fn begin(&self, allowed: impl FnOnce(Option<&Item>) -> bool) -> Result<(), AssistantError> {
        let generation = self.store.generation()?;
        let last_turn = self.db.read(|tx| store::last_turn(tx, generation))?;
        if !allowed(last_turn.as_ref()) {
            return Err(AssistantError::InvalidArgument);
        }
        let claimed =
            self.shared
                .running
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire);
        claimed.map(|_| ()).map_err(|_| AssistantError::Busy)
    }

    /// Wakes the worker for the claimed run, or gives the claim back when its start failed.
    fn started(&self, stored: Result<(), AssistantError>) -> Result<(), AssistantError> {
        if stored.is_err() {
            self.shared.running.store(false, Ordering::Release);
            return stored;
        }
        self.shared.stop.store(false, Ordering::Release);
        *self
            .shared
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.bus.emit(AssistantEvent::Changed);
        let _ = self.wake.0.send(());
        Ok(())
    }

    pub(crate) fn failure(&self) -> Option<&'static str> {
        *self
            .shared
            .failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
