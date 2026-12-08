# Swift: API and type design

> **Use this when:** designing a Swift type or API, choosing struct vs class vs enum vs actor, adding a protocol, or writing doc comments.
> **Tier:** 1 (language idiom). Builds on [../principles/deep-modules.md](../principles/deep-modules.md).

## Rules

### 1. Choose the kind of type deliberately
| Use | When |
|---|---|
| `struct` | **Default.** Data and values with no identity. Copy semantics make reasoning easy. |
| `enum` | A fixed set of alternatives, especially states with associated data. |
| `final class` | Identity matters, shared reference semantics are needed, or AppKit requires a class (`NSView`, `NSViewController`). |
| `actor` | Mutable state shared across concurrency domains. See [concurrency.md](concurrency.md). |

Classes are `final` unless designed and documented for subclassing.

### 2. Model states with enums
Same idea as Rust: make invalid states unrepresentable.
```swift
enum PaneState: Sendable {
    case starting
    case running(pid: Int32)
    case exited(status: ExitStatus)
}
```
Switch exhaustively on shoji's own enums. **No `default:`**, so adding a case forces every
switch to decide. (Use `@unknown default` for system enums.)

### 3. Use the narrowest access level
- `private` by default; `fileprivate` only when a file-scoped extension genuinely needs it.
- `internal` (implicit) is the module's interface for other files.
- `public` only on a package's deliberate API. Every `public` symbol is a promise.
- `private(set)` for properties readable outside but changed only inside.

### 4. Protocols need a reason
Introduce a protocol when there are **two or more real conformers**, or at a **real
boundary** you need to fake in tests (the daemon connection, the clock). Don't create
one protocol per class.
- Prefer **`some Protocol`** (opaque) and **generics** over **`any Protocol`** (existential). Existentials add boxing and dynamic dispatch; use them for genuinely heterogeneous collections.
- Keep protocols small and cohesive. A protocol everyone must implement ten methods of is a shallow abstraction.

### 5. Types carry meaning
- Wrap ids and units: `struct PaneID: Hashable, Sendable { let rawValue: UInt64 }`. Never pass a bare `UInt64` that could be any id.
- Use enums instead of `Bool` parameters or string constants.
- `Optional` means **absence is meaningful**. Document what `nil` means. Never use sentinel values (`-1`, `""`).

### 6. Initializers establish invariants
After `init`, the value is valid. Use a failable (`init?`) or throwing initializer for
validation. Prefer immutable `let` properties; use `var` only for state that changes.

### 7. Extensions organize; they don't dump
Use extensions to group a conformance or a cohesive set of methods. Don't add
shoji-specific helpers to Foundation/AppKit types (`extension String { func paneTitle() }`).
Put that behavior on shoji's own types.

### 8. No global mutable state
No mutable globals, and no singletons for app state. Pass dependencies explicitly or through
a small environment object created at launch. Process-wide system resources (the
`MTLDevice`) may be created once and **injected**, not fetched from a global.

### 9. Keep property wrappers and macros obvious
They hide code. Use the ones the platform provides (`@Observable`, `@MainActor`) freely.
Write custom ones only when they remove substantial repetition and their behavior is
obvious at the use site.

## Documentation

Every declaration that isn't `private` gets a `///` doc comment (Swift's Markdown dialect).
`private` declarations get one when their meaning isn't obvious.

```swift
/// Splits `pane`, placing a new pane running `spec` beside it.
///
/// The existing pane keeps focus unless `focusNewPane` is `true`.
///
/// - Parameters:
///   - pane: The pane to split. Must belong to this layout.
///   - direction: Where the new pane appears relative to `pane`.
///   - spec: What to run in the new pane.
/// - Returns: The identifier of the new pane.
/// - Throws: `LayoutError.paneNotFound` if `pane` isn't in this layout.
func split(_ pane: PaneID, direction: SplitDirection, running spec: PaneSpec) throws -> PaneID
```

- **Summary first**: one sentence fragment describing what it *does* (functions) or *is* (types and properties), ending with a period.
- Then **discussion** if needed, then the `- Parameters:`, `- Returns:`, `- Throws:` fields.
- Document **complexity** (`- Complexity: O(n)`) for any computed property that isn't O(1). Property access is assumed cheap.
- Follow [../principles/comments.md](../principles/comments.md): the contract, not the implementation.

## Red flags

- Non-`final` classes with no subclasses.
- A protocol with one conformer and no test fake.
- `any Protocol` in a hot path.
- `default:` on a switch over a shoji enum.
- `public` on things nobody outside the module uses.
- Helpers added to `String`, `Array` or `NSView`.

## Related

- [style-and-naming.md](style-and-naming.md)
- [concurrency.md](concurrency.md)
- [error-handling.md](error-handling.md)
