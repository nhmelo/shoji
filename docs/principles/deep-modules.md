# Deep modules

> **Use this when:** designing or reshaping any module: a function, type, trait/protocol, file, crate, Swift package or process.
> **Tier:** 2 (design principle)

A **module** is anything with an interface and an implementation. The interface is
what users must know; the implementation is what they don't. A module's value is the
complexity it **hides**, minus the complexity its interface **adds**.

```
      Deep module                       Shallow module
  ┌───────────────────┐            ┌──────────────────────────────┐
  │  small interface  │            │       large interface        │
  ├───────────────────┤            ├──────────────────────────────┤
  │                   │            │  little implementation       │
  │   substantial     │            └──────────────────────────────┘
  │  implementation   │
  │                   │
  └───────────────────┘
```

The classic deep module is a Unix file descriptor: five calls (`open`, `read`,
`write`, `lseek`, `close`) hide filesystems, caching, devices and permissions.

## Rules

### 1. Make modules deep
Give each module a **small, simple interface** over a **substantial implementation**.
If the interface is nearly as complicated as the implementation, the module isn't
pulling its weight. Merge it into its caller or give it more responsibility.

```rust
// ❌ Shallow: callers must know the PTY dance and do it in the right order.
let (master, slave) = pty::open()?;
pty::set_window_size(&master, rows, cols)?;
let child = pty::fork_exec(&slave, &cmd, &env, &cwd)?;
pty::close_slave(slave);

// ✅ Deep: one call, the ordering and fd hygiene are hidden.
let pane = Pane::spawn(PaneSpec { command, cwd, env, size })?;
```

### 2. Count the *whole* interface, including the informal parts
An interface is more than signatures. It includes **ordering requirements** ("call
`attach` before `resize`"), **side effects**, **threading rules**, **performance
characteristics** and **error cases**. Each one is something every caller must learn.
Remove them where you can: make operations order-independent, idempotent, or
enforced by types.

### 3. Avoid "classitis"
Many tiny types that each do almost nothing (a `PaneIdProvider`, a `PaneFactory`, a
`PaneManager` and a `PaneService`) add interfaces without hiding anything. Prefer
fewer, deeper types. Introduce a new type when it **hides a decision** or
**enforces an invariant**, not to make a function shorter.

### 4. Make interfaces somewhat general-purpose
Design the interface for the *general shape* of today's needs, and implement only
what's needed today. General-purpose interfaces tend to be simpler and deeper
than special-purpose ones. Ask:

- What is the **simplest interface** that covers all my current needs?
- In how many situations will this method be used? (If one, it's probably too special.)
- Is the API **easy to use for my current needs**? (If not, it's too general.)

❌ `fn send_ctrl_c_to_focused_pane()`, `fn send_enter_to_pane(id)`, `fn type_text_into_pane(id, s)`
✅ `fn send_input(&self, pane: PaneId, input: Input)`

### 5. Make the common case trivial
Choose defaults so the most frequent use needs the fewest arguments. A user who wants
"a shell in my home directory" shouldn't have to construct an environment, a size and a
command line.

### 6. Pull complexity downward
When complexity is unavoidable, the **module** should absorb it, not its callers.
It's more important for a module to have a simple interface than a simple
implementation, because a module has one implementation and many callers.
Exposing a config knob is often a way of *not* deciding. Only expose it if callers
genuinely know better than the module.

❌ `Scrollback::new(capacity_lines, chunk_size, compaction_threshold)`
✅ `Scrollback::new(limit: ScrollbackLimit)`. Chunking and compaction are internal decisions.

### 7. Decide "together or apart" deliberately
**Combine** pieces when they share information, when combining simplifies the interface,
or when it removes duplication. **Separate** pieces when one is general-purpose and the
other special-purpose, or when they're unrelated. Don't split just because the code
is long. Splitting code that must be read together is worse than a long function.

## Red flags

- **Shallow module**: interface about as complicated as the implementation.
- A type whose methods each just call one method on a field (see [layers-and-abstractions.md](layers-and-abstractions.md)).
- Callers must call methods in a specific order to get correct behavior.
- A configuration parameter whose correct value the caller can't reasonably know.
- A new type introduced only to shorten a function.

## Related

- [information-hiding.md](information-hiding.md): what to hide
- [layers-and-abstractions.md](layers-and-abstractions.md): how layers stack
- [../rust/modules-and-crates.md](../rust/modules-and-crates.md), [../swift/modules-and-packages.md](../swift/modules-and-packages.md): applying this to crates and packages
