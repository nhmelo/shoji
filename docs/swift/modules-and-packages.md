# Swift: modules and packages

> **Use this when:** adding a Swift module or package, deciding where code goes, or adding a dependency.
> **Tier:** 1 (language idiom). Builds on [../principles/deep-modules.md](../principles/deep-modules.md).

## Structure

All Swift code lives in one SwiftPM package, `app/Package.swift`, so it builds and tests
with `swift build` / `swift test`, which matters for agents and CI. There is no Xcode
project: `cargo xtask build` assembles the app bundle ([ADR 0003](../decisions/0003-no-xcode-project.md)).
A module is created in the change that gives it real code, never as an empty placeholder.

| Module | Status | Owns | May import |
|---|---|---|---|
| `ShojiProtocol` | planned (W3) | Wire types (generated from the protocol schema), framing | Foundation |
| `ShojiClient` | planned (W6) | Socket connection, request/reply, event streams, reconnection | `ShojiProtocol` |
| `WorkspaceModel` | planned (W7) | The app's mirror of daemon state (`WorkspaceStore`), intents, focus and layout logic | `ShojiClient` |
| `TerminalRendering` | planned (W8) | Metal renderer, glyph atlas, frame building | Metal, Core Text, QuartzCore |
| `WorkspaceUI` | exists | AppKit windows, splits, pane views, input, menus; SwiftUI settings | All of the above, AppKit, SwiftUI |
| `ShojiApp` (executable) | exists | App lifecycle, wiring dependencies together | `WorkspaceUI` |

(W-numbers refer to the [milestone 1 plan](../plans/milestone-1-walking-skeleton.md).)

**Dependency direction is one-way.** Only `WorkspaceUI` and the app import AppKit.
`WorkspaceModel` has no UI imports, so its logic is testable headlessly.

## Rules

### 1. Modules are deep, with small interfaces
A module boundary should hide a substantial decision (the wire format, the rendering
technique, reconnection strategy). Split by **concern and dependency direction**, not to keep
modules small. A module with a dozen `public` types and little behavior behind them is
shallow.

### 2. `internal` is the default; `public` is a contract
Within a package, prefer `internal`. Expose `public` API deliberately and document it.
Use `package` access for symbols shared between modules of the same package but not
outside it.

### 3. The app target only wires things together
`ShojiApp` creates the long-lived objects (client, store, renderer device) and injects
them. No feature logic lives in the app target.

### 4. Dependencies are a design decision
Prefer Apple frameworks and the standard library. A third-party package must be
maintained, widely used, appropriately licensed, and worth its weight. Pin versions in
`Package.resolved` and commit it. Record any significant dependency in an
[ADR](../decisions/README.md).

### 5. Bundle concerns live in `xtask`, not in the package
`Info.plist`, signing, entitlements and bundle resources are produced by `cargo xtask
build` ([build.md](../workflow/build.md)). Don't add an Xcode project to handle them;
change `xtask`, or revisit [ADR 0003](../decisions/0003-no-xcode-project.md).

## Red flags

- Feature code in the app target.
- An empty module created "for later".
- An `.xcodeproj` in the repository.
- AppKit imported by `WorkspaceModel` or lower modules.
- A module named `Common`, `Utils`, `Shared` or `Core` that everything imports.
- `public` on types only used within the package.
- A dependency cycle between modules.

## Related

- [api-design.md](api-design.md#3-use-the-narrowest-access-level)
- [../rust/modules-and-crates.md](../rust/modules-and-crates.md)
- [../architecture/README.md](../architecture/README.md)
