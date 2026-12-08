# Rust: types and ownership

> **Use this when:** modeling state, choosing between borrowing, cloning, `Arc` and interior mutability, or fighting the borrow checker.
> **Tier:** 1 (language idiom)

## Rules

### 1. Make invalid states unrepresentable
Use the type system so wrong states **don't compile**, instead of checking them at runtime.

```rust
// ❌ Flags and options that can contradict each other.
struct Pane {
    running: bool,
    exit_code: Option<i32>,   // Some while running?
    pid: Option<u32>,         // None while running?
}

// ✅ Each state carries exactly its data.
enum PaneState {
    Starting,
    Running { pid: Pid },
    Exited { status: ExitStatus, at: Instant },
}
```

- **Enums with data** for lifecycles and alternatives.
- **Newtypes with validating constructors** for constrained values (`GridSize` can't be 0×0).
- **Typestate** (`Session<Detached>` vs `Session<Attached>`) only when misuse is likely and costly. It adds generic noise, so don't overuse it.

### 2. Match exhaustively on your own enums
Don't use a `_ =>` wildcard arm on enums shoji defines. When a variant is added, the compiler
should point at every place that must decide what to do. (Wildcards are fine for foreign
`#[non_exhaustive]` enums, where they're required.)

### 3. Borrow first, clone deliberately
- Default to borrowing. Clone when you **need** an independent copy.
- A `.clone()` added only to make the borrow checker stop complaining is a signal the **ownership design** is off. Ask who should own this data.
- Cheap clones (`Arc`, small `Copy` types) are fine. Cloning a `Vec` or `String` in a loop or hot path is not.

### 4. Choose shared ownership on purpose
| Need | Use |
|---|---|
| One owner | Plain value / `Box<T>` |
| Shared, immutable, across threads | `Arc<T>` |
| Shared, mutable, across threads | Message-passing to an owning task (preferred), or `Arc<Mutex<T>>` |
| Read-mostly config swapped at runtime | `Arc<T>` replaced wholesale (e.g. `arc-swap`) |
| Maybe-borrowed, maybe-owned | `Cow<'_, T>` |

Avoid `Rc<RefCell<T>>` webs and `Arc<Mutex<…>>` everywhere. They hide who changes what.
Prefer **one owner per piece of state** (often a task, see
[async-and-concurrency.md](async-and-concurrency.md#2-prefer-owned-state-and-messages-over-shared-locks))
and refer to things by **id** (`PaneId`) rather than by shared pointer.

### 5. Long-lived structs own; short-lived views borrow
Structs that live a long time (sessions, panes) own their data. Lifetimes on structs
are for **short-lived views** (`ScreenView<'a>`, parsers over a buffer). If you're adding
lifetime parameters to a long-lived type, reconsider.

### 6. Interior mutability needs a reason
`Cell`, `RefCell`, `Mutex` inside a type mean "this changes behind `&self`". That's
surprising. Use it only when the alternative (`&mut self`) genuinely doesn't work, and
document why on the field.

### 7. No lossy `as` casts on numbers
`as` silently truncates and wraps. Use `u16::try_from(x)?` or `.try_into()`, or a checked
or saturating method that states the intent (`saturating_sub`, `checked_add`). Use `as`
only for widening casts that can't lose data, or with a comment.

### 8. Use the language's control-flow helpers for clarity
- `let … else` for early returns: `let Some(pane) = panes.get(id) else { return Ok(()) };`
- `?` for propagation.
- `Option`/`Result` combinators (`map`, `and_then`, `ok_or_else`) when they read better than a `match`, and `match` when they don't. Readability decides.

## Red flags

- `bool` + `Option` fields that only make sense in certain combinations.
- `_ =>` arms on shoji's own enums.
- `.clone()` in a loop or right before a borrow error would have occurred.
- `Arc<Mutex<…>>` on more than a couple of things.
- `as u16` / `as usize` on values from outside.

## Related

- [api-design.md](api-design.md)
- [async-and-concurrency.md](async-and-concurrency.md)
- [performance.md](performance.md)
