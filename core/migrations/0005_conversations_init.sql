-- Owner: conversations (specs/systems/conversations/README.md)
-- Index of the attachment thumbnail cache. The images are files under the
-- app's thumbnails directory; this table maps them and drives LRU eviction.
-- Keyed by attachment GUID, not message-store ids, so it survives re-imports.
-- Conventions: specs/ARCHITECTURE.md#storage.

CREATE TABLE thumbnail (
  attachment_guid  TEXT    NOT NULL,  -- attachment.guid in chat.db
  size             TEXT    NOT NULL CHECK (size IN ('small', 'large')),  -- 128 px or 512 px on the longest side
  file_name        TEXT    NOT NULL UNIQUE,  -- hex SHA-256 of guid and size + '.png'; never the original name
  bytes            INTEGER NOT NULL CHECK (bytes > 0),
  created_at       INTEGER NOT NULL,
  last_used_at     INTEGER NOT NULL,
  PRIMARY KEY (attachment_guid, size)
) STRICT, WITHOUT ROWID;
CREATE INDEX thumbnail_lru ON thumbnail (last_used_at);
