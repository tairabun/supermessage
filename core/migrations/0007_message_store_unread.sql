-- Owner: message-store — specs/systems/message-store/README.md
-- Unread marks mirror chat.db's. Reading a conversation in Supermessage is kept locally, keyed by
-- conversation key so it survives re-imports; Apple's database is never written.
ALTER TABLE message ADD COLUMN unread INTEGER NOT NULL DEFAULT 0 CHECK (unread IN (0, 1));
CREATE INDEX message_unread ON message (id) WHERE unread = 1;

CREATE TABLE conversation_read (
  conversation_key  TEXT    PRIMARY KEY,
  read_at           INTEGER NOT NULL  -- messages sent at or before this were read here
) STRICT;
