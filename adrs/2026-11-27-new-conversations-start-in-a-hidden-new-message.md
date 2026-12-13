Description: A conversation with people the reader has none with yet, one person or a group of up to 31, is started from Supermessage's own New Message by sending its first message through Messages.app's New Message in the background, after Messages is seen to address exactly those people.

Date: 2026-11-27

# New conversations start in a hidden New Message

## Orientation

Supermessage sent only into conversations `chat.db` already holds: a send resolves its conversation's chat ([sending](../specs/systems/sending/README.md)). Starting a conversation, above all a group, meant opening Messages.

Requirements:

1. The reader picks people (contacts by name, phone numbers, email addresses; up to 31, 32 with the reader, as in Messages) and writes the first message in Supermessage; nothing of Messages is seen ([hidden Messages ADR](2026-11-23-messages-stays-hidden.md)).
2. People who already have a conversation get the message there, as Messages does, and no duplicate is made.
3. It never sends to anyone not chosen, never sends twice, and never reports a send that did not happen.

## Context

On macOS 26.5:

- Messages' scripting dictionary declares a chat's participants as settable "at time of creation", but `make new chat with properties {participants: …}` fails: with a list, "Can't make {…} into type participant" (-1700); with one participant, "AppleEvent handler failed" (-10000). `send` to a `participant` reaches one person only.
- `open -g -j "sms://open?addresses=<a>,<b>"` (each address percent-encoded, `+` as `%2B` and `@` as `%40`) opens a New Message hidden, as a message link does: a field identified `To:`, beside it one `AXPopUpButton` per recipient described "Name, address" (or "address, Not registered"), a line naming the service ("Text Message • SMS"), and the field `messageBodyField`, focused and empty, which takes an `AXValue`. Nothing is sent until Return.
- For a single address that already has a chat, the same link opens that conversation instead, with no `To:` field.
- Contacts often hold a number without its country code ("(510) 693-1101") where `chat.db` holds "+15106931101".

## Design

**Supermessage's own New Message.** ⌘N, or the button at the left of the conversation header, shows a To: field over a message field in place of the conversation. Suggestions come from every address in Contacts and every participant the store knows; a number or address can be typed. 31 people at most.

**An existing conversation first.** Sending asks the store for the conversation those people already have (`conversation_with`, matching addresses as Contacts does, so a national number finds its international chat): the one-to-one of one person, or a group of exactly them. When there is one, the message goes through the ordinary send queue and that conversation is shown.

**Otherwise Messages' New Message, hidden.** `start_conversation` opens the link under the actions' lock, behind the frontmost window as every action is, and waits until Messages shows exactly the chosen recipients, each matched once, and the service line, unchanged for 1.5 s, since Messages decides iMessage or text as it resolves them. It then sets the body and posts Return by the loop a reply uses, pressing only while the New Message still shows those recipients with its focused field holding exactly the body; the field emptying is the send. A New Message showing anyone else, or no New Message at all (Messages showing an existing chat), sends nothing.

**Opened while the message is written.** That link and wait take Messages about 2 s, of which 1.5 s is the wait, and the wait cannot be shortened: for an address it has not seen, Messages names iMessage for its first 0.2 to 0.3 s and only then the service it will send by. So Supermessage's New Message has Messages open its own, hidden, as soon as the message field takes focus (`prepare_conversation`), and the send finds it waiting: when Messages still shows what it did at the end of that wait, the text goes in at once, about 0.2 s after Return. Supermessage shows the message as sent the moment Return is pressed, as it does any send, and its conversation as soon as the store holds it.

Consequences:

- **Not queued, like a reply.** The call returns once Messages took the message (or `reply_unconfirmed` when it may have), and the new conversation reaches the sidebar through import; the client waits for it, up to a minute, and shows it.
- **Messages may be left on a New Message nobody sent from.** People chosen and then given up leave Messages, hidden, showing an empty New Message to them, as a send that failed does; the next message Messages opens replaces it.
- **Accessibility, not Automation,** is what a new conversation needs; a send into an existing one still needs Automation.
- **Text only.** The first message has no files; once the conversation exists, its composer attaches them.
- **Messages decides the service and the group.** A group with someone not on iMessage goes as a text group, as from Messages itself.
- **A single person Messages already has a chat with, but the store matched no conversation for, is refused** (`action_unavailable`), since nothing then shows who Messages would send to.
- **It rests on Messages' interface,** which no documentation promises; `starts_a_real_conversation` (ignored) drives it, and `SM_DRY=1` stops before Return.

### Alternatives

- **AppleScript `make new chat`:** fails, above.
- **`send` to each participant:** one-to-one messages, not a group.
- **The link's own `body=`:** the body would pass through a URL and still need Return; setting the field reuses the checked loop.
- **Queue it as an operation:** an operation is matched by its conversation's key, which a group does not have until Messages makes it.
