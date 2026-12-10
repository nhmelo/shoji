# Swift: modules and packages

> **Use this when:** adding a Swift module or package, deciding where code goes, or adding a dependency.
> **Tier:** 1 (language idiom). Builds on [../principles/deep-modules.md](../principles/deep-modules.md).

## Structure

All Swift code lives in one SwiftPM package, `app/Package.swift`, so it builds and tests
with `swift build` / `swift test`, which matters for agents and CI. There is no Xcode
project: `cargo xtask build` assembles the app bundle ([build.md](../workflow/build.md)).
A module is created in the change that gives it real code, never as an empty placeholder.

| Module | Status | Owns | May import |
|---|---|---|---|
| `ShojiProtocol` | exists | Wire types (generated from the protocol schema by `cargo xtask codegen`), framing | SwiftProtobuf |
| `ShojiClient` | exists | The connection to the daemon (`DaemonClient`): finding and starting it, the handshake, request/reply, events, reconnection | `ShojiProtocol`, Network, Synchronization |
| `WorkspaceModel` | exists | The app's mirror of daemon state (`WorkspaceStore`), intents, focus and layout logic; converts wire types to the app's own, and screen updates to `ScreenSnapshot`s off the main thread; keeps the scrollback near the view and fetches ahead of it | `ShojiClient`, `ShojiProtocol`, `TerminalRendering`, Observation |
| `TerminalRendering` | exists | `ScreenSnapshot` (what to draw), the Metal renderer, glyph atlas and frame building; the shaders in `Shaders/` | Metal, QuartzCore, AppKit (the host view's display link), Core Text, Core Graphics, `os` (signposts) |
| `WorkspaceUI` | exists | AppKit windows, splits, pane views, input, menus; SwiftUI settings | All of the above, AppKit, SwiftUI |
| `ShojiApp` (executable) | exists | App lifecycle, wiring dependencies together | All of the above, AppKit, Metal |

**Dependency direction is one-way.** Only `WorkspaceUI` and the app import AppKit, apart
from `TerminalRendering`'s `SurfaceRenderer`, which takes its display link from the view
it draws in. `WorkspaceModel` has no UI imports, so its logic is testable headlessly.

`ShojiClient` hides the connection but not the messages: requests, replies and events
stay `Wire…` types, and `WorkspaceModel` converts them to the app's types, once. Screen
rows in particular go from the wire straight into snapshots, without a copy in between.

`ScreenSnapshot` is defined in `TerminalRendering`, the module that consumes it, and uses
only plain value types (no Metal or Core Text types), so `WorkspaceModel` builds snapshots
from daemon updates without knowing how they're drawn.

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
maintained, widely used, appropriately licensed, and worth its weight. Pin each with
`exact:` in `Package.swift`, commit `Package.resolved`, and note why in the change that
adds it. `cargo xtask setup` fetches them, so builds stay offline.

| Package | Used by | Why |
|---|---|---|
| swift-protobuf (Apple) | `ShojiProtocol` | Runtime for the generated wire types, and `protoc-gen-swift`, which generates them |

### 5. Bundle concerns live in `xtask`, not in the package
`Info.plist`, signing, entitlements and bundle resources are produced by `cargo xtask
build` ([build.md](../workflow/build.md)). Don't add an Xcode project to handle them;
change `xtask`. An Xcode project would only be worth it if UI tests need XCUITest.

## Red flags

- Feature code in the app target.
- An empty module created "for later".
- An `.xcodeproj` in the repository.
- AppKit imported by `WorkspaceModel`, `ShojiClient` or `ShojiProtocol`, or anywhere in
  `TerminalRendering` but `SurfaceRenderer`.
- A module named `Common`, `Utils`, `Shared` or `Core` that everything imports.
- `public` on types only used within the package.
- A dependency cycle between modules.

## Related

- [api-design.md](api-design.md#3-use-the-narrowest-access-level)
- [../rust/modules-and-crates.md](../rust/modules-and-crates.md)
- [../architecture/README.md](../architecture/README.md)
