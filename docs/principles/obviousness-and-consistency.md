# Obviousness and consistency

> **Use this when:** something works but feels surprising, or you're choosing between "the way this codebase does it" and a new way.
> **Tier:** 3 (craft practice)

Code is **obvious** when a reader's first guess about what it does is correct. Code is
**consistent** when similar things are done in similar ways, so learning one part
teaches you the rest. Both reduce cognitive load and unknown unknowns.

## Rules

### 1. Follow existing conventions
Before adding something, look at how similar things are already done in this codebase
and do it the same way. **Consistency beats local improvement.** If you believe a
convention is wrong, change it **everywhere** (or write an ADR proposing to), not just in
your corner. Two ways of doing one thing is worse than either way alone.

### 2. Make the reader's first guess right
Things that make code non-obvious, with their fixes:

| Non-obvious | Fix |
|---|---|
| Generic containers for meaningful data: `(u16, u16)`, `[String: Any]` | A named type: `GridSize { rows, cols }` |
| Event-driven flow where it's unclear who handles what | Document the handler wiring at the registration site |
| A declared type that differs from the real type | Declare the real type |
| Code that violates the reader's expectations (a getter that does I/O) | Rename, or restructure |
| Magic numbers: `if n > 4096` | Named, documented constant: `MAX_FRAME_BYTES` |

### 3. Prefer the language's idioms to cleverness
Idiomatic code is obvious to anyone who knows the language. Clever code is obvious only
to its author, and only for a week. See [../rust](../rust/README.md) and [../swift](../swift/README.md).

### 4. Formatting is automated
`rustfmt` and `swift-format` decide formatting. Never hand-align or argue about it.
Configs live in the repo root.

### 5. Keep symmetry
Paired operations get paired names and live together: `open`/`close`,
`attach`/`detach`, `subscribe`/`unsubscribe`, `begin`/`end`. If you add one half,
add (or explicitly rule out) the other.

### 6. Organize files predictably
Within a file: public interface first, then private helpers, roughly in the order a
reader needs them. Related things live near each other. Don't scatter one concept across
files that "group by kind" (all enums in `enums.rs`, all errors in `errors.swift`).

## Red flags

- **Nonobvious code**: you needed to read it twice.
- A second way of doing something the codebase already does one way.
- A tuple or dictionary carrying domain meaning.
- An unexplained numeric literal.
- Files named `utils`, `helpers`, `common`, `misc`, `types`.

## Related

- [naming.md](naming.md)
- [complexity.md](complexity.md)
