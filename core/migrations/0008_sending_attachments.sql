-- Owner: sending (specs/systems/sending/README.md)
-- A send of one file instead of text: the staged copy Messages is handed. NULL for a text send;
-- a file's operation has an empty body.
ALTER TABLE outgoing_operation ADD COLUMN attachment_path TEXT;
