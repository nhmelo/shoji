# Swift: memory and performance

> **Use this when:** dealing with closures and object lifetimes, hot paths outside the renderer, large data (scrollback, snapshots), or profiling.
> **Tier:** 1 (language idiom). Rendering specifics: [rendering-metal.md](rendering-metal.md).

## Rules

### 1. Know who owns whom (ARC)
- An object graph should have **clear owners**. Children don't strongly reference parents.
- **Delegates and back-references are `weak`** (or `unowned` only when the lifetime guarantee is obvious and documented).
- **Escaping closures that the object stores** (callbacks, stored tasks, observers) capture `[weak self]` to avoid cycles. Non-escaping closures (`map`, `forEach`) don't need it. Don't add `[weak self]` reflexively everywhere, because it obscures where cycles really are.
- Check for leaks with the Memory Graph debugger or Instruments' Leaks after adding new ownership relationships.

### 2. Value types, copy-on-write, and big data
- Standard collections are copy-on-write: copying is cheap until one copy mutates.
- Large structs that are copied and mutated in loops can copy more than you expect. Measure, and if needed keep the storage in a class behind a struct API (custom copy-on-write).
- **Snapshots from the daemon are immutable** and shared, never copied per consumer.

### 3. Terminal data is bytes, not `String`
Swift `String` is Unicode-correct, which makes byte-level work slow. Keep terminal and protocol
data as `[UInt8]`, `Data` or `UnsafeRawBufferPointer` (inside a bounded scope) until a
human-readable string is genuinely needed (window titles, UI labels).

### 4. Static dispatch on hot paths
- `final` classes and `private` methods let the compiler dispatch statically.
- Generics (`some P`) over existentials (`any P`) in per-cell and per-event code.
- Use cross-module `@inlinable` only when a profile shows call overhead across a module boundary; it freezes implementation into the interface.

### 5. Preallocate and reuse
`reserveCapacity` when sizes are known; `removeAll(keepingCapacity: true)` to reuse.
Avoid creating short-lived objects per event in input handling and update application.

### 6. Measure with Instruments
- **Time Profiler** for CPU hotspots, **Allocations** for churn, **Hangs**/**Animation Hitches** for main-thread stalls.
- Add `os_signpost` intervals around meaningful phases (decode update, apply to store, layout) so traces are readable.
- Performance work includes before/after numbers. Unmeasured optimizations are complexity.

### 7. Respect the main thread
Hangs and hitches are bugs. Anything that can take more than a fraction of a frame
(decoding, searching scrollback, parsing templates, file I/O) runs off the main actor.
See [concurrency.md](concurrency.md#10-the-main-actor-has-a-frame-budget).

## Red flags

- Strong delegate properties; stored closures capturing `self` strongly.
- `String` used for PTY bytes or protocol frames.
- `any Protocol` in a per-cell loop.
- Optimization without an Instruments trace or benchmark.
- Work on the main actor that scales with scrollback size.

## Related

- [rendering-metal.md](rendering-metal.md)
- [concurrency.md](concurrency.md)
- [../architecture/performance-budgets.md](../architecture/performance-budgets.md)
