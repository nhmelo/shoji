# IPC protocol

> **Use this when:** adding or changing any message between the daemon and its clients (app, CLI, agents), or anything that encodes or decodes them.

The protocol is shoji's **most important interface**: three components in two languages
depend on it, and agents build on it. It's also the biggest risk of
[information leakage](../principles/information-hiding.md#2-eliminate-information-leakage).
Treat every change to it as an API change.

> **Open decisions** (tracked in [ADR 0001](../decisions/0001-stack.md#open-questions)): the encoding (e.g. a compact binary encoding for screen updates and JSON for control and agent calls) and the schema/code-generation approach. The rules below hold whatever is chosen.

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
| `code` | Stable, machine-matchable identifier; never changes meaning | `pane_not_found`, `template_invalid`, `version_mismatch` |
| `message` | Human-readable explanation with context | `"pane 12 not found in session 'work'"` |
| `details` | Optional structured data | `{ "pane": 12, "session": "work" }` |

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
