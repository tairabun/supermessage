Description: Sending into a conversation from Supermessage marks it read in Messages.app, through the conversation row's own Mark as Read, for what arrived before the send, so a conversation the reader has just answered no longer shows as unread there with their own message as its preview.

Date: 2026-12-15

# A send marks its conversation read in Messages

## Orientation

Reading a conversation in Supermessage marks it read only here; `chat.db`'s marks stay as Messages last saw them ([docs/architecture.md](../docs/architecture.md) §4). A send through AppleScript, or through Messages' interface hidden behind the frontmost window, does not mark anything read either: Messages marks a conversation read only when the reader looks at it there. So every conversation the reader answered from Supermessage stayed unread in Messages, listed at the top with a blue dot and their own message as its preview, as if something they had sent were waiting to be read.

Requirements:

1. After the reader sends into a conversation from Supermessage, Messages does not show it unread because of what arrived before the send.
2. A message that arrives after the send stays unread in Messages.
3. Nothing of Messages is seen ([hidden Messages ADR](2026-11-23-messages-stays-hidden.md)), and nothing is written to `chat.db`.

## Context

Found on macOS 26.5 on 2026-12-15, in `chat.db` and Messages' interface:

- Every conversation sent into from Supermessage that day still held received messages with `is_read = 0` from before the send, and Messages listed each as "Name, Unread, <the reader's own message>, <time>". Messages from before, read on the iPhone or in Messages, had `date_read` at the moment of the reader's reply there.
- Received messages before a tapback left through Messages' hidden window were read in `chat.db` only an hour later: showing a conversation behind the frontmost window does not mark it read.
- Messages' scripting dictionary has no command that reads a chat.
- Messages lists its conversations beside the transcript in a group identified `ConversationList`. Each row is an `AXStaticText` described "Name, Unread, preview, time" while unread, whose named actions are its menu there: `Pin <name>`, `Mark as Read` while unread and `Mark as Unread` while not, `Hide Alerts`, `Open in New Window`, `Delete…`. The list selects (`AXSelected`) exactly the row of the conversation its window shows.
- Opening a message by its link with Messages hidden, then performing the selected row's `Mark as Read`, set `is_read` on that conversation's one unread message and on no other conversation's, in 0.6 s; the row then offered `Mark as Unread`.

## Design

**When.** A queued send, once it is observed in `chat.db`; a reply or a message that mentions people, once Messages has taken it. Those are the moments the reader is known to have sent.

**What.** The store mirrors `chat.db`'s unread marks. Sending asks it for the newest message Messages marks unread in the conversation, and acts only when that message was sent no later than the send: the observed message's `sent_at`, or the moment just before a reply or a mention went to Messages. Nothing unread, nothing done, and Messages is not touched. A newer unread message means something arrived after the reader sent, which they have not answered, so the conversation is left as it is.

**How.** The newest unread message is opened by its link, as every message action opens one, and its highlight shows Messages is showing its conversation; the row its list then selects is that conversation's. Its own `Mark as Read` is performed, and the row offering `Mark as Unread` shows it was marked. A row already offering `Mark as Unread` is left as it is.

Consequences:

- **The reader's sends mark Messages' conversations read, and send read receipts** where read receipts are on, as replying in Messages does. Reading without sending still marks nothing in Messages.
- **Messages is driven once more per send into an unread conversation:** about 0.6 s, on the send worker's thread for a queued send (the next queued send waits for it) and on a thread of its own for a reply or a mention.
- **A message that arrives between the send and the mark is marked read with the others.** The check is on the store's mirror, which follows `chat.db` within its watcher's interval, and the mark comes a moment after.
- **A pinned conversation, or one a filtered list hides, stays unread:** the list then selects no row of it. Not tried on the real Messages.app.
- **It rests on Messages' English labels**, as every message action does.

### Alternatives

- **Write `is_read` in `chat.db`:** never; Apple's database is read-only to Supermessage, and Messages would not sync it.
- **Sync every read here to Messages:** marks read, and sends receipts for, everything the reader so much as scrolls past; v1 keeps read state its own ([docs/architecture.md](../docs/architecture.md) §4).
- **Show the conversation in Messages and rely on it marking it read:** Messages marks nothing read while it is behind the frontmost window, and bringing it forward breaks requirement 3.
- **The Conversation menu's Mark as Read:** acts on whatever conversation is current with nothing to check it against; the row's action is on a row known to be that conversation's.
- **Mark it read right after the AppleScript send returns:** the conversation's unread messages are known then, but marking it before its own message is in `chat.db` gains nothing, and the observed message's time is what the newest unread one is compared with.
- **Find the row by the conversation's name:** names repeat, and are not what the store keys conversations by.
