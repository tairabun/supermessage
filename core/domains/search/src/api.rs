use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use rusqlite::{ErrorCode, Transaction};
use serde::{Deserialize, Serialize};
use sm_ids::{AttachmentId, ConversationId, LinkId, MessageId, ParticipantId, UnixMs};
use sm_infra::{Bus, Db, InfraError, Worker, spawn_worker};

use crate::{
    domain::parse::{self, Directory, Syntax},
    service::{self, Results, Sessions, now_ms},
    store,
};

const MAX_LIMIT: u16 = 100;
const SUGGEST_BUDGET: Duration = Duration::from_millis(30);

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub struct SearchRequest {
    /// The query language, as typed.
    pub text: String,
    /// The user's choice for each ambiguous `from:`/`in:` token.
    pub resolved: Vec<Resolution>,
    pub sort: Sort,
    /// IANA name of the displayed time zone, for `after:`/`before:`.
    pub time_zone: String,
}

/// `token` is the parser's token index: the 0-based position of the filter among the
/// whitespace-separated tokens of the text, the same index `FilterChip::token` and
/// `ParseProblem::Ambiguous::token` report. Callers resolve an ambiguity by echoing that token.
#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub struct Resolution {
    pub token: u16,
    pub target: FilterTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum FilterTarget {
    Participant(ParticipantId),
    Me,
    Conversation(ConversationId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum Sort {
    Relevance,
    Newest,
    Oldest,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct ParsedQuery {
    pub chips: Vec<FilterChip>,
    pub problems: Vec<ParseProblem>,
}

/// `label` reads like "From Alex Kim" or "After Jan 1, 2026".
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct FilterChip {
    pub token: u16,
    pub label: String,
}

/// Offsets are UTF-16 code units into the text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub enum ParseProblem {
    Invalid {
        start: u16,
        end: u16,
        reason: InvalidReason,
    },
    /// A filter with nothing after it, such as `from:`.
    Incomplete { start: u16, end: u16 },
    /// At most 10 candidates.
    Ambiguous {
        token: u16,
        candidates: Vec<Candidate>,
    },
    /// `from:`/`in:` matches nobody.
    NoMatch { token: u16 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum InvalidReason {
    UnknownFilter,
    BadDate,
    UnclosedQuote,
    EmptyQuery,
}

/// `detail` is the address for a person and the member list for a conversation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Candidate {
    pub target: FilterTarget,
    pub label: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
#[serde(transparent)]
pub struct SessionId(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum DocumentKind {
    MessageText,
    Link,
    AttachmentName,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum MatchedField {
    Body,
    Url,
    LinkTitle,
    AttachmentName,
}

/// `highlights` are UTF-16 ranges in `text`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Snippet {
    pub text: String,
    pub highlights: Vec<(u16, u16)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct SearchHit {
    pub kind: DocumentKind,
    pub message: MessageId,
    pub conversation: ConversationId,
    pub conversation_title: String,
    /// Display name or address; `None` when from the user.
    pub sender: Option<String>,
    pub from_me: bool,
    pub sent_at: UnixMs,
    pub matched: MatchedField,
    pub snippet: Snippet,
    /// The original URL, for link hits.
    pub url: Option<String>,
    /// Labeled; opens as a read-only preview.
    pub recently_deleted: bool,
}

/// A conversation whose name matches the query; `members` is its member list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct ConversationHit {
    pub conversation: ConversationId,
    pub title: String,
    pub members: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct SearchPage {
    pub session: SessionId,
    pub total: u64,
    pub offset: u32,
    /// The offset of the next page, `None` after the last. Pages skip documents deleted since the
    /// session started, so a page can hold fewer than `limit` hits, even none, before the end.
    pub next: Option<u32>,
    pub hits: Vec<SearchHit>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct Suggestion {
    pub term: String,
    pub replacement: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, specta::Type)]
pub struct SavedSearch {
    pub id: i64,
    pub name: String,
    pub text: String,
    pub created_at: UnixMs,
}

/// `None` removes the document.
#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub enum IndexChange {
    MessageText {
        message: MessageId,
        text: Option<String>,
    },
    Link {
        link: LinkId,
        message: MessageId,
        text: Option<LinkText>,
    },
    AttachmentName {
        attachment: AttachmentId,
        message: MessageId,
        name: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, specta::Type)]
pub struct LinkText {
    pub url: String,
    pub domain: String,
    pub title: Option<String>,
    pub site_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SearchEvent {
    RebuildProgress {
        kind: DocumentKind,
        done: u64,
        total: u64,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum SearchError {
    /// search.invalid_query
    #[error("invalid query")]
    InvalidQuery(Vec<ParseProblem>),
    /// search.session_expired; run the search again.
    #[error("session expired")]
    SessionExpired,
    /// search.name_taken
    #[error("name taken")]
    NameTaken,
    /// search.not_found
    #[error("not found")]
    NotFound,
    /// search.db
    #[error("db")]
    Db(#[from] InfraError),
}

/// A cheap `Clone` handle: message-store indexes through one, the app's commands search through another.
#[derive(Clone)]
pub struct Search(Arc<Inner>);

struct Inner {
    db: Db,
    bus: Bus<SearchEvent>,
    sessions: Mutex<Sessions>,
}

impl Search {
    pub fn new(db: Db) -> Search {
        Search(Arc::new(Inner {
            db,
            bus: Bus::new(),
            sessions: Mutex::new(Sessions::new(now_ms())),
        }))
    }

    pub fn start(&self) -> Worker<()> {
        let inner = self.0.clone();
        spawn_worker("search-rebuild", move |commands, stop| {
            service::rebuild(&inner.db, &inner.bus, &commands, &stop);
        })
    }

    pub fn index(&self, tx: &Transaction, changes: &[IndexChange]) -> Result<(), SearchError> {
        Ok(service::index(tx, changes)?)
    }

    pub fn parse(&self, text: &str, resolved: &[Resolution], time_zone: &str) -> ParsedQuery {
        let syntax = parse::tokenize(text);
        let directory = self.directory(&syntax).unwrap_or_else(|error| {
            tracing::error!(?error, "filter resolution failed");
            Directory::default()
        });
        syntax.resolve(resolved, time_zone, &directory).0
    }

    pub fn retrieve(&self, request: &SearchRequest, limit: u16) -> Result<SearchPage, SearchError> {
        let syntax = parse::tokenize(&request.text);
        let directory = self.directory(&syntax)?;
        let (parsed, query) = syntax.resolve(&request.resolved, &request.time_zone, &directory);
        if !parsed.problems.is_empty() {
            return Err(SearchError::InvalidQuery(parsed.problems));
        }
        let now = now_ms();
        let ids = self
            .0
            .db
            .read(|tx| store::matching_ids(tx, &query, request.sort, now))?;
        let results = Results {
            ids,
            terms: query.terms,
            conversation: query.conversations.first().copied(),
        };
        let (session, results) = self.sessions().insert(results, Instant::now());
        self.slice(session, &results, 0, limit)
    }

    pub fn page(
        &self,
        session: &SessionId,
        offset: u32,
        limit: u16,
    ) -> Result<SearchPage, SearchError> {
        let results = self
            .sessions()
            .get(session, Instant::now())
            .ok_or(SearchError::SessionExpired)?;
        self.slice(session.clone(), &results, offset, limit)
    }

    pub fn suggest(&self, text: &str) -> Vec<Suggestion> {
        let deadline = Instant::now() + SUGGEST_BUDGET;
        let syntax = parse::tokenize(text);
        let words: Vec<&str> = syntax.plain_words().collect();
        if words.is_empty() {
            return Vec::new();
        }
        self.0
            .db
            .read(|tx| service::suggest(tx, &words, deadline))
            .unwrap_or_else(|error| {
                tracing::error!(?error, "suggest failed");
                Vec::new()
            })
    }

    /// The conversations a query of words and phrases names; none when it has a filter.
    pub fn conversations(&self, text: &str) -> Result<Vec<ConversationHit>, SearchError> {
        let syntax = parse::tokenize(text);
        let Some(words) = syntax.words() else {
            return Ok(Vec::new());
        };
        Ok(self.0.db.read(|tx| service::conversations(tx, &words))?)
    }

    pub fn saved_searches(&self) -> Result<Vec<SavedSearch>, SearchError> {
        Ok(self.0.db.read(store::saved_searches)?)
    }

    pub fn save_search(&self, name: &str, text: &str) -> Result<SavedSearch, SearchError> {
        let (name, text, now) = (name.to_owned(), text.to_owned(), now_ms());
        self.0
            .db
            .write(move |tx| store::insert_saved_search(tx, &name, &text, now))
            .map_err(|error| match error {
                InfraError::Sqlite(ErrorCode::ConstraintViolation) => SearchError::NameTaken,
                error => error.into(),
            })
    }

    pub fn delete_saved_search(&self, id: i64) -> Result<(), SearchError> {
        match self
            .0
            .db
            .write(move |tx| store::delete_saved_search(tx, id))?
        {
            0 => Err(SearchError::NotFound),
            _ => Ok(()),
        }
    }

    /// Ends every result session. Message-store calls it when a wipe makes every id stale, since
    /// new rows reuse the ids a session holds.
    pub fn clear_sessions(&self) {
        self.sessions().clear();
    }

    pub fn events(&self) -> crossbeam_channel::Receiver<SearchEvent> {
        self.0.bus.subscribe()
    }

    /// Hits `offset..offset + limit` of a session's results.
    fn slice(
        &self,
        session: SessionId,
        results: &Results,
        offset: u32,
        limit: u16,
    ) -> Result<SearchPage, SearchError> {
        let start = (offset as usize).min(results.ids.len());
        let end = (start + usize::from(limit.clamp(1, MAX_LIMIT))).min(results.ids.len());
        let hits = self.0.db.read(|tx| {
            service::hits(
                tx,
                &results.ids[start..end],
                &results.terms,
                results.conversation,
            )
        })?;
        Ok(SearchPage {
            session,
            total: results.ids.len() as u64,
            offset,
            next: (end < results.ids.len()).then_some(end as u32),
            hits,
        })
    }

    /// Loads `from:`/`in:` targets only when the query names one.
    fn directory(&self, syntax: &Syntax) -> Result<Directory, InfraError> {
        match syntax.needs_directory() {
            true => self.0.db.read(store::directory),
            false => Ok(Directory::default()),
        }
    }

    fn sessions(&self) -> std::sync::MutexGuard<'_, Sessions> {
        self.0
            .sessions
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
