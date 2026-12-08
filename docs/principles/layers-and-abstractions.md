# Layers and abstractions

> **Use this when:** adding a wrapper, adapter, facade, decorator, "manager" or "service", passing a value through several layers, or calling across a component boundary.
> **Tier:** 2 (design principle)

Well-designed systems are layered, and **each layer provides a different
abstraction** from the ones above and below it. When two adjacent layers offer
nearly the same abstraction, one of them is probably adding interface without adding
value.

```
Agent / CLI command   "start my 'work' template"
      ↓
Daemon API            sessions, panes, layouts, templates
      ↓
Pane                  a running program with a screen and scrollback
      ↓
PTY + VT engine       file descriptors, bytes, escape sequences
```

Each arrow should cross into a **new vocabulary**. If a layer's methods look like
the layer below with the names changed, something is wrong.

## Rules

### 1. No pass-through methods
A **pass-through method** does nothing except call another method with the same or a
similar signature. It adds an interface to learn and hides nothing.

```swift
// ❌ Pass-through: WorkspaceController adds nothing over SessionClient.
final class WorkspaceController {
    private let client: SessionClient
    func closePane(_ id: PaneID) async throws { try await client.closePane(id) }
    func resizePane(_ id: PaneID, to size: GridSize) async throws { try await client.resizePane(id, to: size) }
}
```

Fixes, in order of preference:
1. **Redistribute responsibility** so each layer does real work (e.g. the controller decides *which* pane to close and what focus does next).
2. **Expose the lower layer directly** to callers that need it.
3. **Merge** the two layers.

**Not** pass-throughs (these are fine):
- **Dispatchers** that select among several implementations behind one signature.
- **Required trait/protocol conformances** whose signature is fixed by the interface.
- **Safety wrappers** that turn an unsafe or C API into a safe one. They add the safety guarantee, which is real value (see [../rust/unsafe-and-ffi.md](../rust/unsafe-and-ffi.md)).

### 2. No pass-through variables
A **pass-through variable** is threaded through a chain of functions that don't use
it, just to reach one that does. Every function in the chain gains a parameter and a
dependency it doesn't care about.

Fixes:
- Put it in an object that's **already passed** through the chain.
- Introduce a **context** struct (e.g. `DaemonContext` with config, clock, metrics) created once at startup and passed to the components that need it. Keep it small and don't let it become a grab-bag.
- Never use mutable globals to dodge the problem. See [../rust/api-design.md](../rust/api-design.md) and [../swift/api-design.md](../swift/api-design.md).

### 3. Be skeptical of wrappers and decorators
A wrapper that adds one small behavior to a large interface forces you to forward
every method you don't change, which means lots of pass-throughs. Before writing one, ask:
- Could the behavior go **into the underlying type**?
- Could it go **into the caller** that needs it?
- Could it be a **standalone function** instead of a wrapping type?

### 4. Convert at the boundary, once
Each component has its own vocabulary. Convert between vocabularies **at the
boundary** and nowhere else:
- Wire/protocol types are converted to domain types where messages are decoded. Protocol types don't leak into core logic.
- Domain types are converted to view models where the UI consumes them. AppKit views don't see protocol types.

### 5. Implementation should differ from interface
If a type's implementation is a 1:1 mirror of its interface (every method maps to exactly
one call), the abstraction is shallow. A good layer *transforms*: it combines calls,
hides sequencing, enforces invariants, or changes vocabulary.

## Red flags

- **Pass-through method**: body is a single forwarding call with matching arguments.
- **Pass-through variable**: a parameter a function only forwards.
- Names ending in `Manager`, `Handler`, `Service`, `Helper` with no clear abstraction behind them.
- Adjacent layers whose method lists look the same.
- Protocol/wire types appearing in UI code or deep in core logic.

## Related

- [deep-modules.md](deep-modules.md)
- [information-hiding.md](information-hiding.md)
- [../architecture/README.md](../architecture/README.md): shoji's actual layers
