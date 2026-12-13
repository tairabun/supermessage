-- Owner: assistant — specs/systems/assistant/README.md
-- A plan spotted in a message, offered as a Calendar event. Keyed by the message's GUID, not a
-- message-store id, so it survives re-imports, and a message is looked at only once.
-- Conventions: specs/ARCHITECTURE.md#storage.

CREATE TABLE assistant_suggestion (
  message_guid  TEXT    PRIMARY KEY,  -- message.guid in chat.db
  title         TEXT    NOT NULL,
  starts_at     INTEGER NOT NULL,
  ends_at       INTEGER NOT NULL,
  state         TEXT    NOT NULL CHECK (state IN ('suggested', 'added', 'dismissed')),
  created_at    INTEGER NOT NULL
) STRICT;
