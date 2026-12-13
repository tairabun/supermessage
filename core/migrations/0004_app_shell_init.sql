-- Owner: app-shell (specs/systems/app-shell/README.md)
-- User settings. A row exists only for a setting the user changed; an absent
-- row means the default defined in core/domains/app_shell. Keys and values are
-- validated there, so adding a setting needs no migration.
-- Conventions: specs/ARCHITECTURE.md#storage.

CREATE TABLE setting (
  key         TEXT    PRIMARY KEY,
  value_json  TEXT    NOT NULL CHECK (json_valid(value_json)),
  updated_at  INTEGER NOT NULL
) STRICT;
