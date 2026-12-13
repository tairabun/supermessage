-- Owner: message-store — specs/systems/message-store/README.md
-- Only matched participants' profiles are retained. Revocation and unmatched addresses clear it.
ALTER TABLE participant ADD COLUMN contact_details TEXT
  CHECK (contact_details IS NULL OR json_valid(contact_details));
