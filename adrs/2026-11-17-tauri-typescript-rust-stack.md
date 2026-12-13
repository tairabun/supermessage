Description: Build the macOS app as a Tauri 2 shell with a React and TypeScript UI over a Rust core workspace.
Date: 2026-11-17

# Stack

## Orientation

Requirements carried unchanged from [docs/architecture.md](../docs/architecture.md) §7 and §10: keyboard-complete workflows, VoiceOver support, virtualized long timelines, and the listed performance targets.

## Context

The first draft of the v1 design (November 16) specified Swift with SwiftUI/AppKit; [docs/architecture.md](../docs/architecture.md) §3 and §7 now state this stack instead. The decoder is a Rust crate ([decoder ADR](2026-11-17-imessage-database-decoder.md)), and the team writes TypeScript, not Swift.

## Design

```text
core/            Cargo workspace: one crate per domain, integration, and infra; all product logic, testable without Tauri
client/
├── src/         React and TypeScript UI, one folder per feature
└── src-tauri/   thin shell: commands, events, window; no product logic
```

- `core` is in-process with the decoder; no language boundary per message during import.
- **One crate per component.** Cargo enforces the dependency direction, so "nothing imports upward" is a compile error rather than a review comment. The crate list and dependencies are in [specs/ARCHITECTURE.md](../specs/ARCHITECTURE.md#crate-dependencies).
- **Typed bridge.** `tauri-specta` generates the TypeScript command functions and event types from the Rust signatures, so the frontend never hand-writes an IPC name or payload. Its Tauri 2 line is a release candidate, so it is pinned to an exact version.
- **SQLite through `rusqlite`** (bundled, FTS5): one writer thread serializes every write transaction and a small read-only pool serves queries; WAL lets reads run during writes.
- **Background work on dedicated worker threads** (import, send, thumbnails, index rebuild), each with a command channel, so blocking SQLite and AppleScript calls never stall Tauri's async runtime.
- **UI:** React with React Aria Components for accessible, keyboard-complete primitives; CSS Modules with design tokens as CSS variables; TanStack Query caches command results and Rust events invalidate them.
- The UI reaches `core` only through Tauri commands, and receives new-message and progress updates as Tauri events. The UI never opens SQLite.
- macOS APIs without a web equivalent (Contacts) are called from Rust via `objc2` bindings (`objc2-contacts`).
- Tauri renders with the system WebKit view, keeping the bundle and baseline memory far below a Chromium-based shell.

### Supported macOS

macOS 15 Sequoia and later on Apple silicon only: an `aarch64-apple-darwin` build with `bundle > macOS > minimumSystemVersion` = `"15.0"` (Tauri's default is 10.13). One architecture keeps building, testing, and benchmarking to one target; Intel Macs are excluded. Since macOS 27 shipped, Apple's security releases cover macOS 27, 26, and 15; the latest Sonoma release is 14.8.9 from August 6, 2026 ([Apple security releases](https://support.apple.com/en-us/100100)). Tauri renders with the system WebKit, which updates only with the OS, so an unpatched macOS would show message content in an unpatched webview. The decoder targets the current Messages.app, so every supported version is a test target.

### Alternatives

- **Swift UI over the Rust core:** best native accessibility and feel; rejected because the team would learn Swift before shipping.
- **Electron + Rust native addon:** adds a Chromium-sized bundle and memory, plus a Node↔Rust addon boundary.
- **One `core` crate with modules:** fewer manifests, but the dependency direction becomes a convention.
- **SolidJS or Svelte:** faster or smaller than React for long lists, but with far fewer mature accessible components.
- **`ts-rs` instead of `tauri-specta`:** stable, but generates types only; command wrappers and event names would be kept in sync by hand.
- **`sqlx`:** async pool, but more ceremony for FTS5 and cross-domain transactions, and write serialization would still be added by hand.

### Risks gated by the program 1 spike

Each must pass before program 2 starts; a failure reopens this ADR.

1. A 100k-message timeline scrolls smoothly and keeps its anchor when older history loads above.
2. Full Disk Access and Automation prompts work for the signed Tauri bundle on a clean Mac of each supported version (15, 26, 27).
3. A contact name resolves through `objc2-contacts`.
4. Keyboard focus and VoiceOver work across sidebar, timeline, palette, and composer.
5. AppleScript sends text into an existing one-to-one chat and an existing group chat on each supported version, and the message appears in `chat.db` with exactly the submitted text, so a send can be observed by exact text.
