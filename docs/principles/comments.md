# Comments

> **Use this when:** writing or reviewing any comment or doc comment, or deciding whether something needs one.
> **Tier:** 2 (design principle). Overrides the "code should explain itself" advice; see [README](README.md#when-rules-conflict).

Code tells you **what the machine does**. It can't tell you **what the author
intended**, **why this approach**, **what the abstraction means**, or **what the
caller may rely on**. That's the job of comments. Good comments reduce cognitive load
and turn unknown unknowns into known ones.

"Self-documenting code" is a goal for naming and structure, **not** an excuse to skip
interface comments. A function signature can't express units, ownership, ordering
requirements, error conditions or what `None` means.

## Two kinds of comment

| Kind | Where | Describes | Audience |
|---|---|---|---|
| **Interface comment** | On a type, function, module, field (`///`, `//!`) | *What* it does and *what callers may rely on*, never how | Users of the module |
| **Implementation comment** | Inside a body (`//`) | *Why* the code is this way; *what* a non-obvious block achieves | Maintainers of the module |

## Rules

### 1. Every interface gets a comment
Every type, function, method, module/file and non-obvious field that's visible outside its
immediate scope has a doc comment. It states:
- **What** it does or represents, at a higher level than the code.
- **Arguments and return values**: meaning, units, valid ranges, what empty/`None`/`nil` means.
- **Side effects, errors, panics/traps, preconditions**, and threading/actor requirements.
- **Ownership and lifetime** of anything borrowed or retained.

Language-specific formats are required: see [../rust/api-design.md](../rust/api-design.md#documentation) and [../swift/api-design.md](../swift/api-design.md#documentation).

### 2. Don't repeat the code
If the comment could be written by someone just reading the next line, delete it or
make it say something the code can't.

```rust
// ❌ Repeats the code.
// Increment the retry count.
retries += 1;

// ✅ Adds what the code can't say.
// Reads can return EAGAIN spuriously right after a resize (SIGWINCH races the
// read). Retry a bounded number of times before treating it as a real error.
retries += 1;
```

### 3. Lower-level comments add precision; higher-level comments add intuition
- **Precision** (next to declarations): units, inclusive/exclusive bounds, invariants, what `null` means, who frees what.
- **Intuition** (above blocks or on modules): what this achieves and why, in words a newcomer would use.

```rust
/// Rows of scrollback kept for this pane, *excluding* the visible screen.
/// Zero disables scrollback entirely; it never means "unlimited".
scrollback_rows: u32,
```

### 4. Interface comments must not describe the implementation
If an interface comment mentions internal data structures, helper names or
algorithms, the implementation is leaking into the abstraction. Callers shouldn't
need, or be able to depend on, that information.

### 5. Implementation comments explain *why*, not *how*
Comment a block's **purpose** and **non-obvious reasons**: workarounds, ordering
constraints, performance tricks, references to bugs or specs (e.g. "per the xterm
spec for DECSET 2004"). Don't narrate line by line.

### 6. Write the interface comment first
Before writing a function or type, write its interface comment. If it's hard to
describe simply, **the design is wrong**. Change the design, not the comment. This is
the cheapest design review there is.

### 7. Document cross-module decisions in one place
A decision that affects several modules (wire format, threading model, lifecycle)
goes in [../architecture](../architecture/README.md) or an [ADR](../decisions/README.md).
Code comments link to it instead of restating it.

### 8. Comments change with the code
A stale comment is worse than none: it creates false certainty. Any change that
makes a comment wrong updates it in the same commit. Reviewers check this.

### 9. No noise
- No commented-out code (version control remembers).
- No changelogs, bylines or dates in comments.
- No banner comments that restate the file name.
- `TODO` / `FIXME` must say **what** and **why**, and link an issue if it outlives the change: `// TODO(#42): handle DECSCUSR once libghostty exposes cursor style.`

### 10. If a comment is compensating for a bad name, fix the name too
Rename first. Then keep the comment only if it still adds information.

## Red flags

- **Comment repeats code**: says what the next line obviously does.
- **Implementation detail in interface comment**: mentions internals.
- **Hard to describe**: you need a long comment to explain a simple-sounding function (design smell).
- A public item with no doc comment.
- Comments that disagree with the code.

## Related

- [naming.md](naming.md)
- [../rust/api-design.md](../rust/api-design.md#documentation)
- [../swift/api-design.md](../swift/api-design.md#documentation)
