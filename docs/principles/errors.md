# Errors

> **Use this when:** an operation can fail, you're adding an error case, or deciding between crashing, returning an error and recovering.
> **Tier:** 2 (design principle). Language mechanics: [../rust/error-handling.md](../rust/error-handling.md), [../swift/error-handling.md](../swift/error-handling.md).

Error handling is one of the biggest sources of complexity: every error a module
reports is work that **every caller** must do, and error paths are the least-tested
code. The best strategy is to **have fewer errors**, then handle the rest in as few
places as possible.

## Rules

### 1. Define errors out of existence
Design operations so that the "error" case is simply a defined, valid outcome.

| ❌ Error-prone semantics | ✅ Defined semantics |
|---|---|
| `close_pane(id)` fails if the pane already exited | Closing is **idempotent**: "ensure this pane is gone" |
| `resize(0, 0)` is an error | Sizes are clamped to a minimum of 1×1 by construction (`GridSize` can't hold 0) |
| `scroll_to(line)` fails past the end | Scrolling clamps to the valid range |
| Unsubscribing twice is an error | Unsubscribe is idempotent |

Only report an error when the caller **needs to know and can act on it**.

### 2. Separate bugs from failures
| | Bug (programmer error) | Failure (expected condition) |
|---|---|---|
| Examples | Broken invariant, impossible state, index out of bounds you guaranteed | File missing, process exited, socket closed, bad user input, malformed template |
| Response | **Crash loudly**: Rust `panic!`/`expect`, Swift `precondition`/`fatalError` | **Typed error**: Rust `Result`, Swift `throws` |
| Recover? | No. Fix the code. | Yes. Caller decides. |

Never report a bug as an ordinary error, and never crash on a failure the
environment can cause. Prefer making bugs **unrepresentable** with types over checking for them.

### 3. Mask errors at the lowest level that can handle them
If a module can fully handle a failure, for example by retrying `EINTR` or reconnecting a
dropped socket with backoff, it should, and callers never hear about it. Pushing the
error up "to be safe" spreads complexity.

### 4. Aggregate handling in a few places
Handle many errors in one place instead of everywhere. In shoji:
- The daemon's **request dispatcher** turns any request failure into one protocol error response.
- The app's **command layer** turns any command failure into one user-facing presentation.
Individual functions propagate (`?` / `try`) and add context; they don't each decide how to present.

### 5. Handle each error once
Either **handle** an error (recover, present, or translate it) or **propagate** it. Don't
log it *and* return it, because it gets logged at every level. Log at the point of handling.

### 6. Errors carry context
An error should say **what was being attempted** and **with what**: `"spawning pane
'server' in template 'work': command 'npm' not found in PATH"`, not `"not found"`.
Add context as the error crosses each meaningful boundary.

### 7. Contain failure
One pane, session or client failing must **not** take down the others. The daemon owns
everyone's shells, and a daemon crash kills every process the user has running. Isolate
per-session work so failures are contained and reported. See [../rust/error-handling.md](../rust/error-handling.md#daemon-resilience).

### 8. User-facing errors are designed, not dumped
Errors shown to a person say what happened and what they can do, in their vocabulary
("Couldn't start `npm run dev`: `npm` isn't installed or isn't on your PATH").
Errors for agents are structured (code + message + details) so they can be acted on.
See [../architecture/ipc-protocol.md](../architecture/ipc-protocol.md#errors).

## Red flags

- A new error variant that every caller will handle the same way (or ignore).
- `catch`/`match` blocks that log and continue with no reasoning.
- Errors that say only "failed" or "invalid".
- Using an error to report a programmer bug, or crashing on bad user input.
- One component's failure cascading into unrelated ones.

## Related

- [../rust/error-handling.md](../rust/error-handling.md)
- [../swift/error-handling.md](../swift/error-handling.md)
- [testing.md](testing.md): error paths need tests too
