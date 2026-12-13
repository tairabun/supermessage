Description: Messages.app is the only thing that can leave a tapback or send an inline reply, so Supermessage keeps driving it, but hidden: started hidden, shown only behind the frontmost window for the moment an action needs, and never offered an action that needs its own interface.

Date: 2026-11-23

# Messages stays hidden

## Orientation

Message actions run in Messages.app through its interface ([message actions ADR](2026-11-20-message-actions-through-messages-ui.md)), and replies and emoji tapbacks finish there "in the background" ([background replies ADR](2026-11-22-replies-and-emoji-tapbacks-in-the-background.md)). In the background still meant in sight: opening a message's menu started Messages when it was not running, and its window appeared on the desktop; a reply flashed Messages' context menu over every window; four menu items brought Messages forward on purpose. To the reader, Supermessage kept opening another app.

Requirements:

1. Nothing a reader does in Supermessage makes anything of Messages appear.
2. What arrives is still what Messages itself would have sent, and shows the same in both apps.
3. Messages a reader has opened themselves is left alone.

## Context

On macOS 26.5:

- Messages' scripting dictionary has `send`, `login`, and `logout`: no tapback and no reply. No other public interface offers either, so Messages' own interface stays the one way to do them.
- `open -g -j` starts Messages hidden. Hidden, it still opens a message by its `sms://open?message-guid=` link, highlights its bubble, and lists the bubble's actions, and it stays hidden doing so until its window has once been shown; from then on the link shows the window. Performing a tapback always does. Neither brings Messages forward.
- Messages running with its window closed opens a new one in view for a link, or on being opened again, hidden or not. Hidden, `Add Emoji as Tapback` reports success and opens no picker, a bubble's context menu does not open, and the Edit menu's Reply to Message… does nothing.
- A window shown without its app being brought forward (`NSRunningApplication.unhide`) lands right behind the frontmost app's front window. The emoji picker, a window of its own, lands there too, and so did the chooser of skin tones in the two runs watched, below the screen's bottom edge besides. A bubble's context menu shows over every window (window level 101).
- A hidden window takes a new `AXPosition` and `AXSize` and keeps them when shown, except one never shown since Messages started: it reports the new frame, then comes out in the frame Messages remembered. Its `AXSubrole` is `AXDialog` while hidden and `AXStandardWindow` once out. Messages' smallest window is 672 by 320.
- `messages://open?message-guid=<GUID>&overlay=1`, a link found in the system's own frameworks, opens that message's reply thread, hidden or shown, with no menu.
- A hidden window set to a frame off the screen was, when shown, moved back and made to fill the screen.

## Design

Messages is an engine the reader never sees.

**Started hidden.** Every link is opened with `open -g -j`, and onboarding's Automation step starts Messages the same way. Messages running with no window is opened again and hidden the moment it has one.

**Shown only behind the reader's window.** Reading a message's actions (what opening its menu does), a tapback, an emoji tapback, and a reply each need, or cause, Messages' window to show. Under the actions' lock, when Messages is hidden, its window is first given the frame of the frontmost window less 24 points on each edge, then Messages is shown, the frame is set again once the window is out (for the window never shown before), the action runs, Messages is hidden, and the window gets back the frame it had. The frontmost window is the one the reader acted in, Supermessage's, and Messages' smallest window fits inside Supermessage's smallest.

**A reply needs no menu.** The reply thread opens by its own link; the rest of a reply is as before.

**No action that needs Messages' interface.** Tapback Details…, Attach Sticker…, Forward…, and Delete… could only finish in Messages' own windows; they are neither listed nor performed.

Consequences:

- **Messages still runs.** It is in the Dock and the app switcher once Supermessage has needed it, hidden.
- **A flicker on the first call after Messages starts.** The window never shown before comes out in its remembered size, behind the frontmost window, and is tucked about a tenth of a second later. What of it is not behind Supermessage's window shows for that long, once per start of Messages.
- **A flicker when the reader had closed Messages' window.** The new window opens in its remembered frame, behind the frontmost window, for about a fifth of a second before Messages is hidden.
- **At Supermessage's smallest window the emoji picker can show.** Messages' picker is 470 points tall; in a window under about 520 tall its lower edge reaches past Supermessage's for the second a tapback with a new emoji takes.
- **Four menu items are gone** until Supermessage has an interface of its own for each.
- **It rests on how macOS orders windows,** which no documentation promises: behind the frontmost window on being shown. The ignored tests are run with a watcher of what of Messages is on screen.
- **A reader's own Messages still follows along.** Messages that is not hidden opens the message in the window the reader has out, as before.

### Alternatives

- **Send without Messages:** nothing public leaves a tapback or sends a reply; private frameworks are not something an app handed to others can rest on, and were not tried.
- **Do everything hidden:** a link and a tapback show the window by themselves, and the picker does not open hidden.
- **A menu that does not ask Messages:** opening it would never touch Messages, but it would lose Messages' recent emoji and offer items a message does not have.
- **Park the window off the screen:** shown, macOS brings it back and makes it fill the screen.
- **Keep the context menu for a reply:** it shows over everything.
- **⌘R for a reply:** answers the newest message.
- **Leave the window tucked instead of giving its frame back:** no flicker on the next start, but the reader's own Messages window would have moved.
- **Hand the four items off as before:** fails requirement 1.
