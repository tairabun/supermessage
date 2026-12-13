//! Synthetic `chat.db` files for tests, never Apple's: macOS 15's schema for every table and column
//! Supermessage or the decoder reads, with Apple's types and defaults.

use std::path::Path;

use rusqlite::{Connection, params};

pub const SCHEMA: &str = "
CREATE TABLE handle (
    ROWID INTEGER PRIMARY KEY AUTOINCREMENT UNIQUE, id TEXT NOT NULL, country TEXT,
    service TEXT NOT NULL, uncanonicalized_id TEXT, person_centric_id TEXT, UNIQUE (id, service));
CREATE TABLE chat (
    ROWID INTEGER PRIMARY KEY AUTOINCREMENT, guid TEXT UNIQUE NOT NULL, style INTEGER,
    state INTEGER, account_id TEXT, properties BLOB, chat_identifier TEXT, service_name TEXT,
    room_name TEXT, display_name TEXT, group_id TEXT, is_filtered INTEGER DEFAULT 0);
CREATE TABLE message (
    ROWID INTEGER PRIMARY KEY AUTOINCREMENT, guid TEXT UNIQUE NOT NULL, text TEXT,
    handle_id INTEGER DEFAULT 0, subject TEXT, attributedBody BLOB, service TEXT,
    date INTEGER, date_read INTEGER, date_delivered INTEGER, is_from_me INTEGER DEFAULT 0,
    is_read INTEGER DEFAULT 0, item_type INTEGER DEFAULT 0, other_handle INTEGER DEFAULT 0,
    group_title TEXT, group_action_type INTEGER DEFAULT 0, share_status INTEGER DEFAULT 0,
    share_direction INTEGER DEFAULT 0, associated_message_guid TEXT DEFAULT NULL,
    associated_message_type INTEGER DEFAULT 0, balloon_bundle_id TEXT DEFAULT NULL,
    payload_data BLOB, expressive_send_style_id TEXT DEFAULT NULL,
    message_summary_info BLOB DEFAULT NULL, destination_caller_id TEXT DEFAULT NULL,
    thread_originator_guid TEXT DEFAULT NULL, thread_originator_part TEXT DEFAULT NULL,
    date_retracted INTEGER DEFAULT 0, date_edited INTEGER DEFAULT 0,
    associated_message_emoji TEXT DEFAULT NULL, is_finished INTEGER DEFAULT 0,
    is_system_message INTEGER DEFAULT 0);
CREATE TABLE attachment (
    ROWID INTEGER PRIMARY KEY AUTOINCREMENT, guid TEXT UNIQUE NOT NULL,
    created_date INTEGER DEFAULT 0, filename TEXT, uti TEXT, mime_type TEXT,
    transfer_state INTEGER DEFAULT 0, is_outgoing INTEGER DEFAULT 0, transfer_name TEXT,
    total_bytes INTEGER DEFAULT 0, is_sticker INTEGER DEFAULT 0, hide_attachment INTEGER DEFAULT 0,
    emoji_image_short_description TEXT);
CREATE TABLE chat_handle_join (
    chat_id INTEGER REFERENCES chat (ROWID) ON DELETE CASCADE,
    handle_id INTEGER REFERENCES handle (ROWID) ON DELETE CASCADE, UNIQUE (chat_id, handle_id));
CREATE TABLE chat_message_join (
    chat_id INTEGER REFERENCES chat (ROWID) ON DELETE CASCADE,
    message_id INTEGER REFERENCES message (ROWID) ON DELETE CASCADE,
    message_date INTEGER DEFAULT 0, PRIMARY KEY (chat_id, message_id));
CREATE TABLE chat_recoverable_message_join (
    chat_id INTEGER REFERENCES chat (ROWID) ON DELETE CASCADE,
    message_id INTEGER REFERENCES message (ROWID) ON DELETE CASCADE,
    delete_date INTEGER, ck_sync_state INTEGER DEFAULT 0, PRIMARY KEY (chat_id, message_id));
CREATE TABLE message_attachment_join (
    message_id INTEGER REFERENCES message (ROWID) ON DELETE CASCADE,
    attachment_id INTEGER REFERENCES attachment (ROWID) ON DELETE CASCADE,
    UNIQUE (message_id, attachment_id));
CREATE TABLE chat_lookup (
    identifier TEXT NOT NULL, domain TEXT NOT NULL,
    chat INTEGER REFERENCES chat (ROWID) ON DELETE CASCADE, priority INTEGER DEFAULT 0,
    UNIQUE (identifier, chat, domain));
";

/// The address of handle 1, the other member of chat 1.
pub const ADDRESS: &str = "+15555550101";
/// The GUID of chat 1, the one-to-one iMessage chat [`message`] writes to.
pub const CHAT: &str = "iMessage;-;+15555550101";
/// 2025-11-13T02:13:20Z, a realistic message time.
pub const SENT_AT: i64 = 1_763_000_000_000;

/// Creates a fixture at `path` holding handle 1 and chat 1 and returns a writable connection to it.
pub fn create(path: &Path) -> Connection {
    let connection = Connection::open(path).unwrap();
    connection.execute_batch(SCHEMA).unwrap();
    connection
        .execute_batch(&format!(
            "INSERT INTO handle (ROWID, id, service) VALUES (1, '{ADDRESS}', 'iMessage');
             INSERT INTO chat (ROWID, guid, style, chat_identifier, service_name, display_name)
                 VALUES (1, '{CHAT}', 45, '{ADDRESS}', 'iMessage', '');
             INSERT INTO chat_handle_join VALUES (1, 1);"
        ))
        .unwrap();
    connection
}

/// Apple's nanoseconds since 2001-01-01 UTC for a Unix millisecond time.
pub fn apple_ns(unix_ms: i64) -> i64 {
    (unix_ms - 978_307_200_000) * 1_000_000
}

/// A 36-character GUID shaped like Apple's, unique per `n`.
pub fn guid(n: i64) -> String {
    format!("00000000-0000-4000-8000-{n:012}")
}

/// Inserts a received plain-text message from handle 1 into chat 1, sent `rowid` seconds after
/// [`SENT_AT`].
pub fn message(connection: &Connection, rowid: i64, guid: &str) {
    connection
        .execute(
            "INSERT INTO message (ROWID, guid, text, handle_id, service, date, date_read, date_delivered)
             VALUES (?1, ?2, ?3, 1, 'iMessage', ?4, 0, 0)",
            params![rowid, guid, format!("message {rowid}"), apple_ns(SENT_AT + rowid * 1000)],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO chat_message_join (chat_id, message_id) VALUES (1, ?1)",
            [rowid],
        )
        .unwrap();
}
