-- Owner: message-store (specs/systems/message-store/README.md)
-- Supermessage's normalized copy of the local Messages history, plus local pins.
-- Conventions: specs/ARCHITECTURE.md#storage. Times are Unix milliseconds UTC.

-- The single chat.db this copy was imported from. When `source` reports it
-- replaced, deleting this row cascades to every table here and to search
-- documents, and import starts over in a new generation.
CREATE TABLE source_generation (
  id                      INTEGER PRIMARY KEY AUTOINCREMENT,  -- never reused, so a re-import is a new generation
  schema_fingerprint      TEXT    NOT NULL,  -- chat.db table/column fingerprint at import
  created_at              INTEGER NOT NULL,
  live_cursor_rowid       INTEGER NOT NULL DEFAULT 0,  -- highest chat.db message ROWID committed (new messages)
  history_start_rowid     INTEGER NOT NULL DEFAULT 0,  -- newest ROWID when the generation was created; progress denominator
  history_cursor_rowid    INTEGER NOT NULL DEFAULT 1,  -- backfill reads below this; starts at history_start_rowid + 1
  history_completed_at    INTEGER,                     -- backfill reached the oldest row
  reconcile_cursor_rowid  INTEGER,                     -- next ROWID of the running full pass; NULL when none runs
  last_reconciled_at      INTEGER                      -- last completed full pass
) STRICT;
CREATE UNIQUE INDEX source_generation_single ON source_generation ((0));

-- Rows that prove chat.db is still the same file (messages-source `continuity`):
-- the newest committed row with a known GUID, plus up to 15 older sampled rows.
CREATE TABLE source_anchor (
  generation_id  INTEGER NOT NULL REFERENCES source_generation (id) ON DELETE CASCADE,
  source_rowid   INTEGER NOT NULL,
  guid           TEXT    NOT NULL,
  is_newest      INTEGER NOT NULL CHECK (is_newest IN (0, 1)),
  PRIMARY KEY (generation_id, source_rowid)
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX source_anchor_newest ON source_anchor (generation_id) WHERE is_newest = 1;

-- A chat.db handle: one address on one service. Identities are never merged by display name.
CREATE TABLE participant (
  id             INTEGER PRIMARY KEY,
  generation_id  INTEGER NOT NULL REFERENCES source_generation (id) ON DELETE CASCADE,
  address        TEXT    NOT NULL,  -- handle.id as stored by Messages (phone number or email)
  service        TEXT    NOT NULL,  -- iMessage, SMS, RCS, Satellite, or the raw value
  contact_id     TEXT,              -- Contacts identifier when permitted
  contact_name   TEXT,              -- display name from Contacts; NULL when denied or unmatched
  UNIQUE (generation_id, address, service)
) STRICT;

-- One thread as Messages.app shows it. A person's one-to-one chats across
-- services merge; group chats merge only when chat_lookup links them.
CREATE TABLE conversation (
  id               INTEGER PRIMARY KEY,
  generation_id    INTEGER NOT NULL REFERENCES source_generation (id) ON DELETE CASCADE,
  key              TEXT    NOT NULL,  -- 'dm:<normalized address>' or 'group:<lowest chat guid>'; stable across re-imports
  is_group         INTEGER NOT NULL CHECK (is_group IN (0, 1)),
  last_message_at  INTEGER,           -- latest visible, unsent, or event message, or tapback on one; orders the sidebar
  UNIQUE (generation_id, key)
) STRICT;
CREATE INDEX conversation_recent ON conversation (generation_id, last_message_at DESC, id DESC);

-- A chat.db chat. Several chats can form one conversation.
CREATE TABLE chat (
  id               INTEGER PRIMARY KEY,
  generation_id    INTEGER NOT NULL REFERENCES source_generation (id) ON DELETE CASCADE,
  conversation_id  INTEGER NOT NULL REFERENCES conversation (id),  -- no cascade: a conversation is removed with its last chat
  source_guid      TEXT    NOT NULL,  -- chat.guid
  service          TEXT    NOT NULL,
  identifier       TEXT    NOT NULL,  -- chat.chat_identifier
  display_name     TEXT,              -- user-set group name
  is_group         INTEGER NOT NULL CHECK (is_group IN (0, 1)),
  lookup_group     TEXT,              -- shared by chats chat_lookup links together
  last_message_at  INTEGER,           -- picks the send target when no iMessage chat exists
  source_hash      BLOB    NOT NULL,
  UNIQUE (generation_id, source_guid)
) STRICT;
CREATE INDEX chat_conversation ON chat (conversation_id);

CREATE TABLE chat_participant (
  chat_id         INTEGER NOT NULL REFERENCES chat (id) ON DELETE CASCADE,
  participant_id  INTEGER NOT NULL REFERENCES participant (id) ON DELETE CASCADE,
  PRIMARY KEY (chat_id, participant_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX chat_participant_reverse ON chat_participant (participant_id);

-- A chat.db message in its current state. Edit history is not kept.
-- Reactions are not messages here; see `reaction`.
CREATE TABLE message (
  id                     INTEGER PRIMARY KEY,
  generation_id          INTEGER NOT NULL REFERENCES source_generation (id) ON DELETE CASCADE,
  source_guid            TEXT    NOT NULL,  -- message.guid; stable identity with generation_id
  source_rowid           INTEGER NOT NULL,  -- chat.db ROWID; cursors and reconciliation only
  kind                   TEXT    NOT NULL CHECK (kind IN ('message', 'event')),
  is_from_me             INTEGER NOT NULL CHECK (is_from_me IN (0, 1)),
  sender_participant_id  INTEGER REFERENCES participant (id),  -- no cascade: a participant with messages is never deleted on its own
  service                TEXT    NOT NULL,
  sent_at                INTEGER NOT NULL,
  delivered_at           INTEGER,
  read_at                INTEGER,
  edited_at              INTEGER,
  state                  TEXT    NOT NULL CHECK (state IN ('visible', 'unsent', 'recently_deleted')),
  body                   TEXT,              -- decoded visible text; always NULL when unsent
  event_json             TEXT CHECK (event_json IS NULL OR json_valid(event_json)),  -- GroupEvent when kind = 'event'
  reply_to_guid          TEXT,              -- thread originator; a GUID, not a key, because import order is not chronological
  source_hash            BLOB    NOT NULL,
  UNIQUE (generation_id, source_guid),
  UNIQUE (generation_id, source_rowid),
  CHECK (is_from_me = 1 OR sender_participant_id IS NOT NULL),
  CHECK (state <> 'unsent' OR body IS NULL),
  CHECK ((kind = 'event') = (event_json IS NOT NULL))
) STRICT;
CREATE INDEX message_sender ON message (sender_participant_id, sent_at);
CREATE INDEX message_reply  ON message (generation_id, reply_to_guid) WHERE reply_to_guid IS NOT NULL;
CREATE INDEX message_recent ON message (generation_id, sent_at);

-- chat_message_join, including Recently Deleted membership: a message can be in several chats.
CREATE TABLE chat_message (
  chat_id     INTEGER NOT NULL REFERENCES chat (id) ON DELETE CASCADE,
  message_id  INTEGER NOT NULL REFERENCES message (id) ON DELETE CASCADE,
  PRIMARY KEY (chat_id, message_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX chat_message_reverse ON chat_message (message_id);

-- Timeline index derived from chat_message and chat.conversation_id, with
-- sent_at copied so a timeline page is one index range scan.
CREATE TABLE conversation_message (
  conversation_id  INTEGER NOT NULL REFERENCES conversation (id) ON DELETE CASCADE,
  sent_at          INTEGER NOT NULL,
  message_id       INTEGER NOT NULL REFERENCES message (id) ON DELETE CASCADE,
  PRIMARY KEY (conversation_id, sent_at, message_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX conversation_message_reverse ON conversation_message (message_id);

-- The latest reaction state per sender per message part. A removal is kept
-- (active = 0) so an older add read later, during backfill, cannot revive it:
-- a row is replaced only by a chat.db row with a higher ROWID.
CREATE TABLE reaction (
  id                     INTEGER PRIMARY KEY,
  generation_id          INTEGER NOT NULL REFERENCES source_generation (id) ON DELETE CASCADE,
  target_message_guid    TEXT    NOT NULL,
  target_part            INTEGER NOT NULL DEFAULT 0,
  is_from_me             INTEGER NOT NULL CHECK (is_from_me IN (0, 1)),
  sender_participant_id  INTEGER REFERENCES participant (id),  -- no cascade: a participant with messages is never deleted on its own
  source_rowid           INTEGER NOT NULL,  -- chat.db row of the add or removal this state came from
  kind                   TEXT    NOT NULL CHECK (kind IN ('love', 'like', 'dislike', 'laugh', 'emphasize', 'question', 'emoji', 'sticker')),
  emoji                  TEXT,
  active                 INTEGER NOT NULL CHECK (active IN (0, 1)),
  reacted_at             INTEGER NOT NULL,
  CHECK ((is_from_me = 1) = (sender_participant_id IS NULL)),
  CHECK ((kind = 'emoji') = (emoji IS NOT NULL))
) STRICT;
CREATE UNIQUE INDEX reaction_one_per_sender ON reaction (generation_id, target_message_guid, target_part, ifnull(sender_participant_id, 0));
CREATE INDEX reaction_target ON reaction (generation_id, target_message_guid) WHERE active = 1;

CREATE TABLE attachment (
  id            INTEGER PRIMARY KEY,
  message_id    INTEGER NOT NULL REFERENCES message (id) ON DELETE CASCADE,
  source_guid   TEXT    NOT NULL,  -- attachment.guid; keys the thumbnail cache across re-imports
  part          INTEGER NOT NULL,  -- position within the message
  name          TEXT,              -- transfer_name shown to the user
  mime_type     TEXT,
  uti           TEXT,
  total_bytes   INTEGER,
  path          TEXT,              -- file under ~/Library/Messages/Attachments; never copied
  availability  TEXT    NOT NULL CHECK (availability IN ('available', 'not_downloaded', 'missing')),
  UNIQUE (message_id, source_guid)
) STRICT;

-- URLs shared in a message, with preview metadata Messages already stored.
-- Supermessage never fetches a URL.
CREATE TABLE link (
  id          INTEGER PRIMARY KEY,
  message_id  INTEGER NOT NULL REFERENCES message (id) ON DELETE CASCADE,
  part        INTEGER NOT NULL,
  url         TEXT    NOT NULL,  -- original, for opening and copying
  domain      TEXT    NOT NULL,  -- lowercased host without a leading "www."
  title       TEXT,
  site_name   TEXT,
  UNIQUE (message_id, part)
) STRICT;
CREATE INDEX link_domain ON link (domain);

-- chat.db rows the decoder could not read. Coverage reports these; they are retried, never dropped silently.
CREATE TABLE decode_failure (
  generation_id  INTEGER NOT NULL REFERENCES source_generation (id) ON DELETE CASCADE,
  source_rowid   INTEGER NOT NULL,
  error_code     TEXT    NOT NULL,  -- content-free code
  first_seen_at  INTEGER NOT NULL,
  last_seen_at   INTEGER NOT NULL,
  attempts       INTEGER NOT NULL DEFAULT 1,
  PRIMARY KEY (generation_id, source_rowid)
) STRICT, WITHOUT ROWID;

-- Local organization, keyed by conversation key so it survives re-imports.
CREATE TABLE conversation_pin (
  conversation_key  TEXT    PRIMARY KEY,
  pinned_at         INTEGER NOT NULL
) STRICT;
