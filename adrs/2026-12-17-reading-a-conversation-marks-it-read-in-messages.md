Description: Reading through the latest message in a focused timeline asks Messages to mark that conversation read, even without a send.

Date: 2026-12-17

# Reading a conversation marks it read in Messages

## Context

Clearing the unread dot only in Supermessage leaves a second inbox to clear. This supersedes the local-only policy for reading in [MVP scope](2026-11-17-mvp-scope-and-ai-readiness.md) and [read marks after sending](2026-12-15-a-send-marks-its-conversation-read-in-messages.md). The latter's send behavior is unchanged.

## Decision

Use the same background Mark as Read action as a send. Because it can send a read receipt, wait for the newest message to be in view in the focused timeline. Merely loading a sidebar, preview, thread or older page does not count. Pass the time shown, not the time the command happens to run.

Commit the local read first. Only a newly cleared dot queues work. Give the send worker the newest unread message's GUID and time on a Rust-only channel; it checks the mirror again before asking Messages. This keeps automation off the UI path and gives queued sends priority without starting a thread per conversation.

## Consequences

- Messages controls receipts. We never write its database. Its action marks the whole chat, so an arrival between the last mirror check and the action can also be marked read.
- As with sends, Accessibility must be granted and Messages must identify the selected conversation row. Failure leaves the local mark intact. No past reads are replayed on launch or after granting access.
