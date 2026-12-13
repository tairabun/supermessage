Description: A file dropped or pasted into a conversation is copied into the user's temporary directory and sent from there by Messages' own `send`, one message and one queued operation per file, because Messages delivers a file only from where it can read it and reports success either way.

Date: 2026-11-25

# Files are sent from a staged copy

## Orientation

Supermessage sent text only; a file meant going to Messages.app ([MVP scope ADR](2026-11-17-mvp-scope-and-ai-readiness.md)). A beta tester could not paste a picture into a conversation (SUP-14), and nothing could be dropped onto one.

Requirements:

1. A file dropped on the window, or a picture or file pasted, is shown above the field, can be removed, and is sent with the next send.
2. A sent file keeps every promise a sent text has: persisted before acting, never sent twice, never shown as delivered before it is imported ([sending](../specs/systems/sending/README.md)).
3. Nothing under `~/Library/Messages` is written, and the file where the user keeps it is never touched.

## Context

On macOS 26.5, sending one small file into a conversation with oneself by `osascript`, `tell application "Messages" to send … to chat id …`:

| Handed to `send` | From | `osascript` | What `chat.db` then held |
| --- | --- | --- | --- |
| `POSIX file <path>` | `~/Library/Application Support/<identifier>/…` | exit 0 | a sent message with no attachment row: an empty bubble |
| `(POSIX file <path>) as alias` | the same | exit 0 | the attachment, in place, `transfer_state` 6, and the message with `error` 25: Not Delivered |
| `(POSIX file <path>) as alias` | the user's temporary directory (`$TMPDIR`) | exit 0 | the message sent and delivered, its attachment copied into `~/Library/Messages/Attachments/…` under the staged file's name (`transfer_name`) |

- `send` answers before the transfer, so its result says nothing about delivery; only `chat.db` does.
- Messages copies what it sends into its own store, but after its rows are written: for a 1.5 MB file the message and its attachment were in `chat.db`, still pointing at the staged file, 6 ms before the attachment pointed at Messages' copy.
- `transfer_name` is the file's name in Unicode's decomposed form, whatever form the staged file's name had (`é` arrives as `e` and a combining accent).
- `fs::copy` carries a file's flags along; a copy of a file locked in Finder cannot be removed.
- A path that names no file fails the coercion to `alias` (-1700) before anything is sent.
- A webview is told the paths of files dropped on it (Tauri's drag-and-drop event) but only the contents of what is pasted.

## Design

**One file, one message, one operation.** Messages' `send` takes one text or one file, so a file is a message of its own. Each file is one row of the send queue with an empty body and the path of its staged copy, and goes through the same states as a text. A send with files queues each file, then the text.

**Staged in the temporary directory.** Dropping or pasting copies the file's contents to `<temporary directory>/<identifier>/outgoing/<the library's data directory>/<operation id>/<file name>`: the one place tried that Messages delivers from without writing under `~/Library/Messages`. The copy also means a file moved or deleted after it was attached is still sent, and a pasted picture, which has no file, gets one. The id is the composer's, one per file, and becomes the operation's, so attaching and sending a file twice is still one send.

**Observed by name.** A file's operation is `observed` when a message from the user with no text and exactly that one attachment, by name compared composed, is imported inside its window; identical files match in order, as identical texts do.

**The copy outlasts the send.** Messages may still be reading a copy whose message is already imported, so nothing removes a sent file's copy while the app runs. A copy goes when its file leaves the field unsent, and at startup when no operation that is neither `observed` nor `dismissed` holds it. Each library has a staging directory of its own, so a second copy of the app, on another home directory, clears nothing of the first's. An operation whose copy is gone fails without Messages being asked, since Messages would not say so.

**The webview may show staged files.** The asset protocol's scope gains the staging directory, so a picture shows as itself above the field and, on its way, in the timeline.

Consequences:

- **A send with files is several messages.** They arrive in order, the files first.
- **A file cannot be part of an inline reply.** With a message being answered, files go unthreaded and the text is the reply.
- **Sent files stay in the temporary directory until the next start,** or until macOS clears them.
- **Two files of one name are told apart only by order.** If the first is never sent and ends `unknown`, and a second of the same name is sent within its five minutes, the second's message is taken as the first's, and the second ends `unknown` offering a retry: what identical texts do. Size is no help; Messages re-encoded a 177-byte picture to 326 bytes.
- **A file Messages renames is never observed.** Its operation ends `unknown` after 60 s, to inspect, though the message is in the timeline.
- **The temporary directory is the system's.** macOS clears what is unused there for days; a `failed` or `unknown` file left that long can no longer be retried.
- **It rests on where Messages can read,** which no documentation promises. `sends_a_real_file` is the check to run on each supported macOS.

### Alternatives

- **Hand Messages the file where it is:** delivers from nowhere tried but the temporary directory, and success is reported regardless; a file moved before its turn in the queue would be lost.
- **Stage under `~/Library/Messages/Attachments`,** as other clients of Messages' scripting do: fails requirement 3.
- **One operation for a send's text and files together:** a send that half happened would have no honest state.
- **Read the clipboard in Rust for a paste:** needs AppKit's pasteboard for what the webview already hands over; pasted contents are staged in 4 MiB calls instead.
- **Remove the copy once its message is observed:** Messages may not have taken its own copy yet.
- **Keep the asset scope, show pictures as `data:` URLs:** a dropped file's contents would have to cross to the webview and stay in memory.
