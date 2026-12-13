---
name: sync-supermessage-design
description: Export Supermessage's configured Claude Design and invoke the implementation-contract workflow in one request. Use for an on-demand export-to-product sync, with optional export-only or contract-only scope. Requires authenticated design access or computer control of Claude Desktop.
---

# Export and sync Supermessage's design

Run this on demand from either host:

- Claude Code: `/sync-supermessage-design`
- Codex: `$sync-supermessage-design`

Default: obtain the current design, pin its exported content, then use
[implement-claude-design](../implement-claude-design/SKILL.md) to implement visual
changes to existing product components while preserving product behavior. An
explicit narrower scope, export-only, contract-only, or drift-check request wins.
Creating this automation is not itself a request to implement the product now.

## Configuration and authority

Resolve the repository root and read `AGENTS.md`. Read [source.json](source.json)
for the configured artifact and optional desktop chat location; the public
repository ships it empty, so a maintainer supplies the source. A user-supplied
source overrides it for that run; do not silently rewrite the saved configuration.
With neither, stop and ask for the artifact.
Use the implementation skill's authority, privacy, import and verification rules.
Do not infer a new behavior from a newer mockup, or silently change its shortcuts.

This is a skill-driven, on-demand automation, not a background watcher. It uses
the current agent session's tools and permissions. No API key, paid design-system
object, recurring task, or separate agent process is required by this skill. If
the host lacks a required integration or computer control, report the exact
missing capability; do not pretend an export or implementation happened.

## 1. Export the live artifact

Prefer an available authenticated Claude Design import/export tool. In Claude
Code, use its available design integration if it can obtain actual source files;
do not run slash commands in a shell. Otherwise use computer-control tools to
operate Claude Desktop's existing signed-in session:

1. Open the configured artifact/chat, verify its title and identity, and wait for
   any active generation/save to finish. Do not export a stale local bundle as
   the latest design. If the canvas is actively changing, stop with a clear retry
   point instead of capturing mixed revisions or forcing a save.
2. Inspect the current artifact toolbar. The verified desktop route is **Share →
   Export → HTML (Standalone web page)**. Choose the entire artifact, not just
   one artboard. Labels can change; use current UI state, never saved element IDs
   or absolute click coordinates. Do not change sharing or create a public link.
3. Save the download in a new run folder under `.local/design-sync/incoming/`.
   Use an absolute path in the save dialog. Verify the file actually exists and
   is nonempty. Record the tool-reported revision if available; otherwise record
   that the revision is unavailable rather than making one up.
4. Inventory and inspect the export. A standalone HTML may embed all artboards
   but omit editable project files/shared CSS. Check its artboard names and actual
   content against the current canvas. Obtain missing source/assets through the
   available integration or further export only if needed. Do not call this a
   complete source sync when only a flattened visual reference is available.

If access requires sign-in or unavailable permissions, surface that blocker.
Never extract browser session cookies, use hidden endpoints, or install a new
integration as a workaround. A local export explicitly supplied by the user is
valid input, but record it as supplied input rather than a freshly fetched version.

## 2. Pin the export and establish what changed

Run the helper after inspecting the downloaded files, from the repository root:

```sh
python3 .agents/skills/sync-supermessage-design/scripts/snapshot.py --input <export-file-or-directory> --source <artifact-url>
```

Resolve relative input paths yourself and pass arguments with proper quoting.
The helper copies bytes without rendering HTML, running scripts or extracting
archives. It creates a content-addressed snapshot under `.local/design-sync/`
and returns its manifest/path as JSON. A reused snapshot means identical exported
bytes, not a successful prior implementation. Metadata-only export changes may
produce a new snapshot; inspect actual design differences before editing code.

Compare with the prior run's implementation report and current checkout. Only
skip as up to date if the same source snapshot was verified previously and the
affected production files still match that verified result. Resume incomplete
work even if the export bytes are unchanged. Preserve unrelated working changes;
if another sync is active, do not run a competing writer.

When modifying the helper, run its synthetic regression checks:
`python3 -B -m unittest discover -s .agents/skills/sync-supermessage-design/scripts -p 'test_*.py'`.

For export-only requests, end here with the artifact inventory, snapshot path,
hash and any source/coverage limitations. Do not invoke implementation.

## 3. Hand off in the same session

Read the implementation skill and its contract template, then follow that
workflow directly; do not spawn a CLI agent just to execute a slash command.
Pass the pinned local snapshot and original design identity, selected artboards,
scope, inspected/missing evidence, current revision and relevant working changes.
Use the user's requested terminal mode. Contract-only mode ends with a contract;
the default implements visual changes through existing production components.

Keep snapshot originals immutable. Store the frozen delivery contract and product
proof where the implementation skill specifies; keep transient downloads local.
If only HTML is available, derive visual values honestly and preserve the
production implementation. Missing Apple references limit Apple-fidelity claims;
material design/spec conflicts block dependent edits, not independent preparation.

## 4. Record and report

Record a run report under `.local/design-sync/runs/<run>/` linking the snapshot,
source identity/revision, delivery contract, current code revision/diff and
implementation report. Include actual modified files, checks, visual evidence,
verification gaps and the exact next action if incomplete. A download alone must
never be marked applied or verified. Report export-only, contract-only,
implemented-with-gaps, verified, up-to-date, or blocked, as the evidence supports.

Stop at the requested result. Do not merge, publish, reverse-sync, or create a
recurring schedule implicitly. Local UI export requires a usable signed-in app
and graphical session; host capabilities must be checked on each run.
