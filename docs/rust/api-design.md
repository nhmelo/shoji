# Rust: API design

> **Use this when:** designing a `pub` / `pub(crate)` type, function or trait, or writing doc comments.
> **Tier:** 1 (language idiom). Builds on [../principles/deep-modules.md](../principles/deep-modules.md).

## Rules

### 1. Implement the common traits eagerly
Public types should implement every standard trait that makes sense, because users can't add
them later (orphan rule):
- **`Debug`**: always, for every public type. Hand-implement it to redact secrets or huge buffers.
- `Clone`, `Copy` (small plain data), `PartialEq`/`Eq`, `Hash`, `PartialOrd`/`Ord`, `Default`: when meaningful.
- **`Display`**: for types that have a natural user-facing form (ids, errors).
- `Send` + `Sync`: keep types thread-safe unless there's a reason. Assert it in a test if it matters: `fn assert_send<T: Send>() {}`.
- `serde::{Serialize, Deserialize}`: only on types that are *meant* to be serialized (protocol, template, config), not on internal state.

### 2. Let types carry meaning
- **Newtypes** for ids and units: `struct PaneId(u64)`, `struct Rows(u16)`. Never pass a bare `u64` that could be any id.
- **Enums instead of `bool` or stringly-typed parameters**: `Restart::Never | OnFailure | Always`, not `restart: bool`.
- **`Option<T>`** only when absence is meaningful. Document what `None` means.
- See [types-and-ownership.md](types-and-ownership.md#1-make-invalid-states-unrepresentable).

### 3. Accept flexible inputs; return concrete outputs
- Take borrowed slices, not owned containers: `&str` not `&String`, `&[T]` not `&Vec<T>`, `&Path` not `&PathBuf`.
- Use `impl AsRef<Path>` / `impl Into<String>` for ergonomic constructors where it clearly helps. Don't sprinkle generics everywhere (each one costs compile time and readability).
- Take ownership (`T`) when the function **stores** the value; borrow (`&T`) when it only reads it.
- Return concrete types or `impl Trait`; avoid returning `Box<dyn Trait>` unless you need heterogeneity.

### 4. Prefer concrete types → generics → trait objects
Reach for abstraction only as needed:
1. **Concrete type**: the default.
2. **Generic** (`T: Trait`): when there are several real implementations and performance matters.
3. **`dyn Trait`**: when you need runtime heterogeneity (a list of different pane backends).

Don't create a trait with one implementation "for testability". Test against the real
type, or fake at a genuine boundary (PTY, clock, socket). See [../principles/testing.md](../principles/testing.md#5-use-test-doubles-only-at-boundaries-you-own).

### 5. Essential functionality is inherent
Core operations are inherent methods (`impl Pane { fn send_input… }`), not hidden in a
trait the user must import. Traits are for abstraction across types.

### 6. Protect invariants with privacy
- Struct fields are **private** unless the struct is plain data with no invariants.
- Constructors validate; afterwards the value is always valid.
- Use `#[non_exhaustive]` on public enums and structs in crates others depend on (especially `shoji-protocol`) so adding a variant isn't a breaking change.
- **Seal** traits that outside code shouldn't implement.

### 7. Mark results that matter `#[must_use]`
Functions whose return value must not be ignored (builders, guards, computed values
from pure functions) get `#[must_use]`. `Result` is already must-use.

### 8. No global mutable state
No `static mut`, and no `lazy_static`/`OnceLock` holding mutable app state. Pass
dependencies explicitly or through a small context (see
[../principles/layers-and-abstractions.md](../principles/layers-and-abstractions.md#2-no-pass-through-variables)).
`OnceLock` for genuinely immutable, process-wide data (compiled regexes, tables) is fine.

## Documentation

Every `pub` item gets a `///` doc comment. Library crates enable `#![warn(missing_docs)]`.
Each crate has a `//!` crate-level doc explaining what it is and the main entry points.

```rust
/// Starts the program described by `spec` in a new pseudo-terminal.
///
/// The child inherits `spec.env` on top of the daemon's environment and starts
/// in `spec.cwd`. The returned pane is already sized to `spec.size`.
///
/// # Errors
///
/// Returns [`SpawnError::CommandNotFound`] if `spec.command` isn't on `PATH`,
/// and [`SpawnError::Pty`] if the system can't allocate a pseudo-terminal.
pub fn spawn(spec: &PaneSpec) -> Result<Pane, SpawnError> { … }
```

- **First line:** one-sentence summary, in the third person ("Starts…", "Returns…").
- **Sections** (use exactly these headings when relevant):
  - `# Errors`: when each error is returned. Required for every fallible `pub fn`.
  - `# Panics`: every way it can panic. Required if it can.
  - `# Safety`: the caller's obligations. Required for every `unsafe fn`.
  - `# Examples`: for important entry points. Doc examples are compiled and tested.
- Link types with intra-doc links: ``[`PaneSpec`]``.
- Follow [../principles/comments.md](../principles/comments.md): describe *what* and the contract, never the implementation.

## Red flags

- Public type without `Debug`.
- `bool` or `u64` parameters whose meaning depends on position.
- A trait with exactly one implementor and no external users.
- `pub` fields on a type with invariants.
- Missing `# Errors` / `# Panics` / `# Safety` sections.

## Related

- [style-and-naming.md](style-and-naming.md)
- [types-and-ownership.md](types-and-ownership.md)
- [error-handling.md](error-handling.md)
