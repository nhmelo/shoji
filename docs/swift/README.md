# Swift guide

> **Use this when:** writing or reviewing any Swift in shoji (the macOS app, its packages, rendering, input and UI).

Swift idioms are **Tier 1**: they override the general principles where the two
disagree. Everything here assumes you've absorbed [../principles](../principles/README.md).

## Baseline

- **Swift 6 language mode** with **complete** strict concurrency checking.
- **Approachable Concurrency** enabled. The **app/UI modules** default to `MainActor` isolation; engine packages (protocol, client, rendering core) stay `nonisolated` by default. → [concurrency.md](concurrency.md)
- **AppKit** for the terminal surfaces, splits, windows and input; **SwiftUI** for settings and simple panels. → [appkit-ui.md](appkit-ui.md)
- **Metal** for terminal rendering. → [rendering-metal.md](rendering-metal.md)
- **Swift Testing** for unit and integration tests. → [testing.md](testing.md)
- **swift-format** for formatting; warnings are errors. → [tooling.md](tooling.md)
- Minimum macOS version: 26. → [build.md](../workflow/build.md#what-is-pinned-and-where)

## Index

| Doc | Read when |
|---|---|
| [style-and-naming.md](style-and-naming.md) | Naming anything; argument labels; how call sites should read |
| [api-design.md](api-design.md) | Types (struct/class/enum/actor), access control, protocols, optionals, doc comments |
| [error-handling.md](error-handling.md) | `throws`, error types, `try!`/`try?`, preconditions, user-facing errors |
| [concurrency.md](concurrency.md) | async/await, actors, `MainActor`, `Sendable`, tasks, cancellation |
| [appkit-ui.md](appkit-ui.md) | Windows, splits, views, keyboard/IME input, menus, state flow |
| [rendering-metal.md](rendering-metal.md) | Terminal drawing, glyphs, frame pacing, smooth scrolling |
| [memory-and-performance.md](memory-and-performance.md) | ARC, retain cycles, hot paths, Instruments |
| [c-interop.md](c-interop.md) | Calling C APIs, unsafe pointers, callbacks |
| [modules-and-packages.md](modules-and-packages.md) | Module boundaries, SwiftPM packages, dependencies |
| [testing.md](testing.md) | Swift Testing, async tests, UI and render tests |
| [tooling.md](tooling.md) | swift-format, build settings, CI commands |

## The ten rules you'll use most

1. **Clarity at the point of use.** Judge every API by how its call site reads. → [style-and-naming](style-and-naming.md)
2. **Value types by default**; `final class` when identity or AppKit requires it; `actor` for shared mutable state. → [api-design](api-design.md)
3. **Narrowest access control:** `private` → `internal` → `public`. → [api-design](api-design.md)
4. **No `!`, `try!` or `as!` outside tests** unless an invariant is documented right there. → [error-handling](error-handling.md)
5. **Everything UI is on the `MainActor`; nothing slow is.** → [concurrency](concurrency.md)
6. **Structured concurrency first;** every unstructured `Task` is stored and cancelled. → [concurrency](concurrency.md)
7. **No `@unchecked Sendable` / `nonisolated(unsafe)` without a written justification.** → [concurrency](concurrency.md)
8. **Views render state and forward intents;** logic lives in testable models. → [appkit-ui](appkit-ui.md)
9. **No allocation or blocking in the frame loop.** → [rendering-metal](rendering-metal.md)
10. **Doc comments on every non-private declaration.** → [api-design](api-design.md#documentation)
