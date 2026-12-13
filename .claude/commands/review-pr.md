---
description: Review a branch against its specs, the way the PR gate requires (local equivalent of a hosted AI reviewer)
argument-hint: "[base-ref, default origin/main]"
---

# Review a change against Supermessage's specs

Review `git diff ${ARGUMENTS:-origin/main}...HEAD`. The goal is to find defects that would ship, not to restyle code.

## 1. Run the external reviewer first

```sh
coderabbit review --agent --committed --base ${ARGUMENTS:-origin/main} -c AGENTS.md .claude/commands/review-pr.md
```

Use its findings as input to step 4. If it is rate-limited or unavailable, continue; this procedure alone is the gate.

## 2. Load the contract

1. Map every changed file to its owning spec with the source router in `AGENTS.md`.
2. Read each owning spec's `## Interfaces` (types, Rust API contracts, events, Tauri commands, client) and `## Ownership` invariants, plus `specs/ARCHITECTURE.md` §The laws and §Storage.
3. The spec is the source of truth. A behavior the spec states but the code lacks is a defect; code the spec does not allow is a defect.

## 3. Check, in this order

| Area | Look for |
| --- | --- |
| Contract | Every public method in the diff matches its spec signature, error variants and codes, ordering, limits, and transaction boundaries |
| Data safety | Writes outside the owner's `store.rs`; multi-step writes not in one transaction; cursors advanced outside the commit holding their rows; deletes inferred from incomplete reads; anything that could write under `~/Library/Messages` |
| Concurrency | Work on the main thread; locks held across I/O; worker stop mid-transaction; event ordering assumptions; races between check and use |
| Sending | Any path that can submit twice, submit after a reset, or mark `observed` without evidence |
| Privacy | Message text, addresses, queries, URLs, paths, or names in logs, errors, crash reports, or `CommandError.code` |
| Security | String-built SQL or AppleScript; unchecked paths; asset-protocol or CSP widening |
| Tests | Each contract the spec says is "enforced by" or "tested by" has a test that would fail if the behavior broke |
| Client | Query keys and invalidation exactly as the spec's Client table; no IPC name typed by hand (use `bindings.ts`) |

## 4. Verify every finding

For each candidate defect, write the concrete failure scenario (inputs and state → wrong result) by reading the code path end to end. Drop anything you cannot make concrete. Do not report style.

## 5. Report

One line per verified finding, most severe first:

`[critical|major|minor] path:line — defect — failure scenario — fix`

- **critical:** data loss or corruption, a wrong or duplicate send, message content leaving the Mac, a crash on a normal path.
- **major:** a spec contract violated, a missing enforcing test for a law, a likely runtime failure on an edge path.
- **minor:** everything else worth fixing.

The PR gate: fix every critical and major finding (or record why it is not valid), re-run the checks (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `pnpm typecheck && pnpm test && pnpm build` in `client/`), then merge.
