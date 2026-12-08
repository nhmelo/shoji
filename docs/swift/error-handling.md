# Swift: error handling

> **Use this when:** writing a throwing function, defining an error type, or reaching for `!`, `try!`, `try?` or `fatalError`.
> **Tier:** 1 (language idiom). Principles: [../principles/errors.md](../principles/errors.md).

## Rules

### 1. `throws` for failures, traps for bugs
- **Expected failures** (connection lost, daemon not running, invalid template, user cancelled) → `throws`.
- **Programmer errors** (broken invariant, impossible state) → `precondition(_:_:)`, `preconditionFailure(_:)`, or `fatalError(_:)`, **always with a message** that states the invariant.
- `assert` / `assertionFailure` for checks that are too expensive for release builds.
- Never trap on something the daemon, the user or the OS can cause.

### 2. Define focused error types
```swift
/// Failures talking to the shoji daemon.
enum DaemonConnectionError: Error {
    /// No daemon is listening on the socket.
    case notRunning(socketPath: String)
    /// The daemon speaks an incompatible protocol version.
    case incompatibleVersion(daemon: ProtocolVersion, app: ProtocolVersion)
    /// The connection dropped mid-request.
    case disconnected(underlying: (any Error)?)
}
```
- Cases are things **callers handle differently**. Merge cases nobody distinguishes.
- Carry the context needed to explain the failure (paths, ids, versions).
- **Typed throws** (`throws(LayoutError)`) only for closed, internal domains where callers switch exhaustively over the cases. Default to untyped `throws` at module boundaries so errors can evolve.

### 3. No force operations outside tests
`!` (force unwrap), `try!` and `as!` crash with no explanation. Instead:
- `guard let … else { … }` / `if let` to handle absence;
- `try` and propagate;
- or, if absence is truly a bug, an explicit `preconditionFailure("why this can't happen")`.

### 4. `try?` only when failure is genuinely irrelevant
`try?` discards *why* something failed. Use it only when the outcome really doesn't
matter (e.g. best-effort cleanup), and comment why. Never use it to make an error go away.

### 5. Handle once, at the boundary
Propagate with `try` until the layer that decides what to do (retry, show the user,
mark a pane failed), and log there. Don't `catch`, log and rethrow at every level.

### 6. User-facing errors are written for users
Errors that reach the UI conform to `LocalizedError` with a clear `errorDescription`
and, where possible, a `recoverySuggestion`:
- ✅ "Couldn't start `npm run dev`." / "`npm` isn't installed or isn't on your PATH."
- ❌ "Error Domain=shoji Code=3"

Present them in context (inline in the pane, or a sheet attached to the window), not
as app-modal alerts unless the whole app is blocked.

### 7. Connection loss is normal, not exceptional
The app must expect the daemon to be restarting, upgrading or briefly unavailable. Show a
clear "reconnecting" state and recover automatically. Never crash or lose the user's
layout because the socket dropped.

## Red flags

- `!`, `try!`, `as!` in non-test code.
- `try?` without a comment.
- `catch { print(error) }` or an empty `catch`.
- `fatalError()` with no message, or on user input.
- Raw error dumps shown to users.

## Related

- [../principles/errors.md](../principles/errors.md)
- [concurrency.md](concurrency.md#5-check-for-cancellation)
- [../architecture/ipc-protocol.md](../architecture/ipc-protocol.md#errors)
