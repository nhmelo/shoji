# Swift: concurrency

> **Use this when:** writing `async` code, using actors, `Task`, `MainActor` or `Sendable`, reading from the daemon socket, or fixing a concurrency diagnostic.
> **Tier:** 1 (language idiom)

The app has two jobs that must never interfere: **stay responsive at display refresh
rate** on the main thread, and **stream state from the daemon** without dropping or
reordering it. Swift's concurrency checking enforces much of this at compile time, so
treat its diagnostics as design feedback, not obstacles.

## Rules

### 1. Swift 6 mode, complete checking, no shortcuts
All targets build in Swift 6 language mode with complete strict concurrency checking.
Fix data-race diagnostics by fixing the design: change isolation, make the type `Sendable`,
or restructure ownership. Don't silence them.

**Escape hatches** (`@unchecked Sendable`, `nonisolated(unsafe)`, `@preconcurrency import`,
`MainActor.assumeIsolated`) are allowed **only** with a comment proving why it's safe:
```swift
// Safe: `GlyphCache` is only touched from the render thread; see RenderLoop.swift.
// The lock in `insert` guards the one cross-thread path (atlas eviction).
final class GlyphCache: @unchecked Sendable { … }
```

### 2. Know the isolation defaults
| Module kind | Default isolation | Why |
|---|---|---|
| App target, UI modules (`WorkspaceUI`) | **`MainActor`** | Almost everything touches AppKit. Explicitly opt out for background work. |
| Engine packages (`ShojiProtocol`, `ShojiClient`, `TerminalRendering` core) | **`nonisolated`** | Pure logic and I/O that shouldn't be tied to the main thread. |

With **Approachable Concurrency** on, a `nonisolated async` function runs on the
**caller's** actor rather than hopping to the global executor. That makes behavior
predictable, but it also means **heavy work called from the main actor stays on the
main actor**. Mark CPU-heavy async functions `@concurrent` so they run in the background:
```swift
@concurrent
func decodeSnapshot(_ data: Data) async throws -> ScreenSnapshot { … }
```

### 3. Structured concurrency first
Prefer constructs whose lifetime is tied to a scope:
- `async let` for a fixed number of concurrent child tasks;
- `withTaskGroup` / `withThrowingTaskGroup` for dynamic fan-out;
- SwiftUI's `.task {}` modifier, which cancels when the view disappears.

Child tasks are cancelled automatically when their scope exits, and errors propagate.

### 4. Unstructured tasks are owned
`Task { … }` is for **bridging** from synchronous code (an AppKit action, a delegate
callback) into async code. Every unstructured task that outlives the current call is
**stored and cancelled** by its owner:
```swift
final class PaneViewController: NSViewController {
    private var updatesTask: Task<Void, Never>?

    override func viewDidAppear() {
        super.viewDidAppear()
        // Capture the stream's inputs, not `self`, so the task doesn't keep the controller alive.
        updatesTask = Task { [weak self, session, paneID] in
            for await update in session.updates(for: paneID) {
                self?.apply(update)
            }
        }
    }

    override func viewWillDisappear() {
        super.viewWillDisappear()
        updatesTask?.cancel()
    }
}
```
**Avoid `Task.detached`.** It drops priority and task-local context. Use `@concurrent`
functions instead.

### 5. Check for cancellation
Long-running loops and multi-step operations check `Task.isCancelled` or call
`try Task.checkCancellation()` between steps, and stop promptly. Cancellation is how the
app tears down pane views, closes windows and abandons stale requests.

### 6. Use actors for shared mutable state, and respect reentrancy
- Use an `actor` when several concurrency domains mutate the same state (e.g. the daemon connection's request table).
- **Actors are reentrant:** at every `await` inside an actor method, other calls can run and change the actor's state. **Re-check invariants after each `await`.** Don't hold assumptions across it.
- Keep actor methods short and synchronous where possible. Do the `await` work outside, then apply the result in one synchronous step.

### 7. `Sendable` honestly
- Value types (`struct`/`enum`) with `Sendable` members are `Sendable`. Mark them explicitly on public types.
- Immutable `final class`es with `let` `Sendable` properties can be `Sendable`.
- Anything with mutable state crossing domains is an `actor` or is confined to one actor.
- Protocol messages and snapshots from the daemon are immutable `Sendable` values.

### 8. Streams have explicit buffering policies
Daemon events arrive as `AsyncStream`/`AsyncThrowingStream`. Choose the buffering policy
deliberately and document it:
| Stream | Policy |
|---|---|
| Daemon events (`DaemonEvents`) | Merged per pane while they wait: a pane's screen updates into one with the latest of every changed row, its title changes into the latest. Bounded by the panes attached, never a backlog |
| Screen snapshots for rendering | The latest only: `WorkspaceStore.screen` is replaced, never queued, and a store that falls behind gets merged updates from `DaemonEvents` |
| Session/pane lifecycle events | `.unbounded` is acceptable only if events are small and rare; otherwise bounded with explicit handling |
| Command replies | One continuation per request, resumed exactly once |

### 9. Bridge callback APIs once
Wrap callback- or delegate-based APIs with `withCheckedContinuation` /
`withCheckedThrowingContinuation` in **one** place, and resume **exactly once** on every
path (including errors and cancellation). Don't mix `DispatchQueue` and `async` in the same
module except at that bridge.

### 10. The main actor has a frame budget
Anything on the `MainActor` competes with rendering and input. Socket I/O, decoding,
template parsing, file access and anything O(scrollback) runs **off** the main actor and
delivers results back. See [../architecture/performance-budgets.md](../architecture/performance-budgets.md).

## Red flags

- `@unchecked Sendable`, `nonisolated(unsafe)` or `@preconcurrency` without a justification comment.
- `Task { … }` whose handle isn't stored, in code that outlives the call.
- `Task.detached`.
- Using actor state after an `await` without re-checking it.
- `DispatchQueue.main.async` in new code.
- Decoding or I/O inside a `@MainActor` function.

## Related

- [appkit-ui.md](appkit-ui.md)
- [rendering-metal.md](rendering-metal.md)
- [memory-and-performance.md](memory-and-performance.md)
