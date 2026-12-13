Description: Decode the local Apple Messages database with the `imessage-database` crate and license Supermessage GPL-3.0-or-later.
Date: 2026-11-17

# Decoder and license

## Orientation

Supermessage needs a faithful, maintained decoder for `~/Library/Messages/chat.db`: attributed bodies (typedstream), replies, reactions, edits, unsends, attachments, and link previews. Writing one from scratch is the largest single risk in the read path.

Requirements:

1. Decode every message kind the v1 design ([docs/architecture.md](../docs/architecture.md) §5) needs to index and display.
2. Keep the decoder replaceable without touching the UI, message store, or search.
3. Leave the paid hosted services free to stay closed source.

## Context

Apple offers no API for a user's message history ([docs/architecture.md](../docs/architecture.md) §2), so Supermessage reads `chat.db` directly and needs a decoder. `imessage-database` is a maintained Rust decoder, but it is GPL-3.0-or-later, so linking it decides the license of the whole client. This ADR is that decision.

## Design

Link `imessage-database` (the library crate of `imessage-exporter`, `GPL-3.0-or-later`) into the Rust core. Consequences:

- **The distributed client is GPL-3.0-or-later.** Recorded in [LICENSE](../LICENSE) and [README.md](../README.md). Every linked dependency must be GPL-3.0-compatible (MIT, BSD, Apache-2.0, MPL-2.0 are; proprietary SDKs are not).
- **Hosted services are not distributed**, so the GPL does not reach them; they stay closed unless we choose otherwise.
- **The crate is read-only.** Sending is a separate `messages_automation` integration (AppleScript into Messages.app).
- **One importer.** Only `core/integrations/imessage_db` imports the crate; it converts to our own types, so the `source` domain and everything above it never see crate types.
- **Pinned at 5.0.1**, the latest stable release (October 29, 2026), as an exact `=5.0.1` requirement. An upgrade is its own PR that re-runs the decoder fixtures; the program 1 spike verifies decoding against Messages.app on every supported macOS version.

### Alternatives

- **Own decoder:** no license constraint, but re-derives years of format work before any product exists. Remains the exit path if the crate stalls.

### Rulings

- **Outside contributors sign a CLA**, collected by CLA Assistant on each contributor's first pull request and set up before the repository goes public. It grants the project the right to relicense their contributions, which a DCO sign-off would not.
