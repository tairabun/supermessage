Description: A reply and a tapback with any emoji are written and chosen in Supermessage, then finished in Messages.app in the background through its reply thread and emoji picker, so Messages never comes forward.

Date: 2026-11-22

# Replies and emoji tapbacks finish in the background

## Orientation

The message menu ([message actions ADR](2026-11-20-message-actions-through-messages-ui.md)) handed two of its items to Messages' own interface: Add Emoji as Tapback opened Messages' emoji picker and Reply… was meant to open its reply field, each with Messages brought forward. Both are things a reader does many times a day, and each took them out of Supermessage.

Requirements:

1. The emoji is chosen, and the reply written, in Supermessage; Messages stays behind.
2. What arrives is what Messages itself would have sent: a tapback, and an inline reply in the message's thread.
3. A reply is never typed into another message's thread, and never sent twice.

## Context

On macOS 26.5, with Messages in the background:

- A bubble's `Add Emoji as Tapback` action opens Messages' emoji picker as a popover that takes Messages' keyboard focus. Every emoji in it is an `AXButton` whose `AXDescription` is the emoji, in the skin tone chosen there; pressing one leaves the tapback and closes the picker. Escape closes the picker, and a second Escape the tapback overlay under it.
- A bubble's `Reply…` action reports success and does nothing, in front or behind. The same item of the bubble's context menu (`AXShowMenu`; the `AXMenu` sits beside the window's content) opens the reply thread. A thread's transcript starts with the button that dismisses it, then the message it answers, and the text field under it takes an `AXValue`.
- Messages takes Return and Escape posted to its process (`CGEventPostToPid`), but no typed characters, and it has no send button. It ignores a key while what it shows is still opening.
- ⌘R (Reply to Message…) answers the newest message, whichever bubble is highlighted.
- A bubble's `AXDescription` words its reactions differently in the conversation and in its thread; its text does not differ.

## Design

Both are message actions of `messages_automation`: they start as every action does, from the one bubble Messages highlights for the message's GUID, and run under the same lock.

A tapback with an emoji performs `Add Emoji as Tapback`, then presses that emoji's button in the picker, compared without presentation selectors or skin tones; one of Messages' recent emoji is left by the bubble's own action instead, with no picker ([shown-at-once ADR](2026-11-28-a-tapback-shows-before-messages-leaves-it.md)). Supermessage draws its own picker from a list in the client (emojibase), without the emoji Messages' picker does not offer.

A reply shows the bubble's context menu and presses its Reply… the moment it shows, waits for a thread whose first bubble has this bubble's text, puts the reply in its field, and presses Return until the field is empty, which is how Messages shows it sent. Only then does the call succeed; text that was not sent is removed. A message that itself answers one is answered as the message that began its thread: Messages opens the thread from that message whichever of its messages was asked for, and puts the reply in the same thread either way, so the composer sends that message's GUID. Whatever is left over the transcript (thread, overlay, picker) is closed with Escape until the transcript stays uncovered, after a reply, after an emoji the picker lacks, and before any later action.

Consequences:

- **A reply is not queued.** It runs at once, takes two to three seconds, and answers only once Messages took the text, so it needs Accessibility, not Automation, shows no bubble before its message arrives, and reaches the timeline through the usual `chat.db` sync.
- **Messages' context menu shows for about a tenth of a second,** wherever its window is.
- **The picker's list can drift from Messages'.** An emoji Messages does not list fails as `Unavailable` and leaves nothing behind.
- **Names are English.** `Add Emoji as Tapback` and `Reply…` are matched as Messages names them, as the menu's tapbacks already are.

### Alternatives

- **Keep handing off to Messages:** fails requirement 1, and Reply… never opened the reply field.
- **Send the reply as a plain message through AppleScript:** it is not a reply in Messages (requirement 2).
- **⌘R:** answers only the newest message.
- **Type the reply with key events:** Messages takes no typing in the background, and typing lands wherever its focus is.
- **Compare the thread's first bubble by its whole description:** fails for any message with a reaction.
- **Take a thread that holds the bubble anywhere, for a message that itself answers one:** for about a tenth of a second after the thread's link, Messages lists a transcript that starts with a button and still holds the conversation's rows, so a bubble that is not its first is found there before the thread shows.
- **Read the emoji from Messages' picker:** opens it on a message before the reader has chosen anything, and takes about a second each time.
