# Supermessage specs

Start here before changing the repository. `systems/` = what the product does · `engineering/` = how we test, ship, and protect privacy · [`adrs/`](../adrs) = what we decided.

## Authority

| Artifact | Meaning | Authority |
| --- | --- | --- |
| System spec | `systems/<name>/README.md` with the three sections of [authoring.md](authoring.md): Ownership, Interfaces, Db. Every source file belongs to exactly one spec's Code tree; shared infra, the bridge, and the client shell belong to [ARCHITECTURE.md](ARCHITECTURE.md). | Operating law for that system; its Interfaces section is the source of truth for every cross-component call. |
| Engineering spec | `engineering/<name>/README.md`, same anatomy; owns no product state. | Operating law for how we test, ship, and protect privacy. |
| Target contract | A spec labeled `Status: target`, written in its ideal state, with every difference from `main` in its `### Current gaps` checklist. | Governs only its assigned programs. |
| ADR | `adrs/YYYY-MM-DD-<slug>.md`, opening with `Description:` and `Date:`; immutable once accepted. | The permanent why, including rejected options. |
| Delivery spec | `delivery/<program>/delivery-spec-<slug>.md`, one per PR, frozen before implementation. | Governs that PR's delta only. |
| v1 design input | [docs/architecture.md](../docs/architecture.md) | Source material carved into specs as each program starts; an ADR wins where they differ. |

If two artifacts contradict, stop and report the exact contradiction. Never silently redefine either.

## System Index

A spec is written when its program starts ([sequencing](../adrs/2026-11-17-mvp-scope-and-ai-readiness.md#program-sequencing)). Append-only by name.

### Systems

- [messages-source](systems/messages-source/README.md) — *target, program 1–2.* Read-only view of Apple's Messages database: permission, replacement check, decoding, change hints.
- [message-store](systems/message-store/README.md) — *target, program 2.* Supermessage's own copy of the Messages history: conversations, participants, messages, attachments, links, pins, import, reconciliation, coverage.
- [search](systems/search/README.md) — *target, program 3.* Search documents, query language, ranking, `retrieve`, the search palette, saved searches.
- [conversations](systems/conversations/README.md) — *target, program 2.* Sidebar, timeline, message context, attachment viewing, thumbnail cache.
- [sending](systems/sending/README.md) — *target, program 4.* Drafts, composer, durable send queue, outcome states.
- [app-shell](systems/app-shell/README.md) — *target, program 2.* Window, keyboard map, command registry, permission onboarding, settings, updates, diagnostics, local data deletion.
- [assistant](systems/assistant/README.md) — *target, program 7.* The assistant's loop, chat, and tools on the Mac, and the model the reader chooses behind any OpenAI-compatible API; the only egress point for message content.

### Engineering

- testing — fixture corpus and the release gates of [docs/architecture.md](../docs/architecture.md) §10.
- release — signing, notarization, publishing updates, rollback.
- privacy — what may leave the Mac, content-free logging.
