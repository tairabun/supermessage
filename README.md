# Supermessage

A fast, keyboard-first Mac client for Apple Messages, built around search you can trust.

Supermessage reads the Messages history already on your Mac, keeps its own index of it, and lets you find any message, link, or attachment in milliseconds. You can read, reply, react, edit, and start conversations without leaving the keyboard. Sending goes through Messages.app itself, so your Apple account, iMessage, and SMS work as they always do.

Everything runs on your Mac. There is no Supermessage account and no Supermessage server.

<p align="center">
  <img src="docs/screenshots/conversation.png" alt="Supermessage showing a group conversation with tapbacks, a threaded reply, and link previews" width="900">
</p>

## Features

- **Search** across every conversation, with filters (`from:`, `in:`, `after:`, `before:`, `has:link`, `domain:`), typo tolerance, and a jump straight to the message in context.
- **A Messages-style window**: conversations, tabs, threads, tapbacks, replies, mentions, edits, attachments, and links.
- **Keyboard shortcuts for everything**, all customizable, plus a command list (⌘K).
- **An optional AI assistant** (⇧⌘K) that answers questions about your messages and cites the ones it used. It runs on the model you choose (see below).

## Screenshots

**Search** with filters, and each result shown in its conversation:

<img src="docs/screenshots/search.png" alt="Search for 'from:Maya friday' with a From Maya Chen filter, two results, and the selected message in context" width="900">

**The assistant** answers from your messages and cites the ones it read:

<img src="docs/screenshots/assistant.png" alt="The assistant answering two questions about a trip, with a citation after each fact" width="900">

**The command list** (⌘K) finds any command and shows its shortcut:

<img src="docs/screenshots/commands.png" alt="The command list open over a conversation" width="900">

The people and messages in these screenshots are made up.

## Requirements

- macOS 15 Sequoia or later, with Messages set up.
- To build: the Rust toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml) (installed automatically by `rustup`), Node.js 22 or later, and pnpm 10.

## Build and run

```sh
cd client
pnpm install
pnpm tauri dev        # run a development build
pnpm tauri build      # build Supermessage.app and a .dmg
```

On first launch, Supermessage walks you through the permissions it uses:

| Permission | Why |
| --- | --- |
| Full Disk Access | To read your Messages history (`~/Library/Messages/chat.db`). It is only ever read, never written. |
| Contacts (optional) | To show names and photos. |
| Automation of Messages | To send messages through Messages.app. |
| Accessibility | For tapbacks, replies, edits, and new conversations, which Messages only offers through its own interface. |

## The assistant

The assistant works with any service that offers an **OpenAI-compatible Chat Completions API over HTTPS**, using your own API key: OpenAI, Anthropic, Google Gemini, OpenRouter, Groq, DeepSeek, and many others.

1. Open **Settings → Assistant** (⌘,).
2. Choose a service, or **Other**, and enter its base URL (for example `https://api.openai.com/v1`).
3. Enter the model's name at that service and your API key, then **Save**.

Your key is stored in the macOS Keychain and is never shown again. When you ask a question, the assistant searches and reads your messages on your Mac. What it reads to answer is sent, with your question, to the service you chose, and nowhere else. Nothing is sent until you ask, and nothing is sent in the background. What that service does with the data is governed by your agreement with it. The chat itself is stored only on your Mac.

## Privacy

- Your messages, contacts, searches, and Supermessage's index stay on your Mac. The only exception is the assistant, as described above.
- Supermessage never writes to Apple's Messages database.
- Crash reports, when a build includes a Sentry DSN (`SUPERMESSAGE_SENTRY_DSN` at build time), carry no message content, contacts, or URLs. They are on by default and can be turned off in Settings. A build without the variable sends none.
- **Settings → Delete Local Data** removes everything Supermessage stores, including the assistant's API key. Your messages in Messages and iCloud are untouched.

## Repository

| Path | What it is |
| --- | --- |
| [`core/`](core) | The Rust core: one crate per domain, integration, and shared piece |
| [`client/`](client) | The React and TypeScript UI, and the Tauri shell (`client/src-tauri`) |
| [`specs/`](specs) | The specification of each system, the source of truth for behavior |
| [`adrs/`](adrs) | Architecture decision records |
| [`docs/architecture.md`](docs/architecture.md) | The v1 design |

Start with [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md). [`AGENTS.md`](AGENTS.md) maps each part of the source to the spec that governs it. Changes are made specs first: a change in behavior updates its system's spec in the same pull request.

### Checks

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd client && pnpm typecheck && pnpm test
```

## License

Supermessage is licensed under the [GNU General Public License v3.0 or later](LICENSE) (`GPL-3.0-or-later`).

Supermessage is not affiliated with or endorsed by Apple. Messages, iMessage, and macOS are trademarks of Apple Inc.
