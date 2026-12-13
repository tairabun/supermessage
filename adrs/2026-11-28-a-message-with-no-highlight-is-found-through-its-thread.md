Description: Messages.app highlights no bubble for a message it draws without a bubble of text (up to three emoji, a file), so a message action finds that message through its reply thread, which shows it alone, and acts only when exactly one bubble of the conversation reads as it does.

Date: 2026-11-28

# A message with no highlight is found through its thread

## Orientation

Every message action starts from the one bubble Messages highlights after opening the message by its GUID ([message actions ADR](2026-11-20-message-actions-through-messages-ui.md)). For a message of one to three emoji, a tapback, a reply, an edit, and the menu all failed after five seconds with `message_not_shown`, every time: Messages showed the conversation and highlighted nothing.

Requirements:

1. A message Messages highlights none for takes the same actions as any other.
2. An action still acts on exactly the chosen message, and anything short of that fails without acting.
3. A message with a bubble of text is found as before, and no later.

## Context

On macOS 26.5, with Messages in the background:

- Messages draws a message of one to three emoji large, in place of a bubble: an element identified `BigEmojiIdentifier` where a bubble is `Sticker`, with the same actions (the tapbacks, `Add Emoji as Tapback`, `Reply…`, `Edit`). A message of four emoji is a bubble.
- Opened by its link, such a message is scrolled to and never reads as selected (`AXSelected`), nor does anything else in the transcript; no other attribute of it changes. A file's bubble is the same.
- A bubble of text reads as selected 0.1 to 0.45 s after its link is opened, in the conversation shown or in another.
- The link to a message's reply thread (`messages://open?message-guid=<GUID>&overlay=1`) shows, within half a second, a thread of the message alone when it answers no message and has no replies, and otherwise its whole thread from the message that started it.
- A bubble's description is who sent it, what it says, its tapbacks, and when, to the minute. With two tapbacks the thread and the conversation word the tapbacks differently; the rest is the same in both.
- Found, a large emoji takes a tapback from the emoji picker, `Heart`, a reply through its thread, and an edit through Messages' editor as a bubble does, each confirmed in `chat.db`.

## Design

A call waits one second for the highlight. With none, it opens the message's reply thread and waits until the thread has shown one message alone for half a second: that message is the chosen one, since the thread was opened by its GUID. It keeps how that one reads (what it is drawn as, its text, who sent it, and when), closes the thread, and takes the one bubble of the conversation that reads the same. Everything after that is the action as it always ran.

Consequences:

- **About three seconds more** for a message with no highlight: the second waited, the thread, and closing it.
- **A message in a thread of several is refused:** the thread starts with the message that began it, and nothing tells which of its messages the link was for.
- **Two bubbles that read the same are refused:** the same sender, text, and minute of the day. A file's bubble reads as only its sender and its minute, so it is refused more often.
- **A slow highlight is still waited for:** when the thread does not settle it, the message's link is opened again for the four seconds left.
- **A thread that shows late is waited out** like a late highlight: after a call that gave up, the next one needs Messages' transcript uncovered for the whole quiet.

### Alternatives

- **Take the one large emoji in the transcript with the message's text:** nothing shows that Messages has reached the linked message's conversation yet, so the match could be in the conversation shown before.
- **Act on the thread's own bubble:** the field under a thread sends a reply, so a mention sent from there would be threaded, and every action would need a second way to run.
- **Have the caller say the message has no bubble, and skip the wait:** saves the second, and needs the message's text in every action's signature; left for when the wait matters.
- **Go through the thread for every message:** changes the path that works for bubbles of text, and loses every message that is in a thread.
