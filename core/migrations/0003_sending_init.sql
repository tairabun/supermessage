-- Owner: sending (specs/systems/sending/README.md)
-- Drafts and the durable send queue. Keyed by conversation key, not message-store
-- ids, so both survive re-imports; sending never writes message-store tables.
-- Conventions: specs/ARCHITECTURE.md#storage.

-- At most one draft per conversation.
CREATE TABLE draft (
  conversation_key  TEXT    PRIMARY KEY,
  body              TEXT    NOT NULL,
  updated_at        INTEGER NOT NULL
) STRICT;

-- One user intent to send. The row is committed before automation runs.
--   queued      waiting for the serialized sender
--   attempting  automation running or submitted and awaiting observation; at startup this becomes 'unknown', never resent
--   observed    the sent message appeared in an import (observed_message_guid set)
--   failed      not submitted (failure_code set); the user can retry or dismiss
--   unknown     submission may have happened; the user inspects and decides
--   dismissed   the user closed a failed or unknown operation
-- A user retry is a new row with retry_of set, never a reused id.
CREATE TABLE outgoing_operation (
  id                     TEXT    PRIMARY KEY,  -- UUID, the idempotency key
  conversation_key       TEXT    NOT NULL,
  generation_id          INTEGER NOT NULL,  -- message-store generation at enqueue; no foreign key, so a wipe cannot delete intents
  body                   TEXT    NOT NULL,
  recipients_json        TEXT    NOT NULL CHECK (json_valid(recipients_json)),  -- sorted addresses at enqueue; revalidated before submission
  target_chat_guid       TEXT,                 -- chat.guid chosen at the attempt
  state                  TEXT    NOT NULL CHECK (state IN ('queued', 'attempting', 'observed', 'failed', 'unknown', 'dismissed')),
  failure_code           TEXT,                 -- content-free code
  attempted_at           INTEGER,              -- the worker took it; starts the observation window
  submitted_at           INTEGER,              -- automation reported success
  observed_message_guid  TEXT,
  retry_of               TEXT    REFERENCES outgoing_operation (id),
  created_at             INTEGER NOT NULL,
  updated_at             INTEGER NOT NULL,
  CHECK ((state = 'observed') = (observed_message_guid IS NOT NULL)),
  CHECK ((state = 'failed') = (failure_code IS NOT NULL)),
  CHECK (failure_code IS NULL OR failure_code IN ('automation_denied', 'target_missing', 'recipients_changed', 'source_replaced', 'automation_failed'))
) STRICT;
CREATE INDEX outgoing_operation_open ON outgoing_operation (created_at) WHERE state IN ('queued', 'attempting', 'unknown');
CREATE INDEX outgoing_operation_conversation ON outgoing_operation (conversation_key, created_at);
CREATE UNIQUE INDEX outgoing_operation_observed ON outgoing_operation (observed_message_guid) WHERE observed_message_guid IS NOT NULL;
