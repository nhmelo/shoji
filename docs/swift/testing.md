# Swift: testing

> **Use this when:** writing Swift tests of any kind.
> **Tier:** 1 (language idiom). Principles: [../principles/testing.md](../principles/testing.md).

## Frameworks

| Kind | Framework |
|---|---|
| Unit and integration tests | **Swift Testing** (`import Testing`) |
| UI automation tests | XCTest (`XCUIApplication`) |
| Performance measurement tests | XCTest (`measure(metrics:)`) or signpost-based benchmarks |

New unit tests use Swift Testing. Don't write new `XCTestCase` unit tests.

## Rules

### 1. Write tests with `@Test` and `#expect`
```swift
import Testing
@testable import WorkspaceModel

@Suite struct LayoutTests {
    @Test func splittingAPaneKeepsFocusOnTheOriginal() throws {
        var layout = Layout(root: .pane(PaneID(1)))
        let newPane = try layout.split(PaneID(1), direction: .right, newPane: PaneID(2))

        #expect(layout.focusedPane == PaneID(1))
        #expect(layout.panes == [PaneID(1), newPane])
    }
}
```
- `#expect` for checks that should continue on failure; **`#require`** for preconditions the rest of the test depends on (it throws and stops the test): `let pane = try #require(layout.pane(id))`.
- Name tests for the behavior, as in [../principles/testing.md](../principles/testing.md#2-one-behavior-per-test-named-for-that-behavior). Use `@Test("…")` display names when a sentence reads better.

### 2. Parameterize instead of copy-pasting
```swift
@Test(arguments: [GridSize(rows: 1, columns: 1), GridSize(rows: 500, columns: 1000)])
func resizeKeepsCursorInBounds(size: GridSize) { … }
```

### 3. Tests are independent and run in parallel
Swift Testing runs tests in parallel by default. Suites are structs: set up state in `init`,
with no shared mutable statics. A test that needs isolation from others is a design smell;
fix the shared state instead of serializing.

### 4. Async tests, events and time
- Mark tests `async` and `await` directly.
- Verify that events happen with `confirmation(expectedCount:)`, not with sleeps.
- Inject time: types that wait or debounce take a `some Clock<Duration>`, and tests pass `ManualClock` (the `ShojiTestClocks` target, shared by the test targets), which moves only when the test advances it.
- Wait on conditions with a timeout. Never `Task.sleep` to "give it time".
- A test blocked in a synchronous call can't be cancelled, so `cargo xtask test` stops the whole Swift run if it takes 5 minutes. When that happens, find the blocked test with `sample` on the test helper process before rerunning.

### 5. Test models headlessly
`WorkspaceModel` logic (layout math, focus rules, intent handling, reconnection behavior) is
tested without AppKit, against a **fake daemon client** implementing `DaemonClientProtocol`,
whose events come from `DaemonEvents.makeStream()`, so they merge as the real client's do.
This is the boundary we fake. See [../principles/testing.md](../principles/testing.md#5-use-test-doubles-only-at-boundaries-you-own).

### 6. Contract tests against the daemon's fixtures
`ShojiProtocol` decodes the **same golden fixture files** that the Rust protocol crate
produces and verifies. If either side changes encoding, a contract test fails. See
[../architecture/ipc-protocol.md](../architecture/ipc-protocol.md#6-test-the-contract-on-both-sides).

`ShojiClient`'s tests go further and talk to a real `shojid`: the one in
`SHOJI_DAEMON_EXECUTABLE`, which `cargo xtask test` builds, started by the client itself in
a temporary directory under `/tmp` (the socket's path must stay short). The wait before
reconnecting runs on a `ManualClock` the test advances.

### 7. Render tests compare images with tolerance
Renderer tests draw a known `ScreenSnapshot` to an offscreen texture and compare it
against a reference image with a small per-pixel tolerance. Reference images live next
to the tests (`app/Tests/TerminalRenderingTests/References/`); updates are reviewed like code.
- A test fails when more than 0.1% of its pixels differ by more than a small amount: enough for antialiasing to drift between macOS versions, never enough to hide a missing glyph.
- On failure, the rendering is written to `target/render-tests/` to compare by eye.
- To record new references, run `SHOJI_RECORD_REFERENCES=1 cargo xtask test`, then look at every changed image before committing it.
- Assert exact pixels instead (colors at known points, one rendering against another) when the behavior allows it, as the scrolling and background tests do.
- Make fonts through `RenderHarness.font`. It is a constant that also looks up the bold and italic faces, so the process's first font requests come from one thread. When a dozen tests made their first Core Text calls at once, `fontd` (the system font service) sometimes stopped answering the test process, and every test thread waited forever in a synchronous XPC call: about 1 parallel run in 10 on macOS 27.0.1, none in 100 serial runs, and none in 100 parallel runs with this constant. If a run hangs again, `sample` the `swiftpm-testing-helper` process and look for threads in `-[XTypeXPCClient run:errorHandler:]`.

## Red flags

- New `XCTestCase` unit tests.
- `Task.sleep` / `sleep` in tests.
- Tests that depend on execution order or shared statics.
- UI-layer tests for logic that could be tested in `WorkspaceModel`.
- A protocol change without a fixture update on both sides.

## Related

- [../principles/testing.md](../principles/testing.md)
- [tooling.md](tooling.md)
