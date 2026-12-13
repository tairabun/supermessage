Description: The MVP ships local search and UI/UX with no AI; its core exposes the seams that make the assistant the next program.
Date: 2026-11-17

# MVP scope and AI readiness

## Orientation

The MVP proves one thing: finding and reading any message on this Mac is faster and more trustworthy than in Messages.app. AI features follow immediately after, so the MVP must not need rework to host them.

Goals: excellent search ([docs/architecture.md](../docs/architecture.md) §6) and UI/UX (§7). Non-goals for the MVP: AI, and any network traffic carrying message content.

## Context

The first draft of the v1 design deferred AI and kept all message content on the Mac. Supermessage is an open-source client, and an AI assistant is its next program. This ADR keeps the MVP fully local and records what the next program adds; [docs/architecture.md](../docs/architecture.md) states the result directly (§9).

## Design

### Seams the MVP builds, because the assistant will consume them

| Seam | Owner | MVP consumer | Assistant consumer |
| --- | --- | --- | --- |
| `retrieve(request)` and `page(session, offset)` → every ranked hit with stable message id and provenance, independent of any UI | search | Command-K palette | retrieval tool for answers and summaries |
| Stable message identity: source generation + message GUID | message-store | search, timeline | citations back to exact messages |
| `context(message_id, before, after)` and `transcript(conversation, range)` | message-store | search preview, timeline | the assistant's reading tools |
| Search documents carry a kind and per-kind completion status | search | text and link documents | embeddings added as another kind, never replacing literal search |
| Drafts API | sending | composer | AI replies land as drafts |
| Command registry: palette actions are registered data | app-shell | navigation, filters | "Ask" registers as one more action |

### Built later, not in the MVP

Embeddings, the assistant's model client, product analytics, and the `assistant` domain.

### Laws the assistant program inherits

- **AI never sends.** Its output becomes a draft or a suggestion; sending always takes an explicit user action. Closes the failure mode of an automated message reaching a real person.
- **One egress point.** Only the `assistant` domain may send message content off the Mac, only after a message the reader sent it, and visibly. Everything else sends no message content: the MVP's only network traffic is update checks and content-free crash reports ([specs/ARCHITECTURE.md](../specs/ARCHITECTURE.md#the-laws)).

### Program sequencing

| # | Program | Done when |
| --- | --- | --- |
| 0 | Bootstrap | Docs skeleton and these ADRs merged |
| 1 | Spikes | Throwaway code passes the [stack ADR](2026-11-17-tauri-typescript-rust-stack.md) risks and decoder fidelity checks |
| 2 | Read | Browse real conversations: import, live refresh, timeline |
| 3 | Find | Command-K search with filters, jump to message, link cases |
| 4 | Reply | Drafts, durable send queue, explicit unknown outcomes |
| 5 | Trust | Edits, unsends, deletions reconcile; coverage UI; permission recovery |
| 6 | Ship | Signed, notarized, auto-updating public release |
| 7 | Assistant | An assistant that reads the reader's messages through the model they choose ([assistant ADR](2026-12-13-the-assistant-calls-the-readers-own-model.md)) |

### Rulings

- **Text sending is in the MVP** (program 4), as the v1 design requires. Sending reactions and unsends, and syncing read state, are not in v1; those actions hand off to Messages.app. Edits are sent as the [edits ADR](2026-11-26-edits-finish-in-the-background.md) describes. Files are sent as the [staged files ADR](2026-11-25-files-are-sent-from-a-staged-copy.md) describes.
- **v1 is English-only.** Search normalization, the query language, and the test corpus target English; messages in other languages still display. Segmentation and short queries for Japanese and other CJK text, and input-method composition, are deferred.
- **Crash reports are on by default, with an opt-out** in onboarding and Settings. They go to Sentry and carry no content: exception types, stack frames, versions, OS version, and Mac model only. Real crash data from beta users outweighs the cost of one content-free egress point; there are no product analytics.
- **Assistant model:** the reader's own, at any HTTPS service that speaks OpenAI's Chat Completions, with their own key; Supermessage runs no server and holds no credential ([assistant ADR](2026-12-13-the-assistant-calls-the-readers-own-model.md)).
- **What the Assistant reads is not asked for:** its chat is ready as any conversation is; what it reads to answer is kept with the chat on the Mac and cited by the answer, not listed in the chat; nothing is sent in the background.

