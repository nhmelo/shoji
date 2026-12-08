# Functions

> **Use this when:** writing a function or method, deciding whether to split one, or designing its parameters.
> **Tier:** 3 (craft practice). Where this conflicts with [deep-modules.md](deep-modules.md), depth wins.

## Rules

### 1. Do one coherent thing at one level of abstraction
A function should have one purpose you can state in a sentence, and its body should
operate at **one level of abstraction**: either orchestrating high-level steps, or
doing low-level detail, not both. Mixing levels forces the reader to switch mental
gears constantly.

```rust
// ❌ Mixes orchestration with byte-level detail.
fn restore_session(t: &Template) -> Result<Session> {
    let mut session = Session::new(&t.name);
    for spec in &t.panes {
        let mut argv = Vec::new();
        for part in spec.command.split(' ') { argv.push(CString::new(part)?); }
        // ... 30 more lines of fork/exec detail ...
    }
    Ok(session)
}

// ✅ One level: orchestration. Detail lives in Pane::spawn.
fn restore_session(t: &Template) -> Result<Session> {
    let mut session = Session::new(&t.name);
    for spec in &t.panes {
        session.add_pane(Pane::spawn(spec)?);
    }
    session.apply_layout(&t.layout)?;
    Ok(session)
}
```

### 2. Length is not the measure; depth is
**Don't split a function just because it's long.** Split when the extracted piece:
- is a **clean abstraction** you can understand without reading its caller, *and*
- has a simple interface (few parameters, no shared mutable state with the caller).

**Don't** split into pieces that can only be understood together ("conjoined
methods"). A 60-line function that reads top to bottom beats five 12-line functions
you must jump between to follow one idea.

### 3. Few parameters, each meaningful
- Zero to three parameters is ideal. More usually means some of them belong together: group them into a type (`PaneSpec`, `GridSize`).
- **No boolean flag parameters.** `spawn(spec, true)` is unreadable at the call site. Use an enum (`Restart::OnExit`) or two functions. (Swift argument labels help, but an enum still wins for anything that might grow.)
- No output parameters, except buffer reuse in measured hot paths (see [../rust/performance.md](../rust/performance.md)).

### 4. No hidden side effects
A function does what its name says and **nothing else** the caller wouldn't expect.
`pane_title()` must not resize the pane. Keep **commands** (change state) and
**queries** (return information) separate where practical.

### 5. Exit early, nest shallowly
Handle preconditions and edge cases first with early returns (`?`, `let … else`,
`guard`), so the main path reads straight down without deep indentation.

### 6. Separate logic from effects
Put decisions in **pure functions** (input → output, no I/O) and keep I/O at the edges.
Pure logic is trivial to test and reason about. Example: computing a layout from a
template and a window size is pure; applying it to real PTYs is the effect.

## Red flags

- **Conjoined methods**: you can't understand one without reading the other.
- A boolean literal argument at a call site.
- More than ~4 parameters.
- A function whose name doesn't mention one of its side effects.
- Deep nesting (more than ~3 levels) in the main path.

## Related

- [deep-modules.md](deep-modules.md)
- [naming.md](naming.md)
- [testing.md](testing.md)
