-- Owner: assistant — specs/systems/assistant/README.md
-- The reader's model: where its Chat Completions endpoint is and the model's name there. One row,
-- once the reader has chosen. The API key is not here: it is in the Keychain.
-- Conventions: specs/ARCHITECTURE.md#storage.

CREATE TABLE assistant_model (
  id        INTEGER PRIMARY KEY CHECK (id = 1),
  base_url  TEXT    NOT NULL,  -- as `https://api.openai.com/v1`, without a trailing slash
  model     TEXT    NOT NULL
) STRICT;
