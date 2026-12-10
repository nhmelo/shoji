# Swift: tooling

> **Use this when:** setting up or changing formatting, build settings, CI checks, or when a warning fires and you want to silence it.
> **Tier:** 1 (language idiom)

## Commands

Every change must pass `cargo xtask check`, which runs the Swift checks below along with
the Rust ones and a full bundle build ([build.md](../workflow/build.md)). While iterating
on Swift alone, these are the underlying commands (`xtask` adds `--scratch-path target/swift`
and pins `DEVELOPER_DIR`):

```bash
swift format lint --strict --recursive app/Package.swift app/Sources app/Tests
swift build --package-path app
swift test --package-path app
```

There is no Xcode project ([build.md](../workflow/build.md)). To edit or
debug in Xcode, open `app/Package.swift`.

## Formatting

`swift-format` (shipped with the Swift toolchain as `swift format`) with a `.swift-format`
configuration at the repo root: 4-space indentation, 100-column lines, and documentation
required on public declarations. Format before committing:
```bash
swift format --in-place --recursive app/Package.swift app/Sources app/Tests
```
Don't hand-format, and don't reformat code you aren't otherwise changing.

## Build settings

Applied to every target and package:

| Setting | Value | Why |
|---|---|---|
| Swift language mode | 6 | Data-race safety enforced at compile time |
| Strict concurrency checking | Complete | Same |
| Approachable Concurrency | On | Predictable isolation; see [concurrency.md](concurrency.md#2-know-the-isolation-defaults) |
| Default actor isolation | `MainActor` for the app and `WorkspaceUI`; `nonisolated` for packages below | See [concurrency.md](concurrency.md#2-know-the-isolation-defaults) |
| Treat warnings as errors | Yes, always | Warnings are bugs that haven't happened yet |

`app/Package.swift` expresses these with `swiftLanguageModes: [.v6]` and two shared
setting lists: `engineSettings` (the upcoming features `NonisolatedNonsendingByDefault` and
`InferIsolatedConformances`, which make up Approachable Concurrency, plus
`.treatAllWarnings(as: .error)`) and `uiSettings` (the same plus
`.defaultIsolation(MainActor.self)`). Every new target uses one of the two.

## Sanitizers

`cargo xtask sanitize` runs every Swift test under **Address Sanitizer**, then again under
**Thread Sanitizer**, each in its own build (`target/swift-address`, `target/swift-thread`).
Run it for changes touching C interop, concurrency or the renderer.

## Silencing a warning

1. Fix the code. Concurrency warnings especially are design feedback.
2. If you must suppress, use the narrowest construct and a comment explaining why (see the escape-hatch rule in [concurrency.md](concurrency.md#1-swift-6-mode-complete-checking-no-shortcuts)).
3. Never lower a project-wide setting to make a warning go away.

## Optional: SwiftLint

If we adopt SwiftLint later, it complements swift-format (style vs. correctness checks).
Record the enabled rules here.

## Related

- [../workflow/definition-of-done.md](../workflow/definition-of-done.md)
- [../rust/tooling.md](../rust/tooling.md)
