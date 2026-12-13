-- Owner: assistant — specs/systems/assistant/README.md
-- The reader's chat with the assistant: every item of the context the model is sent, in order,
-- as the JSON of its wire type. Rows are only ever added.
-- Conventions: specs/ARCHITECTURE.md#storage.

CREATE TABLE assistant_item (
  id          INTEGER PRIMARY KEY,
  generation  INTEGER,            -- message-store's generation when stored; the ids in `item` are valid only within it. NULL before any import
  created_at  INTEGER NOT NULL,
  item        TEXT    NOT NULL CHECK (json_valid(item))
) STRICT;
