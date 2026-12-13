# Supermessage

A macOS client for Apple Messages built around fast, trustworthy local search: a Tauri shell with a TypeScript UI over a Rust core that reads the local Messages database read-only and keeps its own index. [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md) explains how the pieces fit.

This file routes; it never explains. Every "touching X → read Y" fact lives here and nowhere else.

## Orientation

| You want to… | Read |
| --- | --- |
| Understand the structure | [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md) |
| Find the system that owns a behavior | [`specs/README.md`](specs/README.md#system-index) |
| Understand why a decision was made | `adrs/` — `grep 'Description:' adrs/*.md` is the index |
| Write or change a spec | [`specs/authoring.md`](specs/authoring.md) |
| Implement a PR | its frozen spec under `delivery/<program>/` |
| Sync or implement a Claude Design | [implement-claude-design skill](.agents/skills/implement-claude-design/SKILL.md) |
| Export the configured design and implement it in one command | [sync-supermessage-design skill](.agents/skills/sync-supermessage-design/SKILL.md) |

## Source router

Use the most specific matching row. Any other tree adds its row in the PR that creates it.

| Source area | Start here |
| --- | --- |
| `.agents/skills/**`, `.claude/skills/**` | The skill's `SKILL.md`; Claude entries link to the canonical `.agents/skills/` directory |
| `delivery/design-system/**` | The frozen `delivery-spec-*.md` for the slice; [design implementation skill](.agents/skills/implement-claude-design/SKILL.md) |
| `core/migrations/**` | The system spec named in the file's header; conventions in [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md#storage) |
| `Cargo.toml` | [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md#crate-dependencies) |
| `core/infra/src/telemetry/**`, `client/src-tauri/src/telemetry.rs`, `client/src/app/telemetry.ts` | [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md#telemetry) |
| `core/infra/**` | [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md#infra) |
| `core/domains/assistant/**`, `core/integrations/model_api/**`, `client/src/features/assistant/**` | [`specs/systems/assistant/README.md`](specs/systems/assistant/README.md) |
| `core/domains/app_shell/**`, `client/src/features/shell/**` | [`specs/systems/app-shell/README.md`](specs/systems/app-shell/README.md) |
| `core/domains/search/**`, `client/src/features/search/**` | [`specs/systems/search/README.md`](specs/systems/search/README.md) |
| `core/integrations/imessage_db/**`, `core/domains/source/**` | [`specs/systems/messages-source/README.md`](specs/systems/messages-source/README.md) |
| `core/domains/message_store/ids/**` | [`specs/systems/message-store/README.md`](specs/systems/message-store/README.md#types) |
| `core/domains/message_store/**`, `core/integrations/contacts/**` | [`specs/systems/message-store/README.md`](specs/systems/message-store/README.md) |
| `core/domains/conversations/**`, `client/src/features/conversations/**` | [`specs/systems/conversations/README.md`](specs/systems/conversations/README.md) |
| `core/domains/sending/**`, `core/integrations/messages_automation/**`, `client/src/features/composer/**` | [`specs/systems/sending/README.md`](specs/systems/sending/README.md) |
| `client/src-tauri/src/commands/<domain>.rs` | That domain's system spec; wiring in [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md#bridge) |
| `client/src-tauri/**`, `client/src/bindings.ts` | [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md#bridge) |
| `client/src/app/**`, `client/src/ui/**`, `client/*` | [`specs/ARCHITECTURE.md`](specs/ARCHITECTURE.md#client) |

## Repository-wide rules

- Specs first: code that disagrees with its spec is a bug in one of them. Raise it; never absorb it silently.
- Update the owning spec in the same PR that changes behavior.
- The project is GPL-3.0-or-later; every linked dependency must be GPL-3.0-compatible.
- Never write to Apple's Messages database.
- No message content, query, contact, or URL leaves the Mac or enters a log.
- Record unrelated defects as follow-ups instead of expanding the current PR.
