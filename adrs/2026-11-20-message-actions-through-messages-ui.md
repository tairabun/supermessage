Description: A message's own actions (tapbacks, Reply…, Forward…, Delete…) run in Messages.app through Accessibility: Messages opens the message by its link and highlights its bubble, whose named actions are its menu.

Date: 2026-11-20

# Message actions through Messages' interface

## Orientation

Selecting a message in the timeline and pressing Return opens the menu Messages.app shows for that message: six tapbacks, recent emoji, then Tapback Details…, Reply…, Attach Sticker…, Forward…, Copy, Delete…, and Show Times. Supermessage must not write to `chat.db`, and Messages' AppleScript dictionary only sends text, so none of the actions that change a message can go through either.

Requirements:

1. Act on exactly the message the reader chose, never a neighbor.
2. Never write to Apple's Messages database.
3. Keep Supermessage in front for an action that finishes at once (a tapback).

## Context

On macOS 26, every bubble in Messages' transcript (`TranscriptCollectionView`) is an Accessibility element whose custom actions are its menu: `Name:Heart`, `Name:Thumbs up`, …, `Name:Reply…`, `Name:Delete…`, `Name:Show Times` (which becomes `Hide Times` while times show). Its recent emoji are actions too (`Name:🫡`), so the menu is read, not assumed. The element carries no message GUID, only its sender, text, and time in `AXDescription`, which are not unique. Opening `sms://open?message-guid=<GUID>` with `open -g` makes Messages show that message without coming forward, and it sets `AXSelected` on exactly that bubble for about a second.

## Design

The `messages_automation` integration (`src/actions.rs`, with the Accessibility calls in `src/accessibility.rs`) shows the message by its GUID, takes the one bubble Messages highlights, and reads or performs its named actions. One message is shown at a time (a process-wide lock), and each call first waits up to 2 s for an earlier highlight to fade, so a stale highlight is never taken for the new message; a highlight that never fades or a message that is never shown fails with `NotShown` and performs nothing. The GUID reaches the URL only after it is checked to be letters, digits, and hyphens. An action whose name ends in "…" opens Messages' own interface (the reply field, the forward sheet, the delete confirmation), so Messages is brought forward to finish it; a tapback completes in the background, and its reaction reaches the timeline through the usual `chat.db` sync.

Consequences:

- **A new permission.** Supermessage needs Accessibility (Privacy & Security → Accessibility), asked through `AXIsProcessTrustedWithOptions` when a message action is first refused for lack of it. Ad-hoc-signed local builds lose it on every rebuild, like Full Disk Access.
- **Messages navigates.** Opening a message switches Messages' window to its conversation, which can mark it read there.
- **An action takes up to about a second** when another message was shown just before (the highlight has to fade); a tapback chosen from a menu that has just read the actions waits for that menu's own highlight.
- **A macOS update can rename or move these elements.** Every failure is a typed error the UI explains; nothing guesses.

### Alternatives

- **Match the bubble by its description** (sender, text, time): ambiguous for repeated text in one minute, and wrong when two messages read the same. Rejected for requirement 1.
- **Open the conversation in Messages and leave every action there:** works without Accessibility, but the menu would only ever hand off, which the menu exists to avoid.
- **Private frameworks (IMCore):** need entitlements Apple does not grant to third parties and break the read-only and GPL distribution model.
