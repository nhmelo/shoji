# Information hiding

> **Use this when:** deciding what goes in which module, what to make public, or when two modules seem to "know" the same thing.
> **Tier:** 2 (design principle)

Each module should encapsulate a few **design decisions**: a data format, an
algorithm, a protocol detail, a lifecycle. Those decisions should be invisible from
outside. Hidden decisions can change without touching anyone else. Exposed decisions
are frozen.

## Rules

### 1. Hide design decisions, not just fields
Private fields are the mechanism. The goal is that **knowledge** lives in one place.
Ask of every module: *what decision does this hide?* If the answer is "nothing", it's a
shallow module (see [deep-modules.md](deep-modules.md)).

Decisions shoji must hide:
- How screen state is diffed and encoded for the wire (only the protocol crate knows).
- How scrollback is stored and compacted (only the scrollback module knows).
- How a template file maps to spawn operations (only the template module knows).
- How libghostty is called (only the VT wrapper knows).

### 2. Eliminate information leakage
**Leakage** is when one design decision is reflected in more than one module, so
changing it means changing all of them. It can happen without any shared code:
two modules that both "know" a file format have leaked it to each other.

❌ The daemon writes length-prefixed JSON frames. The Swift client parses the same
framing by hand. Changing framing means changing both, and nothing checks they agree.
✅ Framing and message types are defined once (see [../architecture/ipc-protocol.md](../architecture/ipc-protocol.md)) and each side uses generated or shared code.

Fixes for leakage: merge the modules that share the knowledge, pull the knowledge
into a new module that both use, or define it once and generate the rest.

### 3. Don't decompose by time order
**Temporal decomposition** structures code by the order things happen (first read the
config, then parse it, then validate it, then apply it) instead of by **what knowledge each
piece needs**. It spreads one decision (the config format) across several modules.
Structure around knowledge: one module owns "the template format", whatever order
it's used in.

### 4. Don't overexpose
Callers of common operations shouldn't have to learn about rare features. If 95% of
callers just want `Pane::spawn(spec)`, the knobs for the other 5% go in the
spec's optional fields or a builder, not as required parameters.

### 5. Use the narrowest visibility that works
- **Rust:** private by default, `pub(crate)` for crate internals, `pub` only for the crate's real interface. See [../rust/modules-and-crates.md](../rust/modules-and-crates.md).
- **Swift:** `private` by default, `internal` as the module's interface, `public` only for package APIs. See [../swift/api-design.md](../swift/api-design.md).

Widening visibility is easy later; narrowing it is a breaking change.

### 6. Don't leak representation through accessors
A getter that returns a mutable reference to internal storage, or a type that only
exists to mirror a struct's fields, publishes the representation. Expose
**operations** ("append output", "lines in range") rather than containers.

## Red flags

- **Information leakage**: the same constant, format or rule appears in two modules.
- **Temporal decomposition**: module names like `reader`, `parser`, `writer` for one concept.
- **Overexposure**: callers must set rarely-needed options to use the common path.
- Everything is `pub` / `public` "for convenience".
- A change to one module's internals forces a change in another.

## Related

- [deep-modules.md](deep-modules.md)
- [layers-and-abstractions.md](layers-and-abstractions.md)
- [../architecture/ipc-protocol.md](../architecture/ipc-protocol.md): the biggest leakage risk in shoji
