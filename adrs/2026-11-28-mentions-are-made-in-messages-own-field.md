Description: A message that mentions people with `@` is sent from Messages.app's own field in the background, where Messages itself makes the mentions, and only once it has made exactly the ones the composer marked; received mentions are read from `chat.db` and shown in bold.

Date: 2026-11-28

# Mentions are made in Messages' own field

## Orientation

In Messages, `@` and a person's name becomes a mention: the name alone, in bold, tied to that person, whom Messages can then notify of it. Supermessage showed a mention as plain text, and a name typed with `@` went out as the characters typed, since a send is an AppleScript `send` of plain text ([sending](../specs/systems/sending/README.md)).

Requirements:

1. Typing `@` and a name in Supermessage's composer mentions that person, as it does in Messages; nothing of Messages is seen ([hidden Messages ADR](2026-11-23-messages-stays-hidden.md)).
2. What arrives is what Messages itself would have sent: a real mention, the same in both apps.
3. A message is never sent with a mention the composer did not show, or without one it did.
4. Mentions other people made are shown as Messages shows them.

## Context

On macOS 26.5:

- `chat.db` keeps a mention as an attribute of the body's range that holds the person's name, `__kIMMentionConfirmedMention`, whose value is their address; the `@` is not part of the text. `imessage-database` decodes it (`TextEffect::Mention`), with the range in bytes of the whole text.
- AppleScript's `send` takes plain text, and Messages makes no mention of an `@name` in it.
- Text put into Messages' field as its `AXValue`, in the background, is read as typed text is: an `@` that starts a word, directly followed by the first, last, or whole name of someone in the conversation (in any case; `@alex`, `@KIM`, `@Alex Kim`), becomes a mention at once, whatever follows the name (`@alexx` is the mention and an `x`). An `@` inside a word (`a@alex.com`), a part of a name (`@al`), a name alone, and an address are left as they are. The same holds in a reply thread's field.
- The field then shows the name without its `@`, and its `AXAttributedStringForRange` carries, on the mention's runs (one mention can be several), `__kIMMentionOriginalTextMention`, the `@name` as it was typed, and `__kIMMentionConfirmedMention`, the address.
- A name the text ends with is not yet a mention: the field keeps `@alex`, in runs whose `__kIMMentionAttributeName` holds that `@name` (it is empty on a mention already made, and absent from a name Messages does not know). Messages makes it on sending, so the address is not shown before. With anything after it, a space included, it is made at once; a space at the end of a message is sent as typed.
- Return posted to Messages' process sends the field's text with its mentions, and empties the field, as for a reply.
- `sms://open?message-guid=<GUID>` shows the message's conversation with that field focused, hidden Messages included.

## Design

**Reading.** messages-source gives each message the ranges of its body that mention someone, placed in the text a reader sees (attachment placeholders dropped) in UTF-16 code units, with the address; message-store keeps them with the body (`message.mentions`) and returns them in `MessageView`; the bubble sets each in semibold. A message that mentions no one hashes as before, so only the messages that do are read again, by a full pass the migration makes due at once.

**Writing is plain text.** The composer stays a text field: a mention is an `@name` in its text, found by the rule Messages applies (above) to the conversation's members' names, and tinted so the reader sees what will be one. A name two members share marks no one. Typing `@` lists the members to choose from; choosing types the `@name`.

**Sending goes through Messages' own field.** A message with at least one such `@name` is not queued: `send_mention` has Messages show the conversation by its newest message (the link above), sets the text in the field under the transcript, and posts Return by the loop a reply uses ([background replies ADR](2026-11-22-replies-and-emoji-tapbacks-in-the-background.md)). A reply passes its `@name`s to the same check in the reply thread's field.

**Return only once the mentions are exactly the ones marked.** The field is read as typed: each mention back as the `@name` Messages recorded for it. Return is pressed only while that text is exactly the text sent in and the `@name`s Messages made mentions of are exactly the ones the composer marked, in order. One more, one fewer, or another one sends nothing, and the text is taken out again. A body that ends with a marked name goes in with a space after it, so that mention too is made, and read, before Return; a name Messages would make a mention of only on sending is counted as one, so an unmarked name ending the text sends nothing either.

**The field is the conversation's own.** It is found in the window of the bubble Messages highlighted for the link, not as the first such field of any window, so a second Messages window never takes the text.

Consequences:

- **Not queued, like a reply.** It runs at once, takes a few seconds, has no operation to retry, and reaches the timeline through the usual sync, where it reads as the names, not the `@name`s.
- **Accessibility, not Automation,** is what a message with a mention needs.
- **Messages decides whom a name means,** as when it is typed there; Supermessage checks which names became mentions, not to which address. The composer marks only a name one member has, so the two agree on who that is.
- **Messages decides the service,** as for anything typed in that conversation; the queue's choice of chat does not apply.
- **A draft of text Messages itself held in that field is put back** after the send, as typed, once the field has stayed empty for half a second, so that no Return still on its way sends it. A field holding a file is not written to: the send is refused.
- **Files go as before,** each queued as a message of its own before the text is sent; the queue can deliver one after it, as with a reply.
- **A New Message's first message mentions no one:** its field is read the same way with no mention expected, so text Messages would make a mention of is not sent there. An edit is as it was: its editor is not read for mentions.
- **It rests on Messages' interface and its attribute names,** which no documentation promises; `mentions_people_in_a_real_message` (ignored) drives it, a refused mention included.

### Alternatives

- **Queue it and send by AppleScript:** no mention is made.
- **Check the address of each mention:** Messages shows none for a name the text ends with, and a person Contacts knows under two addresses could be mentioned by either; which names became mentions is what the composer showed.
- **Send whatever Messages makes of the text:** a name it does not recognise would go out as `@name` text the composer showed as a mention, and one it recognises unmarked would mention someone unasked.
- **A rich-text composer holding mentions as objects:** the mention is still made by Messages from `@name` text; the objects would add state to keep in step with it.
- **Messages' private frameworks:** closed to an app that is not Apple's.
