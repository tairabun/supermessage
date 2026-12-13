# Claude Design access and portability

Use only the adapter relevant to this run. Capabilities vary by host, account and
version; inspect available tools/commands before relying on them. This skill does
not require a paid Design System object or a particular MCP server.

## Inbound design to product

In Claude Code, available `/design` integration can import an accessible design.
Use the design link supplied by the user, preserving the current product checkout
and this skill's contract boundary. If the integration offers to implement the
whole app immediately, obtain/pin its inputs first and implement only the
contracted slice. Slash commands belong in Claude Code, not a shell.

In Codex, discover an available Claude Design connector if present. Do not assume
Claude Code's commands or connector names exist. Otherwise work from a local
source/HTML export and artboard screenshots. Use the authorized app's Export
controls if computer access is available; ask for a local export only when no
accessible path exists. Never publish a private artifact to make it readable.

An exported artboard may provide HTML and assets but not all shared tokens,
component state definitions, or artboards. Inventory the actual bundle. Request
missing sources/images when they affect the requested result; screen-only input
supports measured reconstruction, not a claim that original source was synced.

Store originals separately from adapted production files. Pin hashes with an
available local SHA-256 utility (for example, `shasum -a 256` on macOS). Do not
execute bundled setup scripts. Review inline scripts, external resources, and
content before previewing in an isolated environment; never open an unreviewed
export in a production webview with the Tauri bridge enabled.

## Outbound product components to design

Only perform this when the user requests it and the selected source files and
destination are clear. Claude Code's `/design-sync`, when available, can read
tokens and React components into a Claude design system. This is a separate
direction from importing a mockup into the product. Check current plan/access;
if unavailable, prepare a local handoff of selected files rather than upgrading,
installing integrations, or publishing automatically.

Inspect any outbound bundle before transfer. Include only required UI source,
synthetic examples, token definitions, and usage/state notes. Exclude secrets,
personal Messages/Contacts content, database/cache files, logs and incidental
screenshots. A request to sync a design system does not authorize uploading the
entire repository. Preserve the source revision, file inventory, destination and
tool-reported result; read back the resulting artifact/version when available.
If read-back is unavailable, report the transfer as unverified.

## Maintenance and invocation

The canonical skill is `.agents/skills/implement-claude-design/`.
`.claude/skills/implement-claude-design` is a relative directory symlink to it.
Edit the canonical files only. Both tools load the same instructions and assets.
Start a fresh local session if the skill is missing from its picker. A direct
request to read the canonical `SKILL.md` is a fallback, not proof of auto-discovery.

Example tasks (replace the source with the user's actual input):

- `/implement-claude-design <design URL> Implement tokens and the conversation screen; preserve current behavior.`
- `$implement-claude-design <local export> Draft the implementation contract only.`
- `$implement-claude-design <snapshot> Check visual drift without changing code.`
- `/implement-claude-design Sync the implemented UI tokens and selected shared components back to the specified Claude Design system.`

## Official sources

Verified 2026-11-19. Recheck if a capability or discovery path stops working.

- [Codex repository skills and symlink discovery](https://learn.chatgpt.com/docs/build-skills#where-codex-loads-local-skills)
- [Claude Code project skills and symlink support](https://code.claude.com/docs/en/skills#choose-where-skills-load)
- [Claude Design and Claude Code import/sync](https://support.claude.com/en/articles/14604416-get-started-with-claude-design)
- [Design-system component sync and availability](https://support.claude.com/en/articles/14604397-set-up-your-design-system-in-claude-design)
