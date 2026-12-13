Description: A tapback is drawn on its bubble the moment the reader leaves it, ahead of Messages.app leaving it and the store reading it back, and one of Messages' recent emoji is left by the bubble's own action instead of through the emoji picker.

Date: 2026-11-28

# A tapback shows before Messages leaves it

## Orientation

An emoji shortcut, the emoji picker, and the message menu each leave a tapback by a run through Messages.app ([background replies ADR](2026-11-22-replies-and-emoji-tapbacks-in-the-background.md)), and the bubble showed it only once that run had ended, `chat.db` held the row, and the store had read it back. The reader pressed ⌃⌘1 and looked at an unchanged bubble for a second at best, and for three or more when Messages was not running. In Messages a tapback is on the bubble as it is chosen.

Requirements:

1. A tapback is on its bubble in the frame it is left, however long Messages takes.
2. What the bubble shows ends as what Messages did: a tapback Messages did not leave does not stay.
3. Leaving an emoji never takes it off.

## Context

Measured on macOS 26.5 on 2026-11-28, by timing each step of `tapback_emoji` on a message with a bubble of text in the conversation Messages last showed, and watching `chat.db` for the row:

- With Messages running hidden, the row is in `chat.db` 0.63 to 0.81 s after the call starts and the call returns at 0.73 to 0.90 s: 0.11 s to show the window behind the frontmost one, 0.1 s for the link and its highlight, 0.3 to 0.8 s for the picker to open and its emoji to be found and pressed (the picker's buttons are walked in order, so an emoji further down takes longer), and 0.07 s to hide.
- With Messages not running, the row is there after 3.0 s: 1.25 s for Messages to start and have a window, and a second for its picker's first opening.
- The store then reads the change within 250 ms, its watcher's interval, and the timeline reads its pages again. The two tapbacks the installed app logged that day took 0.87 s and 3.85 s from the command to the store's event.
- A bubble's actions list Messages' recent emoji, five of them, each named by the emoji, in an order that changes with use. Performing one leaves that tapback with no picker: the row is there 0.29 to 0.34 s after the call starts, and the call returns at 0.37 to 0.43 s. Performed on a bubble that has that emoji from the reader, it takes the tapback off instead (`chat.db` gets a removal), as `Heart` performed twice does. The same emoji pressed in the picker on such a bubble changes nothing.
- A bubble's `AXDescription` words each tapback on it between its text and its time ("You reacted with 🔥"), and names one just left within 30 ms of the action.

## Design

**Shown at once.** The timeline draws the tapback on the bubble as the reader leaves it, as their own reaction in place of the one the store holds, and only then asks Messages. It keeps drawing it, whatever the store holds for the reader on that message, until ten seconds after Messages has answered, by when the store holds the tapback itself; from the render that brings the store's, the store's is what is drawn, and nothing moves. A tapback Messages did not leave is taken off at once, with the failure's line under the timeline. A later tapback on the same message takes the place of the one before, so of two left one after the other only the second shows, while Messages still leaves each in turn. What is drawn is what Messages will do: an emoji the message already has from the reader changes nothing, and a tapback of the menu that the message already has is taken off.

**A recent emoji by the bubble's own action.** `tapback_emoji` performs the bubble's action named by the emoji when Messages lists one, the emoji starts with no letter (Messages' other actions do), and the bubble's description has no such emoji in any skin tone, so the action cannot be the one that takes it off. The description naming the emoji then shows it was left. In every other case, and when the description does not name it within three seconds, the emoji goes through the picker as before, which leaves it or leaves it on.

Consequences:

- **A tapback can show and then go.** When Messages does not leave it, the bubble loses it up to five seconds later, with the reason under the timeline.
- **The emoji is drawn as chosen, for up to ten seconds after Messages has answered.** Messages leaves a hand in the skin tone chosen in its picker, and a tapback can be changed from another device in that time: the store's then shows late.
- **Only recent emoji skip the picker.** An emoji's first use goes through it and makes it recent; so does one whose message has that emoji in its text, or from anyone as a tapback.
- **Messages still takes its time.** A run is 0.4 to 0.9 s with Messages running, and 3 s through the picker when Messages has to start; by the bubble's own action that start was not timed, and the steps of the timed one add up to about 2 s. Meanwhile the tapback already shows, and each run still waits for the one before.
- **It rests on Messages wording every tapback in a bubble's description.** Where it did not, the action would take the reader's own tapback off, the description would not name it, and the picker would then leave it again.

### Alternatives

- **Only make the run faster:** it cannot be faster than Messages opening the message, 0.3 s, and the store reading it back (requirement 1).
- **Start Messages with Supermessage, so no run finds it not running:** puts Messages in the Dock for a reader who never acts on a message, and with the tapback shown at once the start is no longer waited for.
- **Write the tapback into the timeline's cached pages:** any read of the pages before Messages is done, as for a message that arrives, would take it off again, and a thread holds its own copy.
- **Stop drawing it when the command returns:** the store has not read the row yet, so the bubble would lose it for a moment.
- **Stop drawing it at the store's first change to the message's reactions:** of two tapbacks left one after the other, the first would show again for the moment between the store reading it and reading the second, as it did in WebKit.
- **Perform the emoji's own action whenever Messages lists one:** takes the tapback off a message that has it (requirement 3).
- **Ask the store whether the message has the emoji:** the store is behind `chat.db` by its watcher's interval, so the same shortcut pressed twice would take the tapback off.
