# Design implementation contract: {slice}

This is a template for a delivery spec, not an accepted design or a product spec.
Replace brace fields with evidence. Use `not applicable` with a reason where
appropriate. Never mark unavailable evidence as inspected or verified.

## Status and authority

- Status: {draft | frozen}
- User request and authorized outcome: {implement, plan-only, drift check, or outbound sync}
- Program, slice, and terminal point: {bounded result}
- Starting repository commit/branch: {actual revision}
- Existing local changes: {paths and effect on this slice}
- Owning specs and accepted decisions: {links; follow AGENTS.md for routing}
- Unresolved contradictions or choices: {specific question, or none}
- Freeze authority and date: {instruction/decision settling this contract; unset for draft}

## Pinned design inputs

| Input | Origin/revision/artboard | Local snapshot | SHA-256 | Inspected? |
| --- | --- | --- | --- | --- |
| {export, tokens, asset, or image} | {origin and retrieval date} | {relative path} | {actual hash} | {yes/no; limitation} |

- Visual target: {Claude artboard, Apple reference, or explicit combination}
- Apple reference when fidelity is requested: {macOS version and source; or unavailable}
- Critical measurements: {measured / design-supplied / estimated, with source}
- Asset/dependency provenance and license disposition: {per imported asset/dependency}
- Data provenance: {synthetic fixture source; no personal message/contact data}

## Scope and component mapping

- Allowed production files/areas: {real paths and owners}
- Allowed fixture/spec/evidence changes: {paths}
- Non-goals: {explicitly excluded behavior, backend changes, remote writes}

| Design element/state | Existing production component | Token/style change | Supported behavior / disposition |
| --- | --- | --- | --- |
| {element + state} | {real path and exported component} | {existing/new semantic token; alias policy} | {preserved contract, omitted reference-only control, or approved behavior delta} |

## Implementation slices

| Order | Bounded outcome | Files / owner | Dependencies | Completion evidence |
| --- | --- | --- | --- | --- |
| {1} | {small complete result} | {paths; worker only if authorized} | {shared tokens/previous slice} | {observable result} |

## Acceptance and verification plan

Pin before implementation; do not quietly loosen criteria after seeing results.

- Capture environment: {macOS, app/webview version, theme, active window state,
  window/content dimensions, display scale, font environment, locale, time zone}
- Fixture: {deterministic data and real production rendering path; reset/seed method}
- Native verification: {safe Tauri launch/fixture procedure, or missing prerequisite}
- Difference policy: {per-property tolerances; any advance-defined masks and why}
- Behavior checks: {selection, keyboard/focus, scroll, composer/send states as relevant}
- Automated commands: {actual scripts, relevant tests, broader required gates}

| Criterion | State/fixture | Reference | Measurement or interaction | Pass condition |
| --- | --- | --- | --- | --- |
| {e.g. selected conversation row} | {theme, size, fixture ID} | {snapshot path/artboard} | {geometry/wrapping/focus check} | {specific expected outcome and tolerance} |

Every affected state needs a criterion, including relevant empty/loading/error,
light/dark, active/inactive, focus and constrained-width cases. Explain exclusions.
If precise target values are missing, mark them provisional and constrain claims.

## Completion and resumption

- Separate report path: {implementation-report.md beside this slice's evidence}
- Evidence paths: {reference, actual, overlay/diff, behavior/native observations}
- Completion requires: {all required criteria satisfied; distinguish not-run checks}
- Known prerequisites/blockers: {missing design access, fixture/native environment, or none}
- Next action on resumption: {first unfinished slice/check; no replay of completed work}
- Outbound sync: {not requested, or selected files + authorized destination + verification}

## Amendments

{Append only when a frozen input, scope, or criterion changes: previous value,
new value, reason, authority, date, and evidence invalidated. Keep implementation
results in the separate report, not in the frozen contract.}
