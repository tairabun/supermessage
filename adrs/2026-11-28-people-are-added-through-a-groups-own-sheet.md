Description: People are added to a group from Supermessage's own Add People, one at a time through the Add sheet of the group's details in Messages.app, in the background, after Messages is seen to offer exactly that person by iMessage; from a conversation with one person, Add People starts a New Message to that person instead.

Date: 2026-11-28

# People are added through a group's own sheet

## Orientation

Supermessage started conversations ([new conversations ADR](2026-11-27-new-conversations-start-in-a-hidden-new-message.md)) but could not change who is in one: adding someone to a group meant opening Messages.

Requirements:

1. One shortcut adds people to the conversation shown, and what is typed right after it is their names; nothing of Messages is seen ([hidden Messages ADR](2026-11-23-messages-stays-hidden.md)).
2. It works from a conversation with one person too, where the result is a group of that person and whoever is added.
3. Nobody but the people chosen is added, to no group but the one shown, and an addition that did not happen is never reported.

## Context

On macOS 26.5:

- Messages' scripting dictionary has `send`, `login`, and `logout` ([hidden Messages ADR](2026-11-23-messages-stays-hidden.md)): nothing that adds someone to a chat, and no link is known that does. The details of a group (the panel its title over the transcript shows and hides, headed `DetailsHeaderTitle`) list each member as a button identified `AvatarView-GroupParticipant`, followed by a button described "Add"; an SMS group's and an RCS group's do too. The details of a conversation with one person list no members and have no Add.
- Add opens a sheet over the window: the recipients field of a New Message (`To:`), the button that shows Messages' contacts (`ComposeRecipientAddButton`), Cancel, and an Add that is disabled until the sheet holds a recipient. While it shows, the window lists nothing else.
- No key posted to Messages reaches the sheet: Return, Tab, and Escape do nothing there, and typing never arrives in the background. The field takes an `AXValue`, but Messages does not notice text set that way; a comma and the field's own actions change nothing, and `AXReplaceRangeWithText` is refused (tried on a New Message's field, which is the same one).
- Pressing the contacts button makes a recipient of the text in the field (an `AXPopUpButton` described "Name, address", as in a New Message) and opens a popover of contacts, which no window lists and which takes the keyboard focus from the field; pressing it again closes the popover. A second address set once a recipient is there replaces the recipient, and of two addresses set together only the first becomes one.
- With a recipient, the sheet names how it would be reached, beside it: "iMessage ￼ Encrypted" for an address on iMessage, "Text Message • SMS Not Encrypted" for one that is not, with Add enabled for both.

## Design

**One command, two ways.** `conversations.add_people` (⇧⌘A, and a button in the conversation's header) acts on the conversation shown. For a group it shows Add People, a dialog holding Messages' To: line, with the keyboard in its field. For a conversation with one person it shows Supermessage's New Message with that person already on its To: line and the keyboard after them; sending there finds the group those people already have or starts it, as any New Message does.

**A group's sheet, hidden.** Only a conversation whose chat is a group on iMessage is taken to Messages. `add_member` shows the group in Messages by one of its messages on iMessage, as every message action does, opens its details when they are closed, presses Add, sets the address in the sheet's field, and presses the contacts button to make a recipient of it and again to close the contacts. Once the sheet has shown exactly that one recipient and iMessage as its service, unchanged for 1.5 s, it presses the sheet's Add. The details showing again, with the sheet gone, is the person having been added. Details that were closed are closed again.

**One person a call.** The sheet takes one address by this route, so the dialog adds the people chosen one after another, each leaving its line once added; whoever is still there after a failure was not added.

Consequences:

- **Only people on iMessage, only to an iMessage group.** Anyone the sheet names another service for is refused before Add is pressed, and a group Messages sends texts to is refused before Messages is asked, though its details have an Add: what Messages does in either case was not found out, since finding out means pressing Add in a real group.
- **Not queued.** Like a reply, the call returns once Messages took it, `reply_unconfirmed` when Add was pressed and the sheet stayed; the new member reaches the timeline through import.
- **Messages' contacts show for a moment,** behind the frontmost window like everything else. The popover is 445 by 482 points and hangs from the sheet's button, so, by where it was measured in an 864 by 1084 window, in a Supermessage window under about 870 by 700 its edge would reach past the window for the fraction of a second it is open. With a larger window in front, a watcher of the screen saw nothing of Messages through a whole call.
- **Each person takes about five seconds,** most of it the wait that proves who the sheet shows.
- **The press of Add itself is untested:** adding someone tells everyone in a real group. `adds_a_real_member` with `SM_DRY=1` runs every step before it and cancels.
- **It rests on Messages' interface,** which no documentation promises, including the English labels "Add" and "Cancel".

### Alternatives

- **Type the name into Messages' sheet:** no key reaches it in the background.
- **Paste the address:** it would overwrite the reader's clipboard.
- **Choose in Messages' contacts popover:** only people in Contacts, found by walking a list of all of them.
- **Start a new group with everyone plus the new people:** that is another conversation, with none of the group's history; it is what a conversation with one person gets because Messages has nothing else for it.
- **Add several people in one sheet:** a second address replaces the first.
- **Accept whoever Messages will add:** adding someone by text to an iMessage group was not tried on a real group.
