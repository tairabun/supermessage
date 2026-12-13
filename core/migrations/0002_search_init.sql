-- Owner: search (specs/systems/search/README.md)
-- Search documents over message-store rows, their full-text indexes, and saved searches.
-- Conventions: specs/ARCHITECTURE.md#storage.

-- One searchable unit with provenance back to the message-store row it came from.
-- Its id is also the rowid in search_text and search_url.
-- Documents die with their source row (ON DELETE CASCADE), and the trigger
-- below removes their index entries, so deleted text never stays searchable.
CREATE TABLE search_document (
  id             INTEGER PRIMARY KEY,
  kind           TEXT    NOT NULL CHECK (kind IN ('message_text', 'link', 'attachment_name')),
  message_id     INTEGER NOT NULL REFERENCES message (id) ON DELETE CASCADE,
  link_id        INTEGER REFERENCES link (id) ON DELETE CASCADE,
  attachment_id  INTEGER REFERENCES attachment (id) ON DELETE CASCADE,
  CHECK ((kind = 'link') = (link_id IS NOT NULL)),
  CHECK ((kind = 'attachment_name') = (attachment_id IS NOT NULL))
) STRICT;
CREATE INDEX        search_document_message      ON search_document (message_id);
CREATE UNIQUE INDEX search_document_message_text ON search_document (message_id) WHERE kind = 'message_text';
CREATE UNIQUE INDEX search_document_link         ON search_document (link_id) WHERE link_id IS NOT NULL;
CREATE UNIQUE INDEX search_document_attachment   ON search_document (attachment_id) WHERE attachment_id IS NOT NULL;

-- Word index: phrase, prefix, and Boolean queries with bm25 ranking.
-- `tokens` is normalized text (NFKC, lowercased), split by unicode61 on
-- Unicode word boundaries; v1 targets English.
--   message_text:    the message body
--   link:            title, site name, and domain
--   attachment_name: the attachment's file name
CREATE VIRTUAL TABLE search_text USING fts5 (
  tokens,
  tokenize = 'unicode61 remove_diacritics 2',
  prefix = '2 3'
);

-- Substring index over URLs only (link documents), for fragments such as
-- "pull/123". Trigram matching needs at least 3 characters.
CREATE VIRTUAL TABLE search_url USING fts5 (url, tokenize = 'trigram');

-- Indexed vocabulary, the candidate source for typo suggestions.
CREATE VIRTUAL TABLE search_vocab USING fts5vocab (search_text, 'row');

CREATE TRIGGER search_document_deindex AFTER DELETE ON search_document BEGIN
  DELETE FROM search_text WHERE rowid = old.id;
  DELETE FROM search_url  WHERE rowid = old.id;
END;

-- Build state per document kind. A normalization change bumps
-- `version` and rebuilds that kind alone; later kinds (OCR text, embeddings)
-- report their own completion.
CREATE TABLE search_index_state (
  kind          TEXT    PRIMARY KEY,
  version       INTEGER NOT NULL,
  completed_at  INTEGER  -- NULL while building
) STRICT;

CREATE TABLE saved_search (
  id          INTEGER PRIMARY KEY,
  name        TEXT    NOT NULL UNIQUE,
  query       TEXT    NOT NULL,  -- query-language text, e.g. `from:Alex has:link domain:github.com`
  created_at  INTEGER NOT NULL
) STRICT;
