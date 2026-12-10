# Architecture

> **Use this when:** you need to know which component owns what, how data flows between the daemon, app and clients, or where new code belongs.

> **Status:** partly built. The terminal engine, the renderer and the daemon's panes and
> lifecycle exist; the protocol, sessions and clients are still the agreed design.
> Update it as code lands; if the code and this doc disagree, fix one of them in the same change.

## Components

```
┌────────────────────────── user's Mac ───────────────────────────┐
│                                                                 │
│   shoji.app (Swift)              shoji CLI (Rust)     agents      │
│   AppKit UI · Metal render      scripts, templates  (via CLI    │
│        │                             │               or socket) │
│        └──────────────┬──────────────┴───────────────┘          │
│                       │ Unix domain socket (shoji protocol)      │
│                       ▼                                         │
│   shojid (Rust daemon)                                           │
│   sessions · tabs · layouts · panes · PTYs · VT state ·         │
│   scrollback · templates · event bus                            │
│        │                                                        │
│        ▼                                                        │
│   child processes (shells, servers, agents…) in PTYs            │
└─────────────────────────────────────────────────────────────────┘
```

| Component | Language | Owns | Never does |
|---|---|---|---|
| **shojid** | Rust | Every PTY and child process; terminal state (via libghostty-vt); scrollback; sessions, tabs and layouts; applying templates | Draw pixels; depend on the app running |
| **shoji.app** | Swift | Windows, rendering, input, the user-facing UI | Own processes or invent state the daemon doesn't know |
| **shoji CLI** | Rust | Human- and agent-friendly commands over the protocol | Anything the protocol can't do |

## Core truths

These hold everywhere. Code that violates one is a design bug.

1. **The daemon is the source of truth.** Sessions, layouts, panes and screen contents live in `shojid`. The app holds a mirror for display; the CLI holds nothing.
2. **The app is a client, not a host.** Quitting or crashing the app doesn't affect running processes. Reopening it reattaches to everything as it was.
3. **Every client is equal.** The app, the CLI and agents use the same protocol. There are no private back doors: anything the app can do, an agent can do through the API. This is what makes shoji agent-friendly.
4. **Templates are applied by the daemon.** `shoji up <template>` works with no app running. The app shows the result.
5. **Closing is killing.** Closing a pane, tab or session from any client terminates its processes. "Quit app" and "quit app and end all sessions" are different, explicit actions.
6. **The daemon must not die.** It holds every process the user cares about. Its code is held to the strictest error, concurrency and `unsafe` rules (see [../rust/error-handling.md](../rust/error-handling.md#daemon-resilience)).
7. **Logout or reboot ends everything.** macOS kills the daemon on logout. Templates are the restore mechanism after reboot.

## Data flow

**Output (program → screen):**
```
child writes ─► PTY ─► shojid reads in chunks ─► libghostty-vt updates terminal state
   ─► dirty regions coalesced per client ─► encoded snapshot/diff ─► socket
   ─► app decodes off main thread ─► ScreenSnapshot ─► Metal renderer at next display frame
   ─► "screen shown" ─► shojid sends the next update
```
The app's attachment is paced: after each update the daemon waits for the app to say it
drew it, so a pane printing as fast as it can costs one screen read and one update per
frame, and none while the window isn't drawing. Scripts and agents attach unpaced and get
updates as fast as they read them.

**Input (keyboard → program):**
```
NSEvent / NSTextInputClient ─► key event (physical key, modifiers, text) ─► socket
   ─► shojid encodes it for the pane's keyboard modes (libghostty) ─► PTY write
```
The daemon encodes keys because the modes that decide the bytes (application cursor
keys, the kitty keyboard protocol) are terminal state, which lives in the daemon. Every
client sends the same key events and gets the same encoding.

**Control (any client → daemon):**
```
intent / CLI command / agent call ─► request ─► shojid applies ─► reply + events to all subscribed clients
```

## Inside the daemon

**Panes.** Each pane is one tokio task that owns its PTY, its `Terminal` and its process,
so panes never share locks and a slow or flooding pane can't delay another. The task
handles, in priority order: requests (resize, screen updates), then input, then output.
Output is read in chunks and fed to the terminal, whose replies go back to the PTY; input
is written as soon as the PTY takes it, never behind output. The screen isn't read per
chunk: a client asks for the rows changed since the [screen version](glossary.md) it last
saw and gets their current contents, so updates coalesce and nothing queues up for a slow
client, or for a paced one between frames. The pane's task is supervised: an error or panic is logged, the pane is marked
failed and its process group killed, and the daemon carries on.

**Processes.** A pane's program runs as the leader of a new session with the PTY as its
controlling terminal, so it and everything it starts form one process group. The daemon
notices the program's exit without reaping it, keeps the exit status, and reaps it only
when the pane closes: until then the group's id can't be reused, so signalling the group
is always safe. Closing a pane sends the group SIGHUP, then SIGKILL once the program has
exited or after a one-second grace. Listing sessions names each pane's foreground job: the
terminal's foreground process group (`tcgetpgrp`) when it isn't the program's own, such
as `vim` started from a shell. Clients use it to ask before closing a pane that's busy.

**Lifecycle.** One daemon runs per user and [channel](glossary.md#system). It holds an
`flock` on `shojid.lock` in its state directory (`~/Library/Application Support/shoji/<channel>/`,
mode `0700`), which the kernel releases however the daemon exits, so a crash never leaves
a stale lock. The socket, `shojid.sock` (`0600`), is in the same directory; the daemon
replaces one a previous daemon left behind, and removes it when it stops. Stopping
(SIGTERM or SIGINT) disconnects every client and ends every session. Logs go to
`~/Library/Logs/shoji/<channel>/` ([observability](observability.md#5-daemon-logs-are-persistent-and-bounded)).
Nothing needs installing: a client that finds no daemon on the socket starts one and
connects to it ([ipc-protocol](ipc-protocol.md#finding-the-daemon)).

## Where code goes

| Concern | Location |
|---|---|
| Wire messages, framing, versions | `shoji-protocol` (Rust); generated `ShojiProtocol` (Swift). See [ipc-protocol.md](ipc-protocol.md) |
| Process/PTY management, session state | `shoji-daemon` |
| Terminal emulation | `shoji-vt` (wrapping libghostty) |
| Template format | `shoji-template` |
| App's mirror of daemon state, layout and focus logic | `WorkspaceModel` |
| Drawing | `TerminalRendering` |
| Windows, views, input, menus | `WorkspaceUI` |

Details: [../rust/modules-and-crates.md](../rust/modules-and-crates.md), [../swift/modules-and-packages.md](../swift/modules-and-packages.md).

## Cross-cutting docs

| Doc | Covers |
|---|---|
| [glossary.md](glossary.md) | The canonical names for every domain concept |
| [ipc-protocol.md](ipc-protocol.md) | Rules for the protocol between daemon and clients |
| [performance-budgets.md](performance-budgets.md) | Latency, frame and throughput targets |
| [observability.md](observability.md) | Logging, tracing, signposts |
| [security-and-privacy.md](security-and-privacy.md) | Socket access, sensitive data, untrusted terminal output |
