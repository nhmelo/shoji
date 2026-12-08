# AGENTS.md: shoji engineering guide

shoji is a native macOS terminal multiplexer. A Rust daemon (`shojid`) owns shells,
sessions and terminal state. A Swift/AppKit app renders them on the GPU. A CLI and
socket API let scripts and agents drive everything. Goals, in order: **correct**,
**fast and smooth**, **simple to change**.

> **Status:** milestone 1 in progress ([plan](docs/plans/milestone-1-walking-skeleton.md)).
> The guidance below is in force. The code layout in [docs/architecture](docs/architecture/README.md)
> is mostly still the *plan*. Update it as code lands.

---

## How to use this guide

**Don't read everything.** This file is a map. Find your task in the table
below and read **only** the files it points to. Every doc opens with a
`Use this when:` line, so you can tell in one line whether you're in the right place.
Docs are short and single-topic on purpose. Follow the `Related` links at the
bottom of a doc only when you need them.

**When two rules conflict, the higher tier wins:**

1. **Language idioms**: [docs/rust](docs/rust/README.md), [docs/swift](docs/swift/README.md)
2. **Design principles**: complexity, deep modules, information hiding, layers, comments, errors
3. **Craft practices**: naming, functions, consistency, testing

Known conflicts and how they resolve: [docs/principles/README.md#when-rules-conflict](docs/principles/README.md#when-rules-conflict).

---

## Always-on rules

These apply to every change. Each links to its full explanation.

1. **Reduce complexity; don't just make it work.** Leave each area a bit cleaner than you found it. → [complexity](docs/principles/complexity.md)
2. **Deep modules.** Simple interfaces hiding real work. No shallow wrappers. → [deep-modules](docs/principles/deep-modules.md)
3. **No pass-through methods or pass-through variables.** → [layers-and-abstractions](docs/principles/layers-and-abstractions.md)
4. **Each piece of knowledge lives in one module.** No information leakage across boundaries. → [information-hiding](docs/principles/information-hiding.md)
5. **Interface comments are mandatory. Comments that repeat the code are forbidden.** → [comments](docs/principles/comments.md)
6. **Bugs crash loudly; expected failures are typed errors.** Define errors out of existence where you can. → [errors](docs/principles/errors.md)
7. **Precise, consistent names from the glossary.** → [naming](docs/principles/naming.md), [glossary](docs/architecture/glossary.md)
8. **The daemon is the source of truth.** The app mirrors it and never invents state. → [architecture](docs/architecture/README.md)
9. **Never block the PTY read path or the main thread.** → [performance budgets](docs/architecture/performance-budgets.md)
10. **No `unsafe` / unsafe pointers without a written safety argument.** → [Rust unsafe](docs/rust/unsafe-and-ffi.md), [Swift C interop](docs/swift/c-interop.md)
11. **Tests ship with the change; a bug fix starts with a failing test.** → [testing](docs/principles/testing.md)
12. **Formatters and linters decide formatting.** Never hand-format or silence a lint without a comment. → [Rust tooling](docs/rust/tooling.md), [Swift tooling](docs/swift/tooling.md)

---

## Where to look

| You are… | Read |
|---|---|
| Designing a new module, type, crate or package | [deep-modules](docs/principles/deep-modules.md), [information-hiding](docs/principles/information-hiding.md), then the language's `api-design.md` |
| Adding a layer, wrapper, adapter or "manager" | [layers-and-abstractions](docs/principles/layers-and-abstractions.md) |
| Unsure if a design is getting too complicated | [complexity](docs/principles/complexity.md), [red-flags](docs/principles/red-flags.md) |
| Writing or reviewing comments and docs | [comments](docs/principles/comments.md) + language `api-design.md` (doc format) |
| Naming something | [naming](docs/principles/naming.md), [glossary](docs/architecture/glossary.md), language `style-and-naming.md` |
| Writing or splitting a function | [functions](docs/principles/functions.md) |
| Handling errors | [errors](docs/principles/errors.md) + [Rust](docs/rust/error-handling.md) / [Swift](docs/swift/error-handling.md) |
| Writing tests | [testing](docs/principles/testing.md) + [Rust](docs/rust/testing.md) / [Swift](docs/swift/testing.md) |
| Reviewing a change (yours or another agent's) | [red-flags](docs/principles/red-flags.md), [definition-of-done](docs/workflow/definition-of-done.md) |
| **Rust:** any Rust work | [docs/rust/README.md](docs/rust/README.md) (it routes you further) |
| **Rust:** async, tasks, channels, locks | [async-and-concurrency](docs/rust/async-and-concurrency.md) |
| **Rust:** `unsafe`, libghostty, syscalls, PTYs | [unsafe-and-ffi](docs/rust/unsafe-and-ffi.md) |
| **Swift:** any Swift work | [docs/swift/README.md](docs/swift/README.md) (it routes you further) |
| **Swift:** actors, tasks, `Sendable`, MainActor | [concurrency](docs/swift/concurrency.md) |
| **Swift:** windows, splits, input, menus | [appkit-ui](docs/swift/appkit-ui.md) |
| **Swift:** Metal, drawing, scrolling | [rendering-metal](docs/swift/rendering-metal.md), [performance-budgets](docs/architecture/performance-budgets.md) |
| Changing the app ↔ daemon ↔ CLI protocol | [ipc-protocol](docs/architecture/ipc-protocol.md) |
| Adding logs, metrics or tracing | [observability](docs/architecture/observability.md) |
| Touching sockets, permissions, pane contents, agent API | [security-and-privacy](docs/architecture/security-and-privacy.md) |
| Making a decision that's hard to reverse | [decisions](docs/decisions/README.md): write an ADR |
| Building, testing, setting up a machine, or changing the build | [build](docs/workflow/build.md) |
| Picking up milestone work, or deciding if something is in scope | [current plan: milestone 1](docs/plans/milestone-1-walking-skeleton.md) |
| Optimizing anything | [performance-budgets](docs/architecture/performance-budgets.md) + [Rust](docs/rust/performance.md) / [Swift](docs/swift/memory-and-performance.md) |

---

## Before you finish

Run the checks in [definition-of-done](docs/workflow/definition-of-done.md). Short version:

- `cargo xtask check` passes (formatting, lints, dependency policy, all tests, a full build). First time on a machine: [build.md](docs/workflow/build.md#first-time-on-a-machine).
- Docs touched by your change are updated in the same change.

## Keeping this harness healthy

- **Don't add rules to this file.** Add them to the topic doc and link from here only if it's a new topic.
- If you hit a question the docs don't answer and you had to decide something, add the answer to the right doc (or write an ADR if it's architectural).
- If a doc and the code disagree, fix whichever is wrong. Never leave them out of sync.
- Doc format and conventions: [docs/README.md](docs/README.md).
