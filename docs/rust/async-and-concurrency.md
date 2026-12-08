# Rust: async and concurrency

> **Use this when:** spawning tasks or threads, using channels or locks, writing `select!`, or doing anything with timing in the daemon.
> **Tier:** 1 (language idiom)

The daemon is a concurrent system: many PTYs producing output, many clients
attached, agents issuing commands, all at once. Its concurrency design must keep
**one slow thing from stalling everything else**.

## Rules

### 1. Never block the runtime
Async code must not block a worker thread. Blocking means any of:
- `std::fs`, `std::net`, `std::thread::sleep`, blocking `libc` calls
- CPU work longer than ~100µs without an `.await` point
- `std::sync::Mutex` held for anything more than a few field updates

Use the async equivalents (`tokio::fs`, `tokio::time::sleep`), `tokio::task::spawn_blocking`
for blocking calls, or a **dedicated named thread** for long-running blocking loops.
PTY master fds are registered with the reactor (`tokio::io::unix::AsyncFd`) rather than read
with blocking reads.

### 2. Prefer owned state and messages over shared locks
Model each stateful thing (a session, a client connection) as a **task that owns its
state** and receives commands over a channel. Other code holds a cheap handle
(`SessionHandle { tx: mpsc::Sender<SessionCmd> }`) and sends requests, using `oneshot` for replies.
This removes most locks, makes ownership obvious, and contains failures per task.

Use a lock only for small shared data with short critical sections.

### 3. Never hold a lock across `.await`
- `std::sync::Mutex` (or `parking_lot`) is the default for short critical sections. Don't hold it across an `.await` (clippy: `await_holding_lock`).
- Use `tokio::sync::Mutex` only when you *must* hold the lock across an `.await`, and question whether you really must.
- Lock order: if code ever takes two locks, document the order next to both declarations.

### 4. Every task has an owner
No fire-and-forget `tokio::spawn`. Every spawned task is:
- **tracked** by an owner (`JoinSet`, a stored `JoinHandle`, or a `TaskTracker`),
- **cancellable** (a `CancellationToken` passed in, or dropped with its owner),
- **awaited or aborted** on shutdown, with its result (including a panic `JoinError`) observed and logged.

This is what makes daemon shutdown clean and panics visible (see [error-handling.md](error-handling.md#daemon-resilience)).

### 5. Bound every channel and decide the overflow policy
Unbounded queues turn a slow consumer into unbounded memory growth. Every channel is
bounded, and its overflow behavior is a **deliberate, documented choice**:

| Data | Policy | Why |
|---|---|---|
| Keyboard input → PTY | Wait (backpressure) | Input must never be dropped |
| Screen updates → a client | Coalesce / keep latest | A slow client should skip frames, not stall the PTY reader or other clients |
| Commands → session task | Wait, with a timeout on the caller | Commands are small; a stuck session must surface as an error |
| Events → agent subscribers | Bounded buffer; drop and send "lagged" marker | One slow agent must not affect others |

`tokio::sync::watch` is a good fit for "latest value wins" state; `broadcast` reports
lag to slow receivers.

### 6. Know what's cancellation-safe
In `tokio::select!`, every branch that doesn't win is **dropped mid-flight**. Only put
cancellation-safe futures in `select!` loops (e.g. `mpsc::Receiver::recv`), or pin a
future outside the loop and poll it by reference. Document whether each public `async fn`
is cancel-safe in its doc comment when it isn't obvious.

### 7. Time out every external wait
Waiting on a client, a child process, a socket or a lock that another task holds always
has a timeout (`tokio::time::timeout`) and a defined behavior when it fires.

### 8. Name threads; log task boundaries
Dedicated threads get names (`std::thread::Builder::new().name("pty-reader-…")`).
Spawned tasks are wrapped in a `tracing` span identifying the session/client, so logs
and profiles can be attributed.

### 9. Use atomics only with a written ordering argument
Prefer channels, `watch` and mutexes. If you use atomics directly, comment why the
chosen `Ordering` is correct. `Relaxed` is only for counters and statistics.

## Red flags

- `std::fs` / `std::thread::sleep` / blocking calls inside `async fn`.
- `tokio::spawn(...)` whose `JoinHandle` is dropped.
- `mpsc::unbounded_channel()` anywhere.
- A guard alive across `.await`.
- `select!` over futures you haven't checked for cancellation safety.
- `Arc<Mutex<HashMap<…>>>` shared by many tasks (use an owning task instead).

## Related

- [types-and-ownership.md](types-and-ownership.md#4-choose-shared-ownership-on-purpose)
- [performance.md](performance.md)
- [../architecture/performance-budgets.md](../architecture/performance-budgets.md)
