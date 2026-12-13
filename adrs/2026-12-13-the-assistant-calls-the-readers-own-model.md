Description: The assistant is an agent loop that runs on the Mac, keeps its context there, and calls the model the reader chooses, at any HTTPS service that speaks OpenAI's Chat Completions, with the reader's own API key. Supermessage runs no server, and has no account, billing, or lock.

Date: 2026-12-13

# The assistant calls the reader's own model

## Orientation

Supermessage is an open-source desktop client. Its assistant must work for anyone who builds or downloads it, without an account with us and without a server of ours in the path.

Requirements:

- The assistant sees complete context on every turn, including everything it read through its tools.
- A reader can use the model and service they already pay for or trust, and change it without a release.
- Message content goes to that service and nowhere else, only after the reader asks something, and only over HTTPS.
- The client holds no credential of ours.

Non-goals: a model running on the Mac or on another machine of the reader's (a local server); providers' own protocols beside Chat Completions; an agent that runs anywhere but the Mac; AI-written drafts; embeddings. Each gets its own ADR.

## Context

An earlier design relayed each model step through a hosted service of ours, which signed readers in, metered the cost, and billed for it. That made a server, an account, and a subscription prerequisites of an open-source client, and put a lock screen in front of a local app. The client is the product here; the relay and everything that served it are removed.

## Design

### The Mac is the harness

The loop is the one coding agents use. `sm-assistant` stores the whole transcript (the reader's messages, the model's text, every tool call, every tool result) in the local database and sends the context with each step. One request is one model step: the Mac sends the context, the service streams back text and tool calls, the Mac runs the tools against the local index, and sends the next step. Every tool runs on the Mac, because the messages are there.

The prompt, each tool's description, and each tool's input schema live in `sm-assistant`, so the client and what the model is told cannot disagree. A tool input's schema is generated from its Rust type.

When the context nears what a model holds, the Mac asks the model for a summary and continues from it. The whole chat stays visible; only what is sent shrinks.

### One protocol: Chat Completions

`sm-model-api` speaks OpenAI's Chat Completions, streamed, with tools. OpenAI, Anthropic, Google Gemini, OpenRouter, Groq, DeepSeek, and most other hosted services offer it, so one client reaches all of them; the reader names the base URL, the model, and the key. The client reads the parts services agree on (`content`, `tool_calls`, `finish_reason`, `usage`) and tolerates what they do differently: a `stop` after a tool call, a call with no id, thinking sent beside the text or before it in `<think>` tags, an error sent as a chunk.

### The reader's key

The base URL and model are stored in the local database. The key is stored in the Keychain and never returned to the webview, written to the database, or logged. Only HTTPS endpoints are accepted, so the key and the messages never travel in the clear. Delete Local Data forgets the key with the model it belongs to.

### What the reader sees

The Assistant's chat is a row among the conversations whether or not a model is chosen; with none, it says to choose one in Settings and leads there. Settings → Assistant offers the common services, which fill in their base URL, and Other. The chat shows the reader's messages and the assistant's answers; what the assistant read to answer, and so sent, is kept with the chat on the Mac, and an answer's citations open the messages it used. Nothing is sent in the background.

### Laws kept

- **AI never sends.** The assistant reads; it writes nothing into a conversation.
- **One egress point for content.** Only the assistant's model step carries message content off the Mac, and only to the endpoint the reader chose.
- **No server of ours.** The other network traffic is update checks and content-free crash reports.

## Rulings

- **Rejected: a hosted relay with accounts and billing.** It puts a server, a sign-in, and a subscription in front of an open-source client, and its message traffic through a third party the reader did not choose.
- **Rejected: each provider's own API (Anthropic Messages, Gemini, and so on) beside Chat Completions.** The major services offer Chat Completions; one protocol is one client to test and secure. A provider's own API can be added behind the same `Message` and `Event` types when it offers something the compatible one lacks.
- **Rejected for now: local servers (Ollama, LM Studio) over plain HTTP.** Accepting HTTP to localhost is a second security posture to explain and keep. The first open-source release supports hosted services over HTTPS only.
- **Rejected: the key in the database.** The database is protected only by FileVault and file permissions; the Keychain is where macOS keeps secrets.
- **Rejected: an output limit on each step.** Services disagree on its name (`max_tokens`, `max_completion_tokens`) and refuse the other one; each service's default applies.
- **Rejected: a line in the chat for every tool call.** The reader asked a question and gets its answer, as from a person; what was read stays on the Mac, and the answer's citations lead to it.
- **Rejected: approving each tool call, or one search with a preview.** The first makes every question several confirmations; the second cannot follow up on what it finds.
- **Removed: plan suggestions and Calendar.** A detector that offered the plans messages make as Calendar events was switched off and is removed with its EventKit access; a later design starts from its own ADR.
