-- Owner: message-store — specs/systems/message-store/README.md
-- The people a message's body mentions, as a JSON array of {start, end, address}: UTF-16 offsets
-- into `body`. NULL when it mentions no one.
ALTER TABLE message ADD COLUMN mentions TEXT CHECK (mentions IS NULL OR json_valid(mentions));

-- Messages stored before mentions were read hold none: a full pass, which re-reads every row
-- whose hash changed, is due at once, from the first row (a pass under way starts over).
UPDATE source_generation SET last_reconciled_at = NULL, reconcile_cursor_rowid = NULL;
