# IPC protocol

> **Use this when:** adding or changing any message between the daemon and its clients (app, CLI, agents), or anything that encodes or decodes them.

The protocol is shoji's **most important interface**: three components in two languages
depend on it, and agents build on it. It's also the biggest risk of
[information leakage](../principles/information-hiding.md#2-eliminate-information-leakage).
Treat every change to it as an API change.

## How it's built

- **Schema:** Protocol Buffers (proto3), in one file:
  `crates/shoji-protocol/proto/shoji/v1/shoji.proto`. It defines every message and documents
  what each field means; read it first.
- **Generated code:** `cargo xtask codegen` generates the Rust types (prost) and their
  JSON form (pbjson) into `shoji-protocol`, and the Swift types (swift-protobuf, named
  `Wire…`) into `ShojiProtocol`. Both are committed; `cargo xtask check` fails if they're
  stale ([build](../workflow/build.md#generated-code)). Agents in any language can
  generate a client from the same schema.
- **Framing:** each message is a frame: its length as a 4-byte big-endian integer, then
  the encoded message, at most `MAX_FRAME_BYTES` (4 MiB). Clients send `ClientMessage`,
  the daemon sends `DaemonMessage`.
- **JSON:** proto3's standard JSON mapping, for `--json` output and the fixtures. A
  message holding an enum value the receiver doesn't know has no JSON form there, though
  it decodes fine from binary.
- **Screen rows** are sent compactly: a row's text, each cell's byte length in it, the
  wide cells, and runs of cells sharing a style. Never one message per cell.
- **Row numbers:** rows are numbered from the first row the pane ever had, so a row keeps
  its number as output scrolls it into the scrollback. `ScreenUpdate` says which numbers
  the screen's top row and the oldest kept row have. A renumbering (a resize that
  rewraps lines, clearing the scrollback, a reset, or more output at once than the
  scrollback holds) starts a new *history generation*; `FetchRows` with an old one fails
  with `ERROR_CODE_HISTORY_CHANGED` rather than returning the wrong rows. On the
  alternate screen, which has no scrollback, the oldest row is the top row.
- **How numbers are kept:** libghostty drops scrollback a page at a time without
  counting, so `shoji-vt` has it track the newest scrollback row and measures how far it
  moved up. When it can't measure (that row was dropped too), it starts a new
  generation: the client refetches, which is never wrong.

### Finding the daemon

- **The socket.** Each [channel](glossary.md#system) has one daemon per user, listening
  on `shojid.sock` in its state directory, `~/Library/Application Support/shoji/<channel>/`.
  `DaemonPaths` in `shoji-protocol` is the one definition of these places for Rust;
  `DaemonEndpoint` in `ShojiClient` is its Swift twin, and the two change together.
- **Started on demand.** A client that gets no answer (no socket, or one a stopped daemon
  left behind) starts `shojid --channel <channel>` and retries the socket for up to five
  seconds. The app starts its bundle's `Contents/Helpers/shojid`, on the bundle's channel.
  The CLI starts the `shojid` beside its own executable, following symlinks: in
  the bundle, both are in `Contents/Helpers/`. The daemon goes in a process group of its
  own with no terminal descriptors, so it outlives the terminal, and Ctrl-C there never
  reaches it.
- **Races.** Clients starting daemons at once all end up on one: the daemons settle it
  with their lock, the losers exit, and every client connects to the winner. A started
  daemon that exits without anyone answering failed; the client reports what it wrote to
  standard error and where its logs are.

### How the daemon serves a connection

- **Handshake first.** The first message must be a `ClientHello`, within 10 seconds. A
  client of another major version, or one that sends anything else first, gets a
  `DaemonHello` with a `refusal`, and the connection closes.
- **Requests in order.** The daemon carries out one request at a time per connection and
  replies before reading the next, so a client's input reaches the pane in the order it
  was sent. Replies come in request order.
- **Bad input.** A field out of range is an `ERROR_CODE_INVALID_REQUEST` reply. A request
  of a kind the daemon doesn't know, such as one from a later minor version, is
  `ERROR_CODE_UNSUPPORTED`. A frame that doesn't decode, or a second hello, closes the
  connection: without a request id there's no reply to send.
- **Ids.** Session and pane ids are never reused while the daemon runs. A killed pane is
  `ERROR_CODE_PANE_EXITED`; `ERROR_CODE_PANE_NOT_FOUND` means no pane ever had the id.
- **Names.** No two sessions share a name; creating one with a name in use is
  `ERROR_CODE_NAME_TAKEN`, and the name is free again once its session ends. A session
  created without a name is named by its id, so a name of only digits is
  `ERROR_CODE_INVALID_REQUEST`, as is one over 256 bytes or with control characters.
- **Events.** After `Attach`'s reply, the client gets the pane's events: a `ScreenUpdate`
  when rows, the cursor or the size change (all rows the first time), `TitleChanged`
  (also on attach, if the program set a title), `PaneExited` (also on attach, if it
  already exited), and last `PaneClosed`, once the pane is killed or fails. A slow client
  gets the latest screen, never a backlog. Attaching again starts over with every row.
- **Pacing.** A client that draws attaches with `paced`: after each round of events the
  daemon waits for its `ScreenShown` before sending more, so a flooding pane costs one
  update per frame drawn. A repeated `ScreenShown` before the next round counts once.

### Changing the protocol

1. Edit `shoji.proto`. Add fields, messages, `oneof` cases and enum values; never renumber,
   remove or repurpose one. Document every addition in the schema.
2. Bump the minor version in `PROTOCOL_VERSION` (`crates/shoji-protocol/src/version.rs`)
   and its Swift twin, `WireProtocolVersion.current` (`app/Sources/ShojiProtocol/ProtocolVersion.swift`);
   a change that isn't an addition needs a new major version and a `shoji.v2` package.
3. Add a sample of each new message or case to `crates/shoji-protocol/tests/fixtures.rs`,
   and tag new requests in `Access`.
4. Run `cargo xtask codegen`, review the generated diff and the fixtures, then
   `cargo xtask check`.

## Rules

### 1. One schema, one source of truth
Message types are defined **once**. The Rust crate `shoji-protocol` is the source of truth
unless an ADR says otherwise. The Swift side is **generated** from it or from a shared
schema, never hand-mirrored. If you find yourself editing the same message shape in two
languages by hand, stop: that's leakage.

### 2. Messages speak the domain, not the internals
Messages use [glossary](glossary.md) concepts (sessions, panes, layouts, grid sizes), not
serialized internal structs. Internal types convert to and from protocol types **at the
boundary** (see [../principles/layers-and-abstractions.md](../principles/layers-and-abstractions.md#4-convert-at-the-boundary-once)),
so internals can change without a protocol change.

### 3. Versioned, with a handshake
- Every connection starts with a handshake: protocol version and capabilities from both sides.
- **Additive changes** (new optional fields, new message types, new enum cases that old clients can ignore) keep the version compatible.
- **Breaking changes** (removing or repurposing fields, changing meaning) bump the major version. The app must handle "daemon is older or newer" with a clear message, because the daemon may outlive an app update.
- **Never repurpose** a field or enum value. Add a new one.

### 4. Requests are correlated, and idempotent where possible
- Every request carries a client-chosen id; replies echo it.
- Design requests to be **idempotent** ("ensure pane 3 is closed", "set focus to pane 5") so retries after a reconnect are safe. See [../principles/errors.md](../principles/errors.md#1-define-errors-out-of-existence).

### 5. Streams are coalesced and bounded
Screen updates are **state**, not a log: a client that falls behind receives the
**latest** state of dirty regions, not a backlog. Event streams to agents are bounded and
signal when events were dropped. See [../rust/async-and-concurrency.md](../rust/async-and-concurrency.md#5-bound-every-channel-and-decide-the-overflow-policy).

### 6. Test the contract on both sides
- Rust has round-trip property tests and fuzzing for the decoder.
- A set of **golden fixture files** (encoded messages with their expected decoded meaning) is checked in. Rust tests verify it encodes them; Swift tests verify it decodes them. Changing encoding means updating fixtures, and both sides' tests catch drift.

### 7. The agent surface is first-class
- Every capability is reachable through the protocol **and** the CLI (`shoji … --json` for machine-readable output).
- Agent-relevant operations get stable, documented semantics: send input, capture pane text, wait for output matching a pattern, wait for a command to finish (with exit code), subscribe to events.
- Message and field names are self-explanatory. An agent reading the schema should understand it.

### 8. Validate everything from outside
Every field from a client is untrusted: bounds-check sizes, ids and lengths; cap
message sizes (`MAX_FRAME_BYTES`); reject unknown required fields cleanly. Malformed input
yields an error reply, never a panic. See [security-and-privacy.md](security-and-privacy.md).

## Errors

Error replies are **structured** so both people and agents can act on them:

| Field | Purpose | Example |
|---|---|---|
| `code` | Stable, machine-matchable identifier (the `ErrorCode` enum); never changes meaning | `ERROR_CODE_PANE_NOT_FOUND`, `ERROR_CODE_VERSION_MISMATCH` |
| `message` | Human-readable explanation with context | `"pane 12 not found in session 'work'"` |
| `details` | Optional facts, as string pairs | `{ "pane": "12", "session": "work" }` |

Error codes are part of the protocol's compatibility promise: add new ones freely, never
change or reuse an existing one.

## Red flags

- The same message struct written by hand in Rust and Swift.
- Internal daemon types deriving `Serialize` and going straight onto the wire.
- A field whose meaning changed without a version bump.
- An unbounded per-client queue of screen updates.
- An app-only operation with no CLI or protocol equivalent.
- A decoder path that can panic.

## Related

- [README.md](README.md)
- [security-and-privacy.md](security-and-privacy.md)
- [../rust/error-handling.md](../rust/error-handling.md)
- [../swift/error-handling.md](../swift/error-handling.md)
