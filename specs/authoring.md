# Authoring specs

[README.md](README.md) owns where a document goes and its authority; this page owns what a good spec looks like.

## Anatomy

A system spec is `specs/systems/<name>/README.md`: a `Status:` line (`target`, or `stub, program N` for a post-MVP system that so far fixes only its ownership and the seams it consumes), a title, one paragraph saying what the system is for, then exactly three sections, in this order. A feature is a subsection of its owner's spec, never a spec of its own. Engineering specs use the same three sections; their Interfaces are the tools and gates they expose.

### `## Ownership`

What this system alone is responsible for, and what it is not.

| Subsection | Contains |
| --- | --- |
| Owns | Every table, file, cache, worker, crate, Tauri command file, and client feature folder this system alone writes or runs |
| Does not own | Each adjacent concern, with its owner linked |
| Invariants | Laws: a bold one-line claim, the failure it prevents, and the code or test that enforces it |
| Depends on | Each other system, crate, or library it calls, and the exact interface it uses |
| Code | File tree ordered by data flow, one annotation per entry |
| Current gaps | The `Status: target` checklist (rule 5) |

### `## Interfaces`

The exact shapes other code may use and the behavioural contract of each. This section is the source of truth: code that differs from it is a bug in one of them.

| Subsection | Contains |
| --- | --- |
| Types | Rust definitions of every type that crosses the boundary |
| Rust API | Each public method: its signature in a `rust` block, then its contract |
| Events | Each event: payload type, Tauri event name, when it is emitted, ordering |
| Tauri commands | Each command the UI may invoke: signature, the Rust API it calls, and anything it adds to that contract |
| Client | For a system with a client feature: query keys, which events invalidate them, exported components, and registered keyboard commands |

A contract states the preconditions; the effect, including what it writes and in which transaction; the return value and every error variant with its code; timing and ordering guarantees; and the test that proves it. Omit a subsection only when the system has nothing of that kind, and say so in one line.

### `## Db`

Every schema this system writes or reads, in every database in the product.

| Subsection | Contains |
| --- | --- |
| Local SQLite | Owned tables in `supermessage.sqlite` (the migration is linked and is the authority; the spec maps it), and every table read from another owner with the query shape that reads it |
| `chat.db` | Apple's tables read, read-only (messages-source only) |
| Keychain | For a system that keeps a secret: each Keychain item's service, account, and contents |

Write "None." for a database the system does not use; never omit the Local SQLite or `chat.db` subsection. Keychain appears only where a system keeps an item.

## Rules

1. **No abstract claims.** Every behavior names its trigger, what happens, and where the code lives.
2. **Interfaces are Rust.** Types and signatures are Rust; TypeScript is generated from them ([ARCHITECTURE.md](ARCHITECTURE.md#bridge)) and never written in a spec, except types only the client has, which are TypeScript.
3. **Code references are relative links** to real paths. A path that does not exist yet, and any name that is not a path, is in backticks.
4. **One owner per fact.** Everyone else links to it.
5. **Target status is honest.** `Status: target` on the first line; the body asserts the destination; every difference from `main` is one item in the `### Current gaps` checklist under Ownership. The label comes off when the list empties. No hedging or TODOs in the body.
6. **Laws are bold one-line claims**, followed by the failure they prevent and the code or test that enforces them. A rule that prevents nothing is prose, not a law.
7. **Tables for lookups, prose for reasons.**
8. **Failure modes are contract.** Each error variant names the condition, what the caller observes, and what recovers it.
9. **Same PR.** Update the owning spec in the PR that changes its behavior. If a ruling obsoletes text elsewhere, fix it or add a Current gaps item naming the file.
