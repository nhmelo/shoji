# Observability

> **Use this when:** adding logs, tracing spans, signposts or metrics, or debugging something you can't reproduce.

Logs and traces exist so the next person can answer "what happened?" without a
debugger, while **never** exposing what the user typed or what their programs printed.

## Rules

### 1. Use the platform's structured logging
| Side | Tool | Notes |
|---|---|---|
| Rust | `tracing` (+ `tracing-subscriber`) | Structured fields, not formatted strings: `info!(pane = %id, rows, cols, "resized")` |
| Swift | `os.Logger` | One subsystem for the app, one category per module (`client`, `render`, `ui`) |

No `println!`, `eprintln!`, `print()` or `NSLog` for diagnostics. (The CLI's *user
output* is not logging.)

### 2. Levels mean something
| Level | Use for |
|---|---|
| `error` | Something failed that a user or developer must know about: a session failed, a task panicked, a client sent garbage |
| `warn` | Something unexpected that was handled: reconnect, dropped frames for a slow client, retried I/O |
| `info` | Lifecycle milestones: daemon start/stop, client attach/detach, session created/closed, template applied |
| `debug` | Detail useful when debugging a specific area |
| `trace` | Very high-volume detail. Off by default, never in hot paths without a cheap guard |

Nothing at `info` or above fires per byte, per frame or per keystroke.

### 3. Spans give context
- **Rust:** every task runs inside a span carrying its `session`, `pane` and/or `client` ids, so every log line is attributable without repeating ids.
- **Swift:** `os_signpost` intervals around meaningful phases (decode, apply, frame build, present), so Instruments traces read like the architecture.

### 4. Never log user content
Terminal output, keyboard input, clipboard contents, environment variables and command
arguments may contain **passwords, tokens and private data**.
- Don't log them at any level by default.
- Log **metadata** instead: byte counts, ids, durations, exit status.
- In Swift, `os.Logger` interpolations are private by default. Keep them that way; mark `privacy: .public` only for non-sensitive values (ids, counts, enum states).
- A debug-only capture facility, if ever added, is explicit opt-in, local-only and documented in [security-and-privacy.md](security-and-privacy.md).

### 5. Daemon logs are persistent and bounded
`shojid` writes logs to `~/Library/Logs/shoji/<channel>/shojid.log` with size-based rotation,
because when it misbehaves no terminal may be watching. Past 10 MiB the file becomes
`shojid.log.1`, older ones shift up, and three are kept, so logs never exceed 40 MiB. A
dedicated thread does the writing, so a slow disk never blocks a task; if its queue fills,
lines are dropped and the next line written says how many. Panics are logged there too.
The log level is to be configurable at runtime through the protocol, so it can be raised
while reproducing a problem without restarting the daemon (which would kill every shell).
The protocol has no request for it yet, so for now `shojid --log-level` sets it at
startup.

### 6. Count what matters for the budgets
Keep cheap counters, updated where the work happens without locks or allocation, and
expose them through the protocol (`GetStats`, which `shoji debug stats` prints) so
performance problems can be diagnosed in the field. Latencies are kept as distributions
in fixed memory and reported as p50, p99 and maximum, never as averages. The daemon
counts:
- **Per pane:** bytes read from its program and written to it, and input latency: from
  input reaching the pane to its last byte being written to the PTY.
- **Per client:** screen updates sent, and output latency: from reading a pane's output to
  writing the update that shows it to the client's socket. For a paced attachment, which
  waits for the client to show each update, the latency runs from the later of the read
  and the client being ready, so it measures the daemon and not the client's frame rate.
  A client that reads slowly shows up as growing latency; updates are coalesced, never
  dropped, so there are no drops to count.

The app's frame times come from its signposts ([rendering-metal](../swift/rendering-metal.md)).

## Red flags

- `println!` / `print()` diagnostics.
- Logged strings containing pane output, input or env values.
- `info!` inside a loop over bytes, cells or frames.
- Log lines without session/pane/client context.
- `privacy: .public` on interpolated user data.

## Related

- [security-and-privacy.md](security-and-privacy.md)
- [performance-budgets.md](performance-budgets.md)
- [../principles/errors.md](../principles/errors.md#5-handle-each-error-once)
