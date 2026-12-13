# Current Claude canvas implementation contract

## Status and authority

- Status: frozen (2026-11-19).
- Authority: user requested running the sync against the current design and restarting the local Supermessage instance for validation.
- Starting revision: `c4b1615`, branch `main`. Existing work is limited to the design skills, `.gitignore` and `AGENTS.md`; preserve it.
- Terminal point: apply the current canvas's visual language through production components, pass client checks, rebuild/restart the existing debug app, and leave it available for user validation.
- Owning specifications: architecture Client, conversations Client, sending Client, search Client, and app-shell Client, routed by root AGENTS.md.

## Pinned inputs

- Source: the maintainers' Claude Design artifact (not public)
- Freshly exported through Claude Desktop Share → Export → HTML. Remote revision unavailable; visible canvas had six boards and no active generation.
- Original: `.local/design-sync/incoming/current-sync/supermessage-design.html`, SHA-256 `db034826d17ad52e3c9bb8989ee72c849c50c6d55d263d38e4afd30028885d66`.
- Content snapshot: `.local/design-sync/snapshots/eb6755f080f5adfcfafb7c638f19c6cbc3871b3ae0a8bcda0eaeeff1bd49beaa/`.
- Inspected six HTML templates by decoding the export's JSON/base64/gzip resources without executing their JavaScript. Decoded board templates remain local under the incoming run folder.
- Source values are design-supplied, not measured Apple values: 280 px sidebar, 58 px rows, 52 px horizontal header, 40 px avatars, 56 px pins, 18 px bubbles with 7×12 px padding, 34 px composer, 640 px command palette and 760 px message-search overlay.
- Apple screenshots/version verification unavailable. This change targets the current Claude canvas, not a claim of pixel accuracy against Apple Messages.
- Assets: synthetic design markup/colors and existing app vectors/system fonts only. No new linked dependency, image download, font or runtime network request.

## Scope and decisions

Allowed: shared tokens/styles; Sidebar, Avatar, ConversationHeader, message/attachment styles; composer styles; command-list markup/styles; search overlay/result styles; associated owning specs and relevant behavioral tests. No database, importer, sending queue, permissions, telemetry, or generated binding changes.

The new visual target supersedes the old gray-selection/floating-panel/centered-header descriptions. Update those descriptions in the same change. Pinned shortcuts select through existing conversation selection. Avatar colors are stable locally assigned palette tones derived from participant ID, not imported contact colors. Unnamed people retain silhouettes. Group faces and timeline anchors remain production behavior.

Prototype-only New message, conversation-details, unread-state and FaceTime actions do not gain active product controls. Header Search invokes existing `search.open`. Existing `/`, ⌘K and effective user shortcut overrides remain authoritative; do not copy illustrative canvas shortcuts. Keep saved searches, sort, filter resolution, recently-deleted labels, send outcomes and error/retry states even where the canvas omits them.

## Component mapping and slices

| Slice | Production surface | Change |
| --- | --- | --- |
| Foundations | ui/tokens.css | Map supplied light/dark values to existing semantic names; add geometry/palette/scrim/shadow tokens without a second --sm system |
| Conversation frame | shell/Layout, conversations/Sidebar, Avatar, ConversationHeader | 280 px flush sidebar, coherent 58 px virtualizer rows, blue selection, pin shortcuts, stable colored avatars, horizontal 52 px header with working search |
| Timeline/composer | MessageBubble/AttachmentTile/ReactionRow CSS, Composer CSS | Supplied bubble/card/spacing/field geometry; preserve grouping, tail logic, receipts, drafts and send handling |
| Overlays | CommandList, shared Dialog/ListBox, search/Palette and ResultList | Supplied query bars, keycaps/footer, 640/760 px widths; compact real result metadata and matching virtualizer size |

## Acceptance and verification

- Source values exact in semantic CSS tokens and fixed dimensions; rendering/antialiasing is not claimed pixel-exact.
- Sidebar virtualizer and CSS row height both 58 px; scrolling to unmounted items, selection and pagination continue to work. Pin shortcut selects the actual conversation, not a separate mocked path.
- Named participant's tone remains the same across sidebar, pins, header and incoming group bubble. No contact-photo or unread-data inference.
- Header is horizontal and draggable; actual search action opens the existing palette, no dead details button.
- Command palette preserves command ranking/action/keyboard behavior and effective shortcuts. Search preserves result provenance, sort, saving, parsing, deleted-state labeling and context.
- Composer keeps real drafts and actual send states; empty-send behavior stays disabled. No real message is sent for verification.
- Check relevant existing tests plus focused new selection/navigation tests, then `pnpm --dir client typecheck`, `pnpm --dir client test`, `pnpm --dir client build`.
- Synthetic browser rendering should exercise real production UI via a narrow typed IPC fixture, in light/dark at 1280×832 and constrained width. Record any absent check honestly.
- Rebuild the debug app bundle and restart only the identified existing Supermessage process. User has explicitly requested the normal local instance for their validation. Do not inspect/capture live personal content. Native synthetic fixture entry point is unavailable; native pixel/interaction verification remains a reported gap, while process/window startup can be checked without reading message UI.

## Completion and amendments

Evidence/report: `delivery/design-system/current-canvas/implementation-report.md`, local screenshots and export evidence under `.local/design-sync/`. Completion state distinguishes implemented/restarted from fully native-verified. No merge, publishing or outbound sync. Frozen inputs remain unchanged; record any amendment with reason/authority here.

### Amendment: live-data defaults (2026-11-19)

Authority: user supplied a native screenshot and reported that the result still does not match the design. The original synthetic preview named and pinned every example and manually selected a conversation, hiding the live no-Contacts/no-pins/startup state. The new assets are present in that screenshot; the remaining mismatch is conditional presentation.

- Previously only named people received a palette tone; now every known participant gets the same ID-derived tone regardless of Contacts resolution. Unnamed participants keep their silhouette and real address label; no name is fabricated. An absent participant remains neutral.
- Previously startup remained unselected until interaction; now the first loaded conversation is selected when selection is empty. A preexisting or concurrent explicit selection is preserved, including message-search context. Empty lists stay unselected.
- Startup selection can re-observe the load-more sentinel before its previous request settles. Reuse the in-flight next-page request (`cancelRefetch: false`) rather than cancelling/restarting it; the existing pagination/error tests must continue to pass.
- Add coverage for deferred initial data, empty data and preserving explicit selection. Verify the real production renderer with unnamed/unpinned synthetic data starting without an injected selection, then rebuild/restart the user's identified normal instance. No personal conversation capture or Contacts permission change.
- Previous selected/named/pinned visual evidence does not establish these states; retain it as historical evidence and record this correction separately.

### Amendment: PR delivery (2026-11-19)

Authority: the user requested appropriate commits and PRs for all local changes,
fixing all major CodeRabbit issues and merging. This extends the original local
implementation terminal point to reviewed PR delivery; no new visual scope or
design publication is authorized. The reusable workflow ships separately. Run
the full repository merge gates and add a reset-generation regression check for
automatic startup selection. Native visual verification remains a reported gap.

### Amendment: selected-row contrast (2026-11-19)

CodeRabbit identified low contrast in the newly introduced selected-row text.
Within the authorized review/fix scope, use `#0060df` for the shared active blue
row-selection token in both themes instead of the supplied `#0a7aff`. Retain white
primary text and 88%-white secondary text: their calculated contrast ratios are
5.62:1 and 4.70:1 respectively. This is a deliberate exception to exact source
token matching; it preserves blue selection while making its small text readable.
Bubble/accent colors and inactive selection retain the original contracted values.
