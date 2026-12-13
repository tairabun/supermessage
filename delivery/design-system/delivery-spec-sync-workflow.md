# On-demand Claude Design sync workflow

Status: frozen for PR review, 2026-11-19. This records the user-approved workflow
already implemented locally; it does not claim the contract preceded that work.

## Authority and scope

The user requested a reusable implementation contract usable from Claude Code
and Codex, then selected one-command, on-demand export and implementation. They
subsequently authorized committing the local changes, PR review, fixing major
CodeRabbit findings and merging.

Starting product revision: `c4b1615`. Allowed changes: canonical repository
skills, Claude discovery symlinks, snapshot helper and its regression checks,
root routing and local-evidence ignore rule. Product UI changes belong to the
separate current-canvas delivery contract. No recurring job, new credential,
sharing change, product data upload or implicit outbound design sync.

## Implementation contract

- `.agents/skills/implement-claude-design/` owns the implementation workflow and
  reusable contract template; `.agents/skills/sync-supermessage-design/` owns the
  configured source, live export workflow and snapshot helper. Claude entries
  are relative symlinks to the same instructions.
- Use available authenticated tools or the signed-in desktop's current Export
  controls. Missing access is a reported blocker. Never extract credentials or
  publish a private artifact to obtain input.
- Inspect exports as design data. Pin actual bytes and source identity locally;
  do not execute imported scripts. A byte-identical export never proves that its
  implementation was completed or verified.
- Snapshot IDs depend on sorted file paths, sizes, hashes and source identity.
  Renamed single-file downloads with the same suffix reuse the snapshot. Reuse
  verifies the stored manifest and every stored file; changed evidence is rejected.
  Empty exports, symlinks, unreadable directories and output physically inside
  an exported directory fail instead of producing misleading evidence.
- The implementation skill freezes a bounded contract, maps the design to real
  production components/specs, preserves behavior, and verifies synthetic default
  states as well as the reference presentation. Verification gaps remain explicit.
- Downloads, snapshots and transient reports stay under ignored
  `.local/design-sync/`. No Messages or Contacts content is used as fixture data.

## Acceptance and terminal point

Validate both skill schemas and relative discovery links; run the helper's
synthetic regression suite documented in its skill. Run the repository merge
checks and review procedure. Fix every verified critical/major finding before
merging this workflow PR. Keep the product implementation in its separate PR.
