//! Thumbnails over a message-store imported from a synthetic `chat.db`, rendered by a fake, so no
//! test depends on QuickLook output.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use rusqlite::params;
use sm_contacts::{Contacts, fake::FakeContacts};
use sm_ids::AttachmentId;
use sm_imessage_db::fixture::{self, guid};
use sm_infra::{Db, InfraError, Paths};
use sm_message_store::{
    AUDIO_MESSAGE_UTI, HistoryProgress, MessageStore, SidebarFilter, StoreError,
};
use sm_search::Search;
use sm_source::Source;
use tempfile::TempDir;

use crate::{
    Conversations, ConversationsError, ConversationsEvent, ThumbSize, Thumbnail,
    service::{self, CAP, Render, Renderer},
};

/// Renders any `.jpg` as a sparse file of `bytes`, fails every `.fail` as if it timed out, and
/// refuses every other type.
#[derive(Clone)]
struct Fake {
    bytes: u64,
    calls: Arc<AtomicUsize>,
}

impl Renderer for Fake {
    fn render(&self, source: &Path, _: u32, destination: &Path) -> Render {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match source.extension().and_then(|ext| ext.to_str()) {
            Some("jpg") => {
                let file = File::create(destination).unwrap();
                file.set_len(self.bytes).unwrap();
                Render::Rendered
            }
            Some("fail") => Render::Failed,
            _ => Render::Unsupported,
        }
    }
}

struct Harness {
    _home: TempDir,
    /// Holds `chat.db` and `Attachments/`, standing in for `~/Library/Messages`.
    messages: TempDir,
    paths: Paths,
    db: Db,
    store: MessageStore,
    fake: Fake,
    conversations: Conversations,
}

impl Harness {
    /// Message 1 with one attachment per `(file name, file exists, downloaded)`, imported; a
    /// `.caf` is a recording Messages made.
    fn new(attachments: &[(&str, bool, bool)], bytes: u64) -> Harness {
        let messages = tempfile::tempdir().unwrap();
        let files = messages.path().join("Attachments");
        fs::create_dir(&files).unwrap();
        let chat = fixture::create(&messages.path().join("chat.db"));
        fixture::message(&chat, 1, &guid(1));
        for (rowid, (name, exists, downloaded)) in (1..).zip(attachments) {
            let file = files.join(name);
            if *exists {
                fs::write(&file, b"original").unwrap();
            }
            chat.execute(
                "INSERT INTO attachment (ROWID, guid, filename, transfer_name, transfer_state, uti)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    rowid,
                    format!("at_{rowid}"),
                    file.to_str(),
                    name,
                    if *downloaded { 5 } else { 0 },
                    name.ends_with(".caf").then_some(AUDIO_MESSAGE_UTI)
                ],
            )
            .unwrap();
            chat.execute(
                "INSERT INTO message_attachment_join VALUES (1, ?1)",
                [rowid],
            )
            .unwrap();
        }
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        let db = Db::open(&paths).unwrap();
        let store = MessageStore::new(
            db.clone(),
            Source::open(messages.path().join("chat.db")),
            Search::new(db.clone()),
            Contacts::new(FakeContacts::default()),
        );
        let import = store.start();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !matches!(
            store.coverage().map(|c| c.history),
            Ok(HistoryProgress::Complete { .. })
        ) {
            assert!(Instant::now() < deadline, "import timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
        import.stop();
        let fake = Fake {
            bytes,
            calls: Arc::default(),
        };
        let conversations =
            Conversations::with_renderer(db.clone(), &paths, store.clone(), fake.clone());
        Harness {
            _home: home,
            messages,
            paths,
            db,
            store,
            fake,
            conversations,
        }
    }

    /// The attachments of message 1, in `chat.db` order.
    fn attachments(&self) -> Vec<AttachmentId> {
        let id = self
            .store
            .conversations(None, 1, SidebarFilter::All)
            .unwrap()
            .items[0]
            .id;
        let page = self.store.timeline(id, None, 1).unwrap();
        let mut attachments = page.messages[0].attachments.clone();
        attachments.sort_by_key(|attachment| attachment.id.0);
        attachments
            .into_iter()
            .map(|attachment| attachment.id)
            .collect()
    }

    /// A relaunch: a new `Conversations` over the same databases.
    fn relaunch(&self) -> Conversations {
        Conversations::with_renderer(
            self.db.clone(),
            &self.paths,
            self.store.clone(),
            self.fake.clone(),
        )
    }

    fn calls(&self) -> usize {
        self.fake.calls.load(Ordering::SeqCst)
    }

    /// `(attachment_guid, size, last_used_at)` of every row.
    fn rows(&self) -> Vec<(String, String, i64)> {
        self.db
            .read(|tx| {
                let mut statement = tx.prepare(
                    "SELECT attachment_guid, size, last_used_at FROM thumbnail ORDER BY attachment_guid, size",
                )?;
                let rows = statement
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                    .collect::<rusqlite::Result<_>>()?;
                Ok::<_, InfraError>(rows)
            })
            .unwrap()
    }

    fn thumbnail_files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&self.paths.thumbnails)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Every file under the stand-in `~/Library/Messages`, with its length and modification time.
    fn messages_snapshot(&self) -> BTreeMap<PathBuf, (u64, SystemTime)> {
        let files = self.messages.path().join("Attachments");
        fs::read_dir(files)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let metadata = entry.metadata().unwrap();
                (entry.path(), (metadata.len(), metadata.modified().unwrap()))
            })
            .collect()
    }
}

fn ready(thumbnail: Thumbnail) -> PathBuf {
    match thumbnail {
        Thumbnail::Ready { path } => path,
        other => panic!("not ready: {other:?}"),
    }
}

#[test]
fn a_thumbnail_is_pending_then_ready_then_cached_and_never_touches_the_original() {
    let h = Harness::new(&[("Holiday in Lisbon.jpg", true, true)], 1000);
    let [photo] = h.attachments()[..] else {
        panic!()
    };
    let before = h.messages_snapshot();
    let events = h.conversations.events();
    let worker = h.conversations.start();

    assert_eq!(
        h.conversations.thumbnail(photo, ThumbSize::Small).unwrap(),
        Thumbnail::Pending
    );
    assert_eq!(
        events.recv_timeout(Duration::from_secs(20)).unwrap(),
        ConversationsEvent::ThumbnailReady {
            attachment: photo,
            size: ThumbSize::Small
        }
    );
    let path = ready(h.conversations.thumbnail(photo, ThumbSize::Small).unwrap());
    assert_eq!(path.parent(), Some(h.paths.thumbnails.as_path()));
    assert_eq!(fs::metadata(&path).unwrap().len(), 1000);
    assert_eq!(
        ready(h.conversations.thumbnail(photo, ThumbSize::Small).unwrap()),
        path
    );
    assert_eq!(h.calls(), 1, "a cached thumbnail is not rendered again");
    assert_eq!(h.rows().len(), 1);

    // The file name is the hash of GUID and size; nothing names or copies the original.
    assert_eq!(
        h.thumbnail_files(),
        [service::file_name("at_1", ThumbSize::Small)]
    );
    let name = h.thumbnail_files().remove(0);
    assert!(name.len() == 64 + 4 && !name.contains("Lisbon") && !name.contains("at_1"));
    assert_eq!(
        h.conversations.attachment_path(photo).unwrap(),
        h.messages.path().join("Attachments/Holiday in Lisbon.jpg")
    );
    worker.stop();
    assert_eq!(h.messages_snapshot(), before, "the original is unchanged");
}

#[test]
fn an_unsupported_type_stays_unavailable_until_restart() {
    let h = Harness::new(&[("voice.caf", true, true)], 1000);
    let [audio] = h.attachments()[..] else {
        panic!()
    };
    let c = &h.conversations;
    assert_eq!(
        c.thumbnail(audio, ThumbSize::Large).unwrap(),
        Thumbnail::Pending
    );
    assert!(service::render_next(&c.0, 1));
    assert!(!service::render_next(&c.0, 1), "the queue is empty");
    assert_eq!(
        c.thumbnail(audio, ThumbSize::Large).unwrap(),
        Thumbnail::Unavailable
    );
    assert_eq!(
        c.thumbnail(audio, ThumbSize::Large).unwrap(),
        Thumbnail::Unavailable
    );
    assert_eq!(h.calls(), 1, "remembered, not retried");
    assert!(h.thumbnail_files().is_empty(), "the staged file is removed");
    assert_eq!(
        h.relaunch().thumbnail(audio, ThumbSize::Large).unwrap(),
        Thumbnail::Pending,
        "forgotten at restart"
    );
}

#[test]
fn a_failed_render_is_retried_on_later_requests_a_bounded_number_of_times() {
    let h = Harness::new(&[("busy.fail", true, true)], 1000);
    let [busy] = h.attachments()[..] else {
        panic!()
    };
    let c = &h.conversations;
    for attempt in 1..=3 {
        assert_eq!(
            c.thumbnail(busy, ThumbSize::Small).unwrap(),
            Thumbnail::Pending,
            "attempt {attempt}"
        );
        assert!(service::render_next(&c.0, 1));
    }
    assert_eq!(
        c.thumbnail(busy, ThumbSize::Small).unwrap(),
        Thumbnail::Unavailable
    );
    assert_eq!(h.calls(), 3);
}

#[test]
fn missing_and_undownloaded_attachments_are_unavailable() {
    let h = Harness::new(
        &[("gone.jpg", false, true), ("cloud.jpg", false, false)],
        1000,
    );
    let [missing, cloud] = h.attachments()[..] else {
        panic!()
    };
    for attachment in [missing, cloud] {
        assert_eq!(
            h.conversations
                .thumbnail(attachment, ThumbSize::Small)
                .unwrap(),
            Thumbnail::Unavailable
        );
        assert!(matches!(
            h.conversations.attachment_path(attachment),
            Err(ConversationsError::AttachmentUnavailable)
        ));
    }
    assert!(
        !service::render_next(&h.conversations.0, 1),
        "nothing queued"
    );
    assert!(matches!(
        h.conversations
            .thumbnail(AttachmentId(999), ThumbSize::Small),
        Err(ConversationsError::Store(StoreError::NotFound))
    ));
}

#[test]
fn opening_rechecks_availability() {
    let h = Harness::new(&[("photo.jpg", true, true)], 1000);
    let [photo] = h.attachments()[..] else {
        panic!()
    };
    fs::remove_file(h.messages.path().join("Attachments/photo.jpg")).unwrap();
    assert!(matches!(
        h.conversations.attachment_path(photo),
        Err(ConversationsError::AttachmentUnavailable)
    ));
    assert_eq!(
        h.conversations.thumbnail(photo, ThumbSize::Small).unwrap(),
        Thumbnail::Unavailable,
        "the refreshed availability is stored"
    );
}

#[test]
fn only_an_audio_message_under_the_cap_is_read() {
    let h = Harness::new(
        &[("Audio Message.caf", true, true), ("photo.jpg", true, true)],
        1000,
    );
    let [audio, photo] = h.attachments()[..] else {
        panic!()
    };
    assert_eq!(h.conversations.audio_message(audio).unwrap(), b"original");
    let recording = h.messages.path().join("Attachments/Audio Message.caf");
    (File::options().write(true).open(recording).unwrap())
        .set_len(8_000_001)
        .unwrap();
    for attachment in [audio, photo] {
        assert!(matches!(
            h.conversations.audio_message(attachment),
            Err(ConversationsError::AttachmentUnavailable)
        ));
    }
}

#[test]
fn eviction_keeps_the_cache_under_the_cap_least_recently_used_first() {
    // Sparse 200 MB files: three exceed the 500 MB cap.
    let bytes: i64 = 200_000_000;
    let h = Harness::new(
        &[
            ("a.jpg", true, true),
            ("b.jpg", true, true),
            ("c.jpg", true, true),
        ],
        bytes as u64,
    );
    let [a, b, c] = h.attachments()[..] else {
        panic!()
    };
    let conversations = &h.conversations;
    for (attachment, now) in [(a, 1), (b, 2)] {
        conversations
            .thumbnail(attachment, ThumbSize::Large)
            .unwrap();
        assert!(service::render_next(&conversations.0, now));
    }
    // `a` is used again, so `b` is now the least recently used, though the use is not yet flushed.
    ready(conversations.thumbnail(a, ThumbSize::Large).unwrap());
    conversations.thumbnail(c, ThumbSize::Large).unwrap();
    assert!(service::render_next(&conversations.0, 3));

    let guids: Vec<String> = h.rows().into_iter().map(|(guid, ..)| guid).collect();
    assert_eq!(guids, ["at_1", "at_3"]);
    assert!(2 * bytes <= CAP);
    let mut expected = vec![
        service::file_name("at_1", ThumbSize::Large),
        service::file_name("at_3", ThumbSize::Large),
    ];
    expected.sort();
    assert_eq!(h.thumbnail_files(), expected, "the evicted file is deleted");
    assert_eq!(
        conversations.thumbnail(b, ThumbSize::Large).unwrap(),
        Thumbnail::Pending,
        "an evicted thumbnail renders again"
    );
}

#[test]
fn last_use_is_buffered_then_flushed() {
    let h = Harness::new(&[("photo.jpg", true, true)], 1000);
    let [photo] = h.attachments()[..] else {
        panic!()
    };
    let conversations = &h.conversations;
    conversations.thumbnail(photo, ThumbSize::Small).unwrap();
    assert!(service::render_next(&conversations.0, 1));
    let used_from = service::now_ms();
    ready(conversations.thumbnail(photo, ThumbSize::Small).unwrap());
    assert_eq!(h.rows()[0].2, 1, "buffered until the flush");
    service::flush(&conversations.0);
    assert!(h.rows()[0].2 >= used_from);

    // The worker flushes what is still buffered when it stops.
    let worker = conversations.start();
    ready(conversations.thumbnail(photo, ThumbSize::Small).unwrap());
    h.db.write(|tx| {
        tx.execute("UPDATE thumbnail SET last_used_at = 1", [])
            .map_err(InfraError::from)
    })
    .unwrap();
    worker.stop();
    assert!(h.rows()[0].2 >= used_from);
}

/// QuickLook itself, on this Mac. Run with `cargo test -p sm-conversations -- --ignored`.
#[test]
#[ignore = "renders with the system QuickLook service"]
fn quicklook_renders_a_png_and_refuses_an_unknown_type() {
    use crate::quicklook::QuickLook;
    let dir = tempfile::tempdir().unwrap();
    let svg = dir.path().join("square.svg");
    fs::write(
        &svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="200"><rect width="400" height="200" fill="red"/></svg>"#,
    )
    .unwrap();
    let out = dir.path().join("out.png");
    assert_eq!(QuickLook.render(&svg, 128, &out), Render::Rendered);
    let png = fs::read(&out).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    assert_eq!(
        (side(16), side(20)),
        (128, 64),
        "IHDR: the longest side is 128 px"
    );
    let unknown = dir.path().join("data.unknown-type");
    fs::write(&unknown, [0u8; 64]).unwrap();
    assert_eq!(
        QuickLook.render(&unknown, 128, &dir.path().join("none.png")),
        Render::Unsupported
    );
}
