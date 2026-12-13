Description: A reply, and a message that mentions people, is drawn as a sent bubble the moment Return is pressed, ahead of Messages.app sending it, with the field free at once; one Messages did not send leaves the timeline and comes back to the field.

Date: 2026-12-05

# A reply shows before Messages sends it

## Orientation

A reply, and a message that mentions people, goes through Messages.app's own field ([background replies ADR](2026-11-22-replies-and-emoji-tapbacks-in-the-background.md), [mentions ADR](2026-11-28-mentions-are-made-in-messages-own-field.md)): one run through its interface, which answers only once Messages has sent it and has been tidied away. Until that answer the composer held the text read-only under a line reading "Sending reply to …", and the reply's bubble appeared only after `chat.db` had the message and the store had read it. Since Reply… shows the message's thread, as Messages does, that wait sat in plain view: Return, then seconds of a dimmed field and an unchanged thread. In Messages the bubble is in the thread as Return is pressed. Any other message already shows at once here, as its queued operation.

Requirements:

1. A reply's bubble is in its thread in the frame after Return, and the field is empty and takes the next message, however long Messages takes.
2. Nothing over the field names the message answered: the thread shown does.
3. What the timeline shows ends as what Messages did: a reply Messages did not send does not stay, and its text is not lost.
4. Replies are sent in the order they were written.

## Context

- `reply_to_message` and `send_mention` block for the whole run: the message is shown, its thread opened, the text set, Return posted until the field reads empty, then the thread closed and Messages hidden again. Each wait is a poll that ends as soon as Messages shows what is waited for, so the time is Messages' own. It was not timed for this decision; the command is documented as up to a few seconds.
- Such a send has no operation: nothing durable says it is on its way, and nothing but the command's answer says it failed.
- The message then reaches the timeline as any other does, through the store's watcher, after or before the command answers.
- A thread's messages all carry the GUID of the message that began it (`reply_to.guid`), so a reply is told from a queued send with the same text.
- Messages rewrites a mention (`@alex` becomes the person's name), so the text of a message with one does not arrive as typed.

## Design

**Shown at once, as a send is.** On Return the composer lists the message as on its way (`sendThrough`, under `['sending', 'reply_to_message', key]`), clears the field, discards the stored draft, and only then hands the command to Messages. `useUnsent` draws what is listed beside the queued operations, a reply with its thread's `reply_to`, so the thread shown draws it after its messages and the conversation draws it with its quote. It leaves as soon as its message is among the timeline's: the user's, sent since, in that thread, with its text, or with a mention where it mentions people. It stays listed ten seconds after Messages has answered, as an observed operation does.

**One at a time, in order.** These commands are chained in the client, whichever conversation they come from, so a second reply waits for the first to return before Messages is asked. The field never waits: each shows as it is sent.

**A failure comes back to the field.** A reply Messages did not send leaves the timeline at once. Its text returns to the field of its conversation, ahead of anything typed since, and is saved as the draft; its thread is shown again, so sending it again answers the same message; "Not sent" and why shows under the field. A field that is not showing takes it back when it next shows.

Consequences:

- **A reply can show and then go.** When Messages does not send it, the bubble leaves after the seconds the run took, and the text is back in the field. `reply_unconfirmed` says it may have been sent; if it was, its message arrives through the store as well.
- **The text of a failed reply is in memory until its conversation is shown.** Quitting between a failure in a conversation not shown and returning to it loses the text; before, the stored draft kept it through the send. Replies that fail one after another there come back together, a line each in the order sent.
- **A reply on its way is in memory alone.** Its stored draft is discarded as it shows, and one waiting behind another has not reached Messages yet: quitting then loses it, bubble and text, where a queued operation would be sent at the next start. Keeping it would take an operation for these sends, which they do not have.
- **A mention's bubble reads as typed** until its message arrives worded Messages' way.
- **Messages still takes its time.** The recipient gets the reply no sooner; only the wait is no longer the reader's to watch.
- **A reply on its way has no Retry or Dismiss of its own.** It is not an operation; its failure is the field's.
