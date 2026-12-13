//! Search over message-store rows inserted directly with SQL, as `sm-message-store` will write them.

use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use rusqlite::params;
use sm_ids::{AttachmentId, ConversationId, LinkId, MessageId, ParticipantId};
use sm_infra::{Db, InfraError, Paths};
use sm_search::{
    DocumentKind, FilterTarget, IndexChange, InvalidReason, LinkText, MatchedField, ParseProblem,
    Resolution, Search, SearchError, SearchEvent, SearchHit, SearchRequest, Sort,
};
use tempfile::TempDir;

/// 2026-01-01T00:00:00Z
const JAN_1: i64 = 1_767_225_600_000;
const HOUR: i64 = 3_600_000;
const ALEX: i64 = 1;
const ALEX_EMAIL: i64 = 2;
const SAM: i64 = 3;
const DM_ALEX: i64 = 1;
const WEEKEND: i64 = 2;

struct Fixture {
    _home: TempDir,
    db: Db,
    search: Search,
}

/// A message as message-store would store and index it. `sender: None` is the user.
struct Msg {
    id: i64,
    conversation: i64,
    sender: Option<i64>,
    sent_at: i64,
    body: Option<&'static str>,
    state: &'static str,
    links: Vec<(i64, &'static str, &'static str, Option<&'static str>)>,
    attachments: Vec<(i64, &'static str)>,
}

fn msg(id: i64, conversation: i64, sender: Option<i64>, sent_at: i64, body: &'static str) -> Msg {
    Msg {
        id,
        conversation,
        sender,
        sent_at,
        body: Some(body),
        state: "visible",
        links: Vec::new(),
        attachments: Vec::new(),
    }
}

fn fixture() -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let db = Db::open(&Paths::resolve_in(home.path(), "app.test").unwrap()).unwrap();
    sql(
        &db,
        "INSERT INTO source_generation (id, schema_fingerprint, created_at) VALUES (1, 'f', 0);
         INSERT INTO participant (id, generation_id, address, service, contact_name) VALUES
           (1, 1, '+15550001', 'iMessage', 'Alex Kim'),
           (2, 1, 'alex@example.com', 'iMessage', 'Alex Kim'),
           (3, 1, '+15550003', 'iMessage', 'Sam Lee');
         INSERT INTO conversation (id, generation_id, key, is_group) VALUES
           (1, 1, 'dm:+15550001', 0), (2, 1, 'group:g1', 1);
         INSERT INTO chat (id, generation_id, conversation_id, source_guid, service, identifier, display_name, is_group, last_message_at, source_hash) VALUES
           (1, 1, 1, 'c1', 'iMessage', '+15550001', NULL, 0, 0, x''),
           (2, 1, 2, 'g1', 'iMessage', 'chat1', 'Old Name', 1, 1, x''),
           (3, 1, 2, 'g2', 'SMS', 'chat2', 'Weekend Plans', 1, 2, x'');
         INSERT INTO chat_participant VALUES (1, 1), (2, 1), (2, 3), (3, 2);",
    );
    let search = Search::new(db.clone());
    Fixture {
        _home: home,
        db,
        search,
    }
}

fn sql(db: &Db, batch: &'static str) {
    db.write(move |tx| tx.execute_batch(batch).map_err(InfraError::from))
        .unwrap();
}

impl Fixture {
    fn add(&self, messages: Vec<Msg>) {
        let search = self.search.clone();
        self.db
            .write(move |tx| {
                for m in &messages {
                    tx.execute(
                        "INSERT INTO message (id, generation_id, source_guid, source_rowid, kind, is_from_me, sender_participant_id, service, sent_at, state, body, source_hash)
                         VALUES (?1, 1, 'g' || ?1, ?1, 'message', ?2, ?3, 'iMessage', ?4, ?5, ?6, x'')",
                        params![m.id, m.sender.is_none(), m.sender, m.sent_at, m.state, m.body],
                    )
                    .map_err(InfraError::from)?;
                    tx.execute("INSERT INTO conversation_message VALUES (?1, ?2, ?3)", params![m.conversation, m.sent_at, m.id])
                        .map_err(InfraError::from)?;
                    let mut changes = vec![IndexChange::MessageText {
                        message: MessageId(m.id),
                        text: m.body.map(Into::into),
                    }];
                    for &(id, url, domain, title) in &m.links {
                        tx.execute(
                            "INSERT INTO link (id, message_id, part, url, domain, title) VALUES (?1, ?2, ?1, ?3, ?4, ?5)",
                            params![id, m.id, url, domain, title],
                        )
                        .map_err(InfraError::from)?;
                        changes.push(link_change(id, m.id, url, domain, title));
                    }
                    for &(id, name) in &m.attachments {
                        tx.execute(
                            "INSERT INTO attachment (id, message_id, source_guid, part, name, availability) VALUES (?1, ?2, 'a' || ?1, 0, ?3, 'available')",
                            params![id, m.id, name],
                        )
                        .map_err(InfraError::from)?;
                        changes.push(IndexChange::AttachmentName {
                            attachment: AttachmentId(id),
                            message: MessageId(m.id),
                            name: Some(name.into()),
                        });
                    }
                    search.index(tx, &changes)?;
                }
                Ok::<_, SearchError>(())
            })
            .unwrap();
    }

    /// Runs `update` and the index changes it implies in one transaction, as message-store does.
    fn change(&self, update: &'static str, changes: Vec<IndexChange>) {
        let search = self.search.clone();
        self.db
            .write(move |tx| {
                tx.execute_batch(update).map_err(InfraError::from)?;
                search.index(tx, &changes)
            })
            .unwrap();
    }

    fn request(text: &str, sort: Sort, time_zone: &str) -> SearchRequest {
        SearchRequest {
            text: text.into(),
            resolved: Vec::new(),
            sort,
            time_zone: time_zone.into(),
        }
    }

    /// Every hit, paging 100 at a time.
    fn all(&self, request: &SearchRequest) -> Vec<SearchHit> {
        let first = self.search.retrieve(request, 100).unwrap();
        let mut hits = first.hits;
        while (hits.len() as u64) < first.total {
            hits.extend(
                self.search
                    .page(&first.session, hits.len() as u32, 100)
                    .unwrap()
                    .hits,
            );
        }
        hits
    }

    fn find(&self, text: &str) -> Vec<(DocumentKind, i64)> {
        self.find_in(text, Sort::Oldest, "UTC")
    }

    fn find_in(&self, text: &str, sort: Sort, time_zone: &str) -> Vec<(DocumentKind, i64)> {
        let hits = self.all(&Self::request(text, sort, time_zone));
        hits.into_iter()
            .map(|hit| (hit.kind, hit.message.0))
            .collect()
    }

    fn count(&self, table: &'static str) -> i64 {
        self.db
            .read(|tx| {
                Ok::<i64, InfraError>(tx.query_row(
                    &format!("SELECT count(*) FROM {table}"),
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap()
    }
}

fn link_change(id: i64, message: i64, url: &str, domain: &str, title: Option<&str>) -> IndexChange {
    IndexChange::Link {
        link: LinkId(id),
        message: MessageId(message),
        text: Some(LinkText {
            url: url.into(),
            domain: domain.into(),
            title: title.map(Into::into),
            site_name: None,
        }),
    }
}

const TEXT: DocumentKind = DocumentKind::MessageText;
const LINK: DocumentKind = DocumentKind::Link;
const FILE: DocumentKind = DocumentKind::AttachmentName;

#[test]
fn edit_unsend_link_change_and_rename_leave_only_the_new_text() {
    let f = fixture();
    let mut m = msg(1, DM_ALEX, Some(ALEX), JAN_1, "original plan");
    m.links.push((
        10,
        "https://old.example.com/page",
        "old.example.com",
        Some("Old Title"),
    ));
    m.attachments.push((20, "draft.pdf"));
    f.add(vec![m, msg(2, DM_ALEX, Some(ALEX), JAN_1 + 1, "keep this")]);

    f.change(
        "UPDATE message SET body = 'edited plan' WHERE id = 1",
        vec![IndexChange::MessageText {
            message: MessageId(1),
            text: Some("edited plan".into()),
        }],
    );
    assert_eq!(f.find("original"), []);
    assert_eq!(f.find("edited"), [(TEXT, 1)]);

    f.change(
        "UPDATE link SET url = 'https://new.example.org/x', domain = 'new.example.org', title = 'New Title' WHERE id = 10",
        vec![link_change(10, 1, "https://new.example.org/x", "new.example.org", Some("New Title"))],
    );
    assert_eq!(f.find("old"), []);
    assert_eq!(f.find("example.com/page"), []);
    assert_eq!(f.find("new title"), [(LINK, 1)]);
    assert_eq!(f.find("example.org/x"), [(LINK, 1)]);

    f.change(
        "UPDATE attachment SET name = 'final.pdf' WHERE id = 20",
        vec![IndexChange::AttachmentName {
            attachment: AttachmentId(20),
            message: MessageId(1),
            name: Some("final.pdf".into()),
        }],
    );
    assert_eq!(f.find("draft"), []);
    assert_eq!(f.find("final"), [(FILE, 1)]);

    f.change(
        "UPDATE message SET state = 'unsent', body = NULL WHERE id = 1",
        vec![IndexChange::MessageText {
            message: MessageId(1),
            text: None,
        }],
    );
    assert_eq!(f.find("plan"), []);
    assert_eq!(
        f.find("new title"),
        [],
        "unsending removes the message's link"
    );
    assert_eq!(f.find("final"), [], "and its attachment");
    assert_eq!(f.find("keep"), [(TEXT, 2)]);
    assert_eq!(f.count("search_text"), 1);
}

#[test]
fn deleting_a_message_removes_its_documents_and_index_rows() {
    let f = fixture();
    let mut m = msg(1, DM_ALEX, Some(ALEX), JAN_1, "doomed words");
    m.links
        .push((10, "https://example.com/doomed", "example.com", None));
    m.attachments.push((20, "doomed.png"));
    f.add(vec![m]);
    assert_eq!(f.count("search_document"), 3);
    sql(&f.db, "DELETE FROM message WHERE id = 1");
    for table in ["search_document", "search_text", "search_url"] {
        assert_eq!(f.count(table), 0, "{table}");
    }
    assert_eq!(f.find("doomed"), []);
}

#[test]
fn recently_deleted_messages_stay_searchable_and_labeled() {
    let f = fixture();
    let mut m = msg(1, DM_ALEX, Some(ALEX), JAN_1, "hidden but findable");
    m.state = "recently_deleted";
    f.add(vec![m, msg(2, DM_ALEX, None, JAN_1 + 1, "findable too")]);
    let hits = f.all(&Fixture::request("findable", Sort::Oldest, "UTC"));
    let labels: Vec<_> = hits
        .iter()
        .map(|hit| (hit.message.0, hit.recently_deleted))
        .collect();
    assert_eq!(labels, [(1, true), (2, false)]);
}

#[test]
fn normalization_matches_accents_full_width_and_text_around_emoji() {
    let f = fixture();
    f.add(vec![
        msg(1, DM_ALEX, Some(ALEX), JAN_1, "Meet at the Café"),
        msg(
            2,
            DM_ALEX,
            Some(ALEX),
            JAN_1 + 1,
            "ＡＢＣ Ｃｏｒｐ ｒｅｐｏｒｔ",
        ),
        msg(3, DM_ALEX, Some(ALEX), JAN_1 + 2, "🎉party🎉 tonight 👍🏽"),
    ]);
    for query in ["cafe", "CAFÉ", "café"] {
        assert_eq!(f.find(query), [(TEXT, 1)], "{query}");
    }
    for query in ["abc corp", "ＡＢＣ", "\"abc corp report\""] {
        assert_eq!(f.find(query), [(TEXT, 2)], "{query}");
    }
    assert_eq!(f.find("party tonight"), [(TEXT, 3)]);
}

#[test]
fn pages_visit_every_match_once_while_messages_arrive() {
    let f = fixture();
    f.add(
        (1..=10_000)
            .map(|id| {
                msg(
                    id,
                    DM_ALEX,
                    Some(ALEX),
                    JAN_1 + id,
                    "needle in the haystack",
                )
            })
            .collect(),
    );
    let request = Fixture::request("needle", Sort::Relevance, "UTC");
    let first = f.search.retrieve(&request, 100).unwrap();
    assert_eq!(first.total, 10_000);
    let mut seen: Vec<i64> = first.hits.iter().map(|hit| hit.message.0).collect();
    let mut next = 20_001;
    while seen.len() < 10_000 {
        f.add(vec![msg(
            next,
            DM_ALEX,
            Some(ALEX),
            JAN_1 + next,
            "another needle",
        )]);
        next += 1;
        let page = f
            .search
            .page(&first.session, seen.len() as u32, 100)
            .unwrap();
        assert_eq!(page.total, 10_000);
        assert_eq!(page.hits.len(), 100);
        seen.extend(page.hits.iter().map(|hit| hit.message.0));
    }
    let unique: HashSet<_> = seen.iter().copied().collect();
    assert_eq!(unique.len(), 10_000);
    assert_eq!(unique, (1..=10_000).collect());
    assert!(
        f.search
            .page(&first.session, 10_000, 100)
            .unwrap()
            .hits
            .is_empty()
    );
}

#[test]
fn a_document_deleted_after_retrieval_is_skipped_and_the_total_kept() {
    let f = fixture();
    f.add(
        (1..=5)
            .map(|id| msg(id, DM_ALEX, Some(ALEX), JAN_1 + id, "shared word"))
            .collect(),
    );
    let first = f
        .search
        .retrieve(&Fixture::request("shared", Sort::Oldest, "UTC"), 2)
        .unwrap();
    assert_eq!(first.next, Some(2));
    sql(&f.db, "DELETE FROM message WHERE id IN (3, 4)");
    let page = f.search.page(&first.session, 2, 2).unwrap();
    assert_eq!(
        (page.total, page.hits.len(), page.next),
        (5, 0, Some(4)),
        "an emptied page still points on"
    );
    let last = f.search.page(&first.session, 4, 2).unwrap();
    let ids: Vec<_> = last.hits.iter().map(|hit| hit.message.0).collect();
    assert_eq!((ids, last.next), (vec![5], None));
}

#[test]
fn a_reused_document_id_is_not_mistaken_for_the_original() {
    let f = fixture();
    f.add(vec![msg(1, DM_ALEX, Some(ALEX), JAN_1, "alpha")]);
    let first = f
        .search
        .retrieve(&Fixture::request("alpha", Sort::Oldest, "UTC"), 50)
        .unwrap();
    sql(&f.db, "DELETE FROM message WHERE id = 1");
    f.add(vec![msg(2, DM_ALEX, Some(ALEX), JAN_1, "beta")]);
    let reused = f.db.read(|tx| {
        Ok::<i64, InfraError>(tx.query_row("SELECT id FROM search_document", [], |row| row.get(0))?)
    });
    assert_eq!(reused.unwrap(), 1, "SQLite reused the id");
    let page = f.search.page(&first.session, 0, 50).unwrap();
    assert_eq!((page.total, page.hits.len()), (1, 0));
}

#[test]
fn a_hit_reports_the_conversation_its_in_filter_named() {
    let f = fixture();
    f.add(vec![msg(1, DM_ALEX, Some(ALEX), JAN_1, "shared message")]);
    sql(
        &f.db,
        "INSERT INTO conversation_message VALUES (2, 1767225600000, 1)",
    );
    let conversation =
        |query: &str| f.all(&Fixture::request(query, Sort::Oldest, "UTC"))[0].conversation;
    assert_eq!(conversation("shared"), ConversationId(DM_ALEX));
    assert_eq!(conversation("shared in:weekend"), ConversationId(WEEKEND));
}

#[test]
fn an_unsent_message_has_no_documents() {
    let f = fixture();
    let mut unsent = msg(1, DM_ALEX, Some(ALEX), JAN_1, "");
    (unsent.state, unsent.body) = ("unsent", None);
    unsent
        .links
        .push((10, "https://example.com/gone", "example.com", Some("Gone")));
    unsent.attachments.push((20, "gone.png"));
    let mut later = msg(2, DM_ALEX, Some(ALEX), JAN_1 + 1, "soon unsent");
    later.links.push((
        11,
        "https://example.com/later",
        "example.com",
        Some("Later"),
    ));
    later.attachments.push((21, "later.png"));
    f.add(vec![unsent, later]);
    assert_eq!(f.count("search_document"), 3, "only message 2's documents");
    f.change(
        "UPDATE message SET state = 'unsent', body = NULL WHERE id = 2",
        vec![IndexChange::MessageText {
            message: MessageId(2),
            text: None,
        }],
    );
    for table in ["search_document", "search_text", "search_url"] {
        assert_eq!(f.count(table), 0, "{table}");
    }
}

#[test]
fn short_words_and_url_length_words_both_rank_by_relevance() {
    let f = fixture();
    let mut m = msg(1, DM_ALEX, Some(ALEX), JAN_1, "an apple");
    m.links
        .push((10, "https://example.com/pear", "example.com", None));
    f.add(vec![m]);
    assert_eq!(f.find_in("an", Sort::Relevance, "UTC"), [(TEXT, 1)]);
    assert_eq!(f.find_in("apple", Sort::Relevance, "UTC"), [(TEXT, 1)]);
    assert_eq!(f.find_in("an apple pear", Sort::Relevance, "UTC"), []);
}

#[test]
fn words_match_as_prefixes_with_whole_words_ranked_first() {
    let f = fixture();
    f.add(vec![
        msg(1, DM_ALEX, Some(ALEX), JAN_1, "check the monit dashboard"),
        msg(
            2,
            DM_ALEX,
            Some(ALEX),
            JAN_1 + 1,
            "check monitoring alerts now",
        ),
        msg(3, DM_ALEX, Some(ALEX), JAN_1 + 2, "check the monitor today"),
    ]);
    let ids = |text: &str, sort| -> Vec<i64> {
        let found = f.find_in(text, sort, "UTC");
        found.into_iter().map(|(_, id)| id).collect()
    };
    assert_eq!(ids("monit", Sort::Oldest), [1, 2, 3]);
    assert_eq!(ids("MONIT ch", Sort::Oldest), [1, 2, 3]);
    assert_eq!(
        ids("monit", Sort::Relevance)[0],
        1,
        "a whole word ranks first"
    );
    assert_eq!(ids("\"monit\"", Sort::Oldest), [1], "a phrase is exact");
    assert_eq!(
        ids("m", Sort::Oldest),
        [] as [i64; 0],
        "one character is exact"
    );
    let request = Fixture::request("monit", Sort::Oldest, "UTC");
    let snippet = &f.all(&request)[2].snippet;
    assert_eq!(
        snippet.highlights,
        [(10, 17)],
        "the whole word is highlighted"
    );
}

#[test]
fn a_link_matched_only_through_its_url_reports_the_url() {
    let f = fixture();
    let mut m = msg(1, DM_ALEX, Some(ALEX), JAN_1, "look");
    m.links.push((
        10,
        "https://github.com/acme/pull/123",
        "github.com",
        Some("GitHub build status"),
    ));
    f.add(vec![m]);
    let hit = |query: &str| {
        f.all(&Fixture::request(query, Sort::Oldest, "UTC"))
            .remove(0)
    };
    assert_eq!(hit("github pull/123").matched, MatchedField::Url);
    assert_eq!(hit("github build").matched, MatchedField::LinkTitle);
}

#[test]
fn logs_never_contain_the_query() {
    #[derive(Clone, Default)]
    struct Captured(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Captured {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let f = fixture();
    f.add(vec![msg(1, DM_ALEX, Some(ALEX), JAN_1, "zqxmarker")]);
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let run = || {
            let mut request =
                Fixture::request("zqxmarker from:zqxmarker", Sort::Relevance, "Zqx/Marker");
            request.resolved.push(Resolution {
                token: 1,
                target: FilterTarget::Me,
            });
            let _ = f.search.retrieve(&request, 50);
            let _ = f
                .search
                .retrieve(&Fixture::request("zqxmarker", Sort::Relevance, "UTC"), 50);
            let _ = f.search.parse("from:zqxmarker in:zqxmarker", &[], "UTC");
            let _ = f.search.suggest("zqxmarkr");
            let _ = f.search.save_search("zqxmarker", "zqxmarker");
            let _ = f.search.save_search("zqxmarker", "zqxmarker");
        };
        run();
        f.db.clone().close().unwrap();
        run();
    });
    let logs = String::from_utf8(captured.0.lock().unwrap().clone()).unwrap();
    assert!(
        logs.contains("filter resolution failed"),
        "the failures were logged: {logs}"
    );
    assert!(!logs.to_lowercase().contains("zqx"), "{logs}");
}

#[test]
fn rebuild_indexes_existing_messages_when_the_index_state_is_missing() {
    let f = fixture();
    let mut m = msg(1, DM_ALEX, Some(ALEX), JAN_1, "orphan words");
    m.links.push((
        10,
        "https://example.com/orphan",
        "example.com",
        Some("Orphan link"),
    ));
    m.attachments.push((20, "orphan.png"));
    f.add(vec![m]);
    sql(&f.db, "DELETE FROM search_document");
    let events = f.search.events();
    let worker = f.search.start();
    let mut finished = Vec::new();
    while finished.len() < 3 {
        let SearchEvent::RebuildProgress { kind, done, total } =
            events.recv_timeout(Duration::from_secs(30)).unwrap();
        if done == total {
            finished.push(kind);
        }
    }
    worker.stop();
    assert_eq!(finished, [TEXT, LINK, FILE]);
    assert_eq!(f.find("orphan"), [(TEXT, 1), (LINK, 1), (FILE, 1)]);
}

#[test]
fn a_failed_rebuild_batch_is_retried() {
    let f = fixture();
    f.search.start().stop();
    f.add(
        (1..=3)
            .map(|id| msg(id, DM_ALEX, Some(ALEX), JAN_1 + id, "retried words"))
            .collect(),
    );
    sql(
        &f.db,
        "UPDATE search_index_state SET version = 0 WHERE kind = 'message_text';
         CREATE TABLE fail_rebuild (x INTEGER) STRICT;
         INSERT INTO fail_rebuild VALUES (1);
         CREATE TRIGGER fail_rebuild BEFORE INSERT ON search_document WHEN EXISTS (SELECT 1 FROM fail_rebuild)
         BEGIN SELECT RAISE(ABORT, 'injected'); END;",
    );
    let events = f.search.events();
    let worker = f.search.start();
    std::thread::sleep(Duration::from_millis(300));
    assert!(events.try_recv().is_err(), "the first attempt failed");
    sql(&f.db, "DELETE FROM fail_rebuild");
    let SearchEvent::RebuildProgress { done, total, .. } =
        events.recv_timeout(Duration::from_secs(10)).unwrap();
    worker.stop();
    assert_eq!((done, total), (3, 3));
    assert_eq!(f.find("retried").len(), 3);
}

#[test]
fn each_sort_order_with_document_id_ties() {
    let f = fixture();
    let mut with_file = msg(1, DM_ALEX, Some(ALEX), JAN_1, "report attached");
    with_file.attachments.push((20, "report.pdf"));
    f.add(vec![
        with_file,
        msg(2, DM_ALEX, Some(ALEX), JAN_1 + HOUR, "the report is late"),
        msg(3, DM_ALEX, Some(ALEX), JAN_1 + 2 * HOUR, "lunch"),
    ]);
    assert_eq!(
        f.find_in("report", Sort::Oldest, "UTC"),
        [(TEXT, 1), (FILE, 1), (TEXT, 2)]
    );
    assert_eq!(
        f.find_in("report", Sort::Newest, "UTC"),
        [(TEXT, 2), (TEXT, 1), (FILE, 1)]
    );
    let ranked = f.find_in("report", Sort::Relevance, "UTC");
    assert_eq!(
        ranked.last(),
        Some(&(FILE, 1)),
        "an attachment name ranks below bodies: {ranked:?}"
    );
    assert_eq!(
        f.find_in("has:attachment", Sort::Relevance, "UTC"),
        [(TEXT, 1), (FILE, 1)],
        "without words, newest first"
    );
}

#[test]
fn relevance_prefers_a_body_over_link_metadata_and_recent_over_old() {
    let f = fixture();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let mut linked = msg(1, DM_ALEX, Some(ALEX), now, "see this");
    linked.links.push((
        10,
        "https://example.com/a",
        "example.com",
        Some("Quarterly roadmap"),
    ));
    f.add(vec![
        linked,
        msg(
            2,
            DM_ALEX,
            Some(ALEX),
            now - 3 * 365 * 24 * HOUR,
            "the roadmap",
        ),
        msg(3, DM_ALEX, Some(ALEX), now - HOUR, "the roadmap"),
    ]);
    assert_eq!(
        f.find_in("roadmap", Sort::Relevance, "UTC"),
        [(TEXT, 3), (TEXT, 2), (LINK, 1)]
    );
}

#[test]
fn filters_narrow_by_person_conversation_date_and_link() {
    let f = fixture();
    let mut linked = msg(1, WEEKEND, Some(SAM), JAN_1 + 6 * HOUR, "trip notes");
    linked.links.push((
        10,
        "https://www.github.com/acme/trip",
        "github.com",
        Some("Trip repo"),
    ));
    let mut filed = msg(2, WEEKEND, None, JAN_1 + 9 * HOUR, "trip photos");
    filed.attachments.push((20, "beach.jpg"));
    f.add(vec![
        linked,
        filed,
        msg(3, DM_ALEX, Some(ALEX), JAN_1 - 24 * HOUR, "trip idea"),
        msg(
            4,
            DM_ALEX,
            Some(ALEX_EMAIL),
            JAN_1 + 24 * HOUR,
            "trip budget",
        ),
    ]);
    let texts = |query: &str, zone: &str| -> Vec<i64> {
        f.find_in(query, Sort::Oldest, zone)
            .into_iter()
            .filter(|(kind, _)| *kind == TEXT)
            .map(|(_, id)| id)
            .collect()
    };
    assert_eq!(texts("trip from:sam", "UTC"), [1]);
    assert_eq!(texts("trip from:me", "UTC"), [2]);
    assert_eq!(texts("trip from:alex@", "UTC"), [4]);
    assert_eq!(texts("trip in:weekend", "UTC"), [1, 2]);
    assert_eq!(texts("trip in:\"alex kim\"", "UTC"), [3, 4]);
    assert_eq!(texts("trip after:2026-01-01", "UTC"), [1, 2, 4]);
    assert_eq!(
        texts("trip after:2026-01-01", "America/Los_Angeles"),
        [2, 4],
        "06:00Z is still Dec 31 in LA"
    );
    assert_eq!(
        texts("trip before:2026-01-01", "America/Los_Angeles"),
        [3, 1]
    );
    assert_eq!(
        texts("trip after:2026-01-01 before:2026-01-02", "Asia/Tokyo"),
        [1, 2],
        "Jan 1 in Tokyo is 15:00Z Dec 31 to 15:00Z Jan 1"
    );
    assert_eq!(texts("trip has:link", "UTC"), [1]);
    assert_eq!(texts("trip has:attachment", "UTC"), [2]);
    assert_eq!(texts("domain:github.com", "UTC"), [1]);
    assert_eq!(texts("domain:www.github.com trip", "UTC"), [1]);
    assert_eq!(texts("domain:gitlab.com", "UTC"), Vec::<i64>::new());
    assert_eq!(
        f.find("from:sam has:link"),
        [(TEXT, 1), (LINK, 1)],
        "filters alone list every document"
    );

    let ambiguous = f
        .search
        .retrieve(&Fixture::request("trip from:alex", Sort::Oldest, "UTC"), 50);
    let Err(SearchError::InvalidQuery(problems)) = ambiguous else {
        panic!("ambiguous")
    };
    assert!(matches!(
        problems[..],
        [ParseProblem::Ambiguous { token: 1, .. }]
    ));
    let mut request = Fixture::request("trip from:alex", Sort::Oldest, "UTC");
    request.resolved.push(Resolution {
        token: 1,
        target: FilterTarget::Participant(ParticipantId(ALEX)),
    });
    let hits = f.search.retrieve(&request, 50).unwrap().hits;
    assert_eq!(
        hits.iter().map(|hit| hit.message.0).collect::<Vec<_>>(),
        [3]
    );
}

#[test]
fn parse_resolves_names_from_message_store_tables() {
    let f = fixture();
    let parsed = f.search.parse("from:SAM in:weekend in:old", &[], "UTC");
    let labels: Vec<_> = parsed
        .chips
        .iter()
        .map(|chip| chip.label.as_str())
        .collect();
    assert_eq!(labels, ["From Sam Lee", "In Weekend Plans"]);
    assert_eq!(
        parsed.problems,
        [ParseProblem::NoMatch { token: 2 }],
        "a group is titled by its newest name"
    );
    let parsed = f.search.parse("from:alex", &[], "UTC");
    let [ParseProblem::Ambiguous { candidates, .. }] = &parsed.problems[..] else {
        panic!("ambiguous")
    };
    assert_eq!(candidates.len(), 2);
    let invalid = f
        .search
        .retrieve(&Fixture::request("x has:", Sort::Oldest, "UTC"), 50);
    assert!(
        matches!(invalid, Err(SearchError::InvalidQuery(problems)) if problems == [ParseProblem::Incomplete { start: 2, end: 6 }])
    );
}

#[test]
fn conversations_match_their_title_or_members_by_substring() {
    let f = fixture();
    sql(&f.db, "UPDATE conversation SET last_message_at = id");
    let ids = |text: &str| -> Vec<i64> {
        f.search
            .conversations(text)
            .unwrap()
            .iter()
            .map(|hit| hit.conversation.0)
            .collect()
    };
    assert_eq!(
        ids("KIM"),
        [WEEKEND, DM_ALEX],
        "title or member, newest first"
    );
    assert_eq!(ids("eken"), [WEEKEND], "inside a word");
    assert_eq!(ids("sam \"end pl\""), [WEEKEND], "every word and phrase");
    assert_eq!(
        ids("old"),
        Vec::<i64>::new(),
        "a group is titled by its newest name"
    );
    assert_eq!(
        ids("kim from:sam"),
        Vec::<i64>::new(),
        "filters search messages only"
    );
    let hit = &f.search.conversations("weekend").unwrap()[0];
    assert_eq!(
        (hit.title.as_str(), hit.members.as_str()),
        ("Weekend Plans", "Alex Kim, Sam Lee")
    );
}

#[test]
fn hits_carry_provenance_and_snippets_from_the_original_text() {
    let f = fixture();
    let mut m = msg(
        1,
        WEEKEND,
        Some(SAM),
        JAN_1,
        "🎉 Ｍｅｅｔｉｎｇ moved to Café Lumière",
    );
    m.links.push((
        10,
        "https://GitHub.com/acme/pull/123",
        "github.com",
        Some("Fix the build"),
    ));
    m.attachments.push((20, "Résumé.PDF"));
    f.add(vec![m, msg(2, WEEKEND, None, JAN_1 + 1, "on my way")]);
    let hit = |query: &str| {
        f.all(&Fixture::request(query, Sort::Oldest, "UTC"))
            .remove(0)
    };
    let utf16 = |text: &str, needle: &str| {
        let start = text[..text.find(needle).unwrap()].encode_utf16().count() as u16;
        (start, start + needle.encode_utf16().count() as u16)
    };

    let body = hit("meeting cafe");
    let text = "🎉 Ｍｅｅｔｉｎｇ moved to Café Lumière";
    assert_eq!(body.snippet.text, text);
    assert_eq!(
        body.snippet.highlights,
        [utf16(text, "Ｍｅｅｔｉｎｇ"), utf16(text, "Café")]
    );
    assert_eq!(
        (
            body.matched,
            body.conversation,
            body.conversation_title.as_str()
        ),
        (MatchedField::Body, ConversationId(WEEKEND), "Weekend Plans")
    );
    assert_eq!(
        (body.sender.as_deref(), body.from_me, body.sent_at, body.url),
        (Some("Sam Lee"), false, JAN_1, None)
    );

    let title = hit("build");
    assert_eq!(
        (title.kind, title.matched, title.snippet.text.as_str()),
        (LINK, MatchedField::LinkTitle, "Fix the build")
    );
    assert_eq!(
        title.url.as_deref(),
        Some("https://GitHub.com/acme/pull/123")
    );

    let url = hit("pull/123");
    assert_eq!((url.kind, url.matched), (LINK, MatchedField::Url));
    assert_eq!(
        url.snippet.highlights,
        [utf16("https://GitHub.com/acme/pull/123", "pull/123")]
    );

    let file = hit("resume");
    assert_eq!(
        (
            file.matched,
            file.snippet.text.as_str(),
            &file.snippet.highlights[..]
        ),
        (MatchedField::AttachmentName, "Résumé.PDF", &[(0, 6)][..])
    );

    let mine = hit("way");
    assert_eq!((mine.sender, mine.from_me), (None, true));
}

#[test]
fn short_url_fragments_match_nothing() {
    let f = fixture();
    let mut m = msg(1, DM_ALEX, Some(ALEX), JAN_1, "look");
    m.links
        .push((10, "https://example.com/xq/pull/77", "example.com", None));
    f.add(vec![m]);
    assert_eq!(f.find("xq"), []);
    assert_eq!(f.find("77"), []);
    assert_eq!(f.find("/xq"), [(LINK, 1)]);
    assert_eq!(f.find("ull/7"), [(LINK, 1)]);
}

#[test]
fn fts_syntax_in_queries_is_literal() {
    let f = fixture();
    f.add(vec![
        msg(1, DM_ALEX, Some(ALEX), JAN_1, "alpha beta"),
        msg(2, DM_ALEX, Some(ALEX), JAN_1 + 1, "alpha or beta"),
        msg(3, DM_ALEX, Some(ALEX), JAN_1 + 2, "near alpha beta"),
        msg(4, DM_ALEX, Some(ALEX), JAN_1 + 3, "meet at 10:30 tokens"),
        msg(5, DM_ALEX, Some(ALEX), JAN_1 + 4, "gamma"),
    ]);
    let ids = |query: &str| {
        f.find(query)
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ids("alpha OR gamma"),
        Vec::<i64>::new(),
        "OR is a word, not an operator"
    );
    assert_eq!(ids("alpha OR beta"), [2]);
    assert_eq!(ids("NEAR(alpha beta)"), [3]);
    assert_eq!(
        ids("alpha -beta"),
        [1, 2, 3],
        "a leading minus does not exclude"
    );
    assert_eq!(ids("beta*"), [1, 2, 3]);
    assert_eq!(
        ids("al*pha"),
        Vec::<i64>::new(),
        "an inner star is not a wildcard"
    );
    assert_eq!(ids("* alpha"), [1, 2, 3]);
    assert_eq!(ids("10:30"), [4]);
    assert_eq!(ids("\"tokens: x\" OR"), Vec::<i64>::new());
    assert_eq!(ids("tokens"), [4]);
    assert_eq!(ids("alpha\"beta\""), [1, 2, 3]);
    assert_eq!(ids("^alpha {tokens}"), Vec::<i64>::new());
    assert_eq!(ids("'; DROP TABLE message; --"), Vec::<i64>::new());
    assert_eq!(f.count("message"), 5);
    let column = f
        .search
        .retrieve(&Fixture::request("tokens:alpha", Sort::Oldest, "UTC"), 50);
    assert!(
        matches!(column, Err(SearchError::InvalidQuery(problems)) if matches!(problems[..], [ParseProblem::Invalid { reason: InvalidReason::UnknownFilter, .. }]))
    );
}

#[test]
fn suggestions_come_from_the_vocabulary_by_frequency() {
    let f = fixture();
    let mut messages: Vec<Msg> = (1..=3)
        .map(|id| msg(id, DM_ALEX, Some(ALEX), JAN_1 + id, "meeting"))
        .collect();
    messages.push(msg(4, DM_ALEX, Some(ALEX), JAN_1 + 4, "melting ice"));
    messages.push(msg(5, DM_ALEX, Some(ALEX), JAN_1 + 5, "meetings matter"));
    messages.push(msg(6, DM_ALEX, Some(ALEX), JAN_1 + 6, "Άλφα café"));
    f.add(messages);
    let replacements = |text: &str| -> Vec<(String, String)> {
        f.search
            .suggest(text)
            .into_iter()
            .map(|s| (s.term, s.replacement))
            .collect()
    };
    let pair = |term: &str, replacement: &str| (term.to_owned(), replacement.to_owned());
    assert_eq!(
        replacements("Meetnig ice"),
        [
            pair("Meetnig", "meeting"),
            pair("Meetnig", "meetings"),
            pair("Meetnig", "melting")
        ]
    );
    assert_eq!(
        replacements("xeeting"),
        [
            pair("xeeting", "meeting"),
            pair("xeeting", "meetings"),
            pair("xeeting", "melting")
        ],
        "a first-letter typo is still found"
    );
    assert_eq!(
        replacements("meeting \"meetnig\" meetnig* from:meetnig"),
        []
    );
    assert_eq!(
        replacements("meet melt"),
        [],
        "a word that starts an indexed term already matches"
    );
    assert_eq!(replacements("zzzzzz"), []);
    assert_eq!(
        replacements("άλφα CAFÉ"),
        [],
        "the vocabulary keeps Greek accents and drops Latin ones"
    );
    assert_eq!(replacements("αλφα"), [pair("αλφα", "άλφα")]);
}

#[test]
fn saved_searches_reject_duplicate_names_and_unknown_ids() {
    let f = fixture();
    let saved = f.search.save_search("Links", "from:alex has:link").unwrap();
    assert_eq!(
        (saved.name.as_str(), saved.text.as_str()),
        ("Links", "from:alex has:link")
    );
    assert!(matches!(
        f.search.save_search("Links", "other"),
        Err(SearchError::NameTaken)
    ));
    let other = f.search.save_search("Alpha", "alpha").unwrap();
    let names: Vec<_> = f
        .search
        .saved_searches()
        .unwrap()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert_eq!(names, ["Alpha", "Links"]);
    f.search.delete_saved_search(other.id).unwrap();
    assert!(matches!(
        f.search.delete_saved_search(other.id),
        Err(SearchError::NotFound)
    ));
    assert_eq!(f.search.saved_searches().unwrap(), [saved]);
}

#[test]
fn a_ninth_session_evicts_the_least_recently_used() {
    let f = fixture();
    f.add(vec![msg(1, DM_ALEX, Some(ALEX), JAN_1, "hello")]);
    let request = Fixture::request("hello", Sort::Oldest, "UTC");
    let sessions: Vec<_> = (0..9)
        .map(|_| f.search.retrieve(&request, 50).unwrap().session)
        .collect();
    assert!(matches!(
        f.search.page(&sessions[0], 0, 50),
        Err(SearchError::SessionExpired)
    ));
    for session in &sessions[1..] {
        assert_eq!(f.search.page(session, 0, 50).unwrap().hits.len(), 1);
    }
}

#[test]
fn rebuild_records_missing_kinds_as_complete() {
    let f = fixture();
    f.search.start().stop();
    let state: Vec<(String, i64, bool)> = f
        .db
        .read(|tx| {
            let mut statement = tx.prepare("SELECT kind, version, completed_at IS NOT NULL FROM search_index_state ORDER BY kind")?;
            Ok::<_, InfraError>(statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
    let complete = |kind: &str| (kind.to_owned(), 1, true);
    assert_eq!(
        state,
        [
            complete("attachment_name"),
            complete("link"),
            complete("message_text")
        ]
    );
}

#[test]
fn rebuild_reindexes_a_stale_kind_in_batches_of_1000() {
    let f = fixture();
    f.search.start().stop();
    let mut messages: Vec<Msg> = (1..=2500)
        .map(|id| msg(id, DM_ALEX, Some(ALEX), JAN_1 + id, "common words"))
        .collect();
    messages[0].body = Some("Ｒｅｂｕｉｌｔ text");
    (messages[1].state, messages[1].body) = ("unsent", None);
    f.add(messages);
    // An index written by an older normalization: stale text, and a document that should not exist.
    f.change(
        "UPDATE search_index_state SET version = 0 WHERE kind = 'message_text';
         DELETE FROM search_text WHERE rowid = (SELECT id FROM search_document WHERE message_id = 1);
         INSERT INTO search_text (rowid, tokens) SELECT id, 'stale' FROM search_document WHERE message_id = 1;
         INSERT INTO search_document (kind, message_id) VALUES ('message_text', 2);
         INSERT INTO search_text (rowid, tokens) SELECT id, 'ghost' FROM search_document WHERE message_id = 2;",
        Vec::new(),
    );
    let events = f.search.events();
    let worker = f.search.start();
    let mut progress = Vec::new();
    while progress.last().is_none_or(|&(done, total)| done < total) {
        let SearchEvent::RebuildProgress { kind, done, total } =
            events.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(kind, TEXT);
        progress.push((done, total));
    }
    worker.stop();
    assert_eq!(progress, [(1000, 2500), (2000, 2500), (2500, 2500)]);
    assert_eq!(f.find("stale"), []);
    assert_eq!(f.find("ghost"), []);
    assert_eq!(f.find("rebuilt"), [(TEXT, 1)]);
    let state = f
        .db
        .read(|tx| {
            Ok::<(i64, bool), InfraError>(tx.query_row(
                "SELECT version, completed_at IS NOT NULL FROM search_index_state WHERE kind = 'message_text'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(state, (1, true));
}

/// `cargo test -p sm-search --release -- --ignored --nocapture first_page_latency`
#[test]
#[ignore = "benchmark: builds a 100k-message index"]
fn first_page_latency_at_100k_messages() {
    const WORDS: [&str; 16] = [
        "meeting", "dinner", "tomorrow", "project", "github", "photo", "weekend", "flight",
        "invoice", "birthday", "coffee", "review", "deploy", "family", "train", "concert",
    ];
    let f = fixture();
    for chunk in 0..10 {
        f.add(
            (0..10_000)
                .map(|n| {
                    let id = chunk * 10_000 + n + 1;
                    let pick = |salt: i64| WORDS[((id * salt) % WORDS.len() as i64) as usize];
                    let body: &'static str =
                        format!("{} {} see you {} {id}", pick(7), pick(13), pick(31)).leak();
                    let mut m = msg(
                        id,
                        if id % 3 == 0 { WEEKEND } else { DM_ALEX },
                        (id % 5 != 0).then_some(ALEX),
                        JAN_1 + id * 60_000,
                        body,
                    );
                    if id % 20 == 0 {
                        m.links.push((
                            id,
                            "https://github.com/acme/project/pull/1",
                            "github.com",
                            Some("Project review"),
                        ));
                    }
                    m
                })
                .collect(),
        );
    }
    let queries = [
        "meeting",
        "dinner tomorrow",
        "\"see you\"",
        "proj*",
        "from:me coffee",
        "in:weekend photo",
        "has:link review",
        "domain:github.com",
        "pull/1",
        "after:2026-01-15 flight",
    ];
    let mut timings = Vec::new();
    for _ in 0..5 {
        for query in queries {
            let started = Instant::now();
            f.search
                .retrieve(&Fixture::request(query, Sort::Relevance, "UTC"), 50)
                .unwrap();
            timings.push(started.elapsed());
        }
    }
    timings.sort();
    let p95 = timings[timings.len() * 95 / 100];
    println!(
        "first page p50 {:?}, p95 {p95:?}",
        timings[timings.len() / 2]
    );
    assert!(p95 < Duration::from_millis(100), "p95 {p95:?}");
}
