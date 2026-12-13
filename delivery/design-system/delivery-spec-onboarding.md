# Onboarding in the current canvas's language

## Status and authority

- Status: frozen (2026-11-19).
- Authority: the user asked for a smoother permission setup and for onboarding to adopt the design implemented from the current Claude canvas, replacing its unstyled look.
- Starting revision: `3a7fb1b`, branch `feat/contacts-sync`.
- Owning specification: app-shell Client.

## Inputs

- The canvas pinned by [delivery-spec-current-canvas.md](delivery-spec-current-canvas.md) (snapshot `eb6755f0…`). It has no onboarding board, so this slice applies that canvas's existing vocabulary rather than a supplied layout: `.panel` (window background, 12 px radius) and `.btn` (24 px tall, 0 12 px padding, 6 px radius, 0.5 px separator border), plus the production tokens and avatar palette in `ui/tokens.css`.
- Synthetic IPC data only. No new dependency, font, image, or network request.

## Scope

Allowed: `ui/Button` (a `secondary` variant and the canvas's button geometry), the shell's setup screens (`SetupScreen`, `Onboarding`, `FullDiskAccessScreen`, `RecoveryScreen`, `SetupError`, `SourceStatusMessage`, `Screen.module.css`), their tests, and the app-shell spec. No backend, binding, permission-model, or onboarding-order change.

Behavior: the three steps and their order stay. Each shows its progress. Full Disk Access steps are a numbered list and the screen confirms access once it is on. A Contacts permission that is off (`Denied`) gains Open System Settings, which previously offered only Continue; the step reflects the change when access returns.

## Acceptance

- Setup screens render as one centered card in light and dark at 1100×720.
- Existing onboarding behavior tests pass unchanged; a new test covers Denied → System Settings → Authorized during setup.
- `pnpm --dir client typecheck`, `pnpm --dir client test`, `pnpm --dir client build` pass.

## Report

- Synthetic renders of the real production components (Full Disk Access missing/on, Contacts denied/on, crash reports, recovery; light and dark) are under `.local/design-sync/runs/onboarding/screenshots/`.
- Native verification: the debug bundle is rebuilt and launched for the user. Onboarding is already completed in their library, so seeing it natively requires Settings → Review Setup….

## Amendment: Contacts prompt follows Full Disk Access (2026-11-19)

Authority: the user found that only Full Disk Access opened on its own during setup and asked for the Contacts permission to follow it automatically, so setup is fully guided. Previously the Contacts step waited for Allow Access. Now, while access is `NotDetermined`, the step shows the macOS prompt as soon as it opens (once per visit) and the answer advances setup. Allow Access remains for retrying a failed request; `Denied` keeps Open System Settings. Tests cover the automatic prompt, a failed request and retry, and declining in the prompt.

## Amendment: Contacts prompt when the main window opens (2026-11-19)

Authority: the user reported that contacts still were not syncing after this slice. Their library had finished onboarding before the automatic prompt existed, so macOS had never been asked and the main window offered only a small button. This extends the slice to `CoverageIndicator`: while access is `NotDetermined`, it shows the macOS prompt once when the main window opens, through the same request as its button, which is disabled while the prompt is open. The indicator test now covers the automatic request; the earlier "skips Contacts" test became "declining in the prompt continues setup", since setup no longer waits for a click.
