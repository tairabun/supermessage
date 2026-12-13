Description: An edit of one of the reader's own messages is typed in the message's bubble in Supermessage, then sent in one step through Messages.app's own editor in the background, so Messages is never left waiting in an editor nobody sees.

Date: 2026-11-26

# Edits finish in the background

## Orientation

Messages offers `Edit` in the menu of the reader's own recent messages, and the message menu lists what Messages offers ([message actions ADR](2026-11-20-message-actions-through-messages-ui.md)). Choosing it performed the action like a tapback. Nothing happened in Supermessage, and Messages, hidden ([hidden Messages ADR](2026-11-23-messages-stays-hidden.md)), was left with the message open in its editor.

Requirements:

1. The new text is typed in Supermessage, in the message's own bubble; nothing of Messages is seen.
2. What arrives is what Messages itself would have sent: an edit of that message, marked Edited everywhere.
3. An edit never changes another message, never sends anything else, and never leaves Messages in its editor.

## Context

On macOS 26.5, with Messages in the background:

- A bubble's `Edit` action lifts the bubble out of the transcript: the message's row loses its children, and beside the transcript, in the same group, come a button described Cancel edit, a bubble (`Sticker`) whose one child is a text field holding the message's text, and a button described Send edit. The field has Messages' keyboard focus and takes an `AXValue`.
- Pressing Send edit reports success and does nothing. Return posted to Messages' process sends the edit, even at once after the text is set, and Escape cancels it; pressing Cancel edit cancels it too.
- After a Return that sent the edit, the keyboard focus is in the field under the transcript within a tenth of a second, while the editor stays in the window about half a second more, still holding the new text. After Escape it stays as long, no longer holding the new text.
- The edit is in `chat.db` (`date_edited`, `message_summary_info`) a moment later.
- Hidden, or not running, Messages does all of this once its window is shown behind the frontmost one, as for a tapback; the editor, unlike the emoji picker, is inside its window.

## Design

Editing is a message action of `messages_automation`, started as every action is, from the one bubble Messages highlights for the message's GUID, under the same lock and behind the frontmost window.

The reader types in Supermessage: Edit turns the message's bubble into a field, and Messages is not touched until the edit is sent. Then, in one call, `Edit` is performed, the editor must hold the bubble's own text, the new text replaces it, and Return is posted while the editor's field has the focus and holds exactly the new text, by the loop that sends a reply ([background replies ADR](2026-11-22-replies-and-emoji-tapbacks-in-the-background.md)). The editor gone is how Messages shows the edit sent. An editor still open at the end, or found open by a later action, is closed with Escape.

Consequences:

- **An edit is not queued.** It runs at once, takes one to three seconds, and reaches the timeline through the usual `chat.db` sync, like a reply.
- **Return is tied to the focus, not only to the text.** An editor that has just sent its edit still holds the new text, but the focus is already in Messages' main field, where a second Return would send a draft the reader left in Messages.
- **`Edit` is never performed alone.** `perform_message_action` refuses it; only `edit` performs it, and always finishes or cancels.
- **Messages decides what can be edited:** its own rules (the reader's iMessages, for fifteen minutes, five times) apply, and a message it no longer offers `Edit` for fails as `Unavailable`.
- **Names are English**, as for the other actions.

### Alternatives

- **Perform `Edit` when the menu item is chosen and mirror Messages' editor:** Messages would sit in its editor for as long as the reader types, any other action in between would have to cancel it, and a reader who walks away leaves it there.
- **Press Send edit:** it does nothing.
- **Return while the editor holds the new text, whatever has the focus:** risks a Return in Messages' main field.
- **Keep handing off to Messages:** fails requirement 1.
