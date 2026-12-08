# Rust: style and naming

> **Use this when:** naming any Rust item, or wondering how something "should look" in Rust.
> **Tier:** 1 (language idiom). General naming principles: [../principles/naming.md](../principles/naming.md).

## Formatting

`rustfmt` with the repo's `rustfmt.toml` decides formatting. Don't hand-format, and don't
reformat code you aren't otherwise changing (it buries the real diff).

## Casing

| Item | Convention | Example |
|---|---|---|
| Crates, modules, functions, methods, locals, fields | `snake_case` | `shoji_protocol`, `send_input` |
| Types, traits, enum variants | `UpperCamelCase` | `PaneSpec`, `Restart::OnExit` |
| Constants, statics | `SCREAMING_SNAKE_CASE` | `MAX_FRAME_BYTES` |
| Type parameters | short `UpperCamelCase`, usually one letter | `T`, `S: Sink` |
| Lifetimes | short lowercase | `'a`, `'buf` |
| Features | plain words, no `use-`/`with-` prefix | `tracing`, not `use-tracing` |

**Acronyms are one word:** `PtyFd`, `VtParser`, `Uuid`, `HttpClient`, not `PTYFd` or `VTParser`.
In `snake_case`, lowercase: `pty_fd`.

## Conversion names

| Prefix | Cost | Ownership | Example |
|---|---|---|---|
| `as_` | Free | borrowed → borrowed | `str::as_bytes()` |
| `to_` | Expensive | borrowed → owned (or borrowed → borrowed, non-trivially) | `str::to_owned()`, `Path::to_string_lossy()` |
| `into_` | Variable | owned → owned (consumes `self`) | `String::into_bytes()` |

- `as_` and `into_` usually **reduce** abstraction (expose or unwrap the representation). `to_` usually stays at the same level.
- Prefer implementing **`From` / `TryFrom` / `AsRef`** over ad-hoc conversion methods when the conversion is canonical.
- An `into_inner()` method returns the wrapped value of a wrapper type.

## Getters

- **No `get_` prefix**: `fn title(&self) -> &str`, not `get_title`.
- Mutable getter: `_mut` suffix, as in `fn title_mut(&mut self) -> &mut String`.
- Use `get` only when there's one obvious thing to get (`Cell::get`) or for fallible lookups (`map.get(&key)`).
- Setters are rare in good Rust. Prefer constructing values correctly, or operations with meaning (`rename`, not `set_name`).

## Iterators

- Methods: `iter()` (`&T`), `iter_mut()` (`&mut T`), `into_iter()` (`T`).
- Iterator types are named after their method: `Iter`, `IterMut`, `IntoIter`. Domain iterators are named after what they yield: `fn panes(&self) -> Panes<'_>`.
- Return `impl Iterator<Item = …>` from functions unless callers need the concrete type.

## Constructors and builders

- `new` is the primary constructor. Other constructors: `with_…` (with a specific option), `from_…` (from another representation, when `From` doesn't fit).
- Complex construction uses a builder: `PaneSpec::builder()…build()`, with the builder type named `PaneSpecBuilder`.
- Implement `Default` when there's an obvious default; then `new()` with no arguments should equal `default()`.

## Word order and stutter

- Keep word order consistent within a family: `ParseTemplateError`, `ParseConfigError`, not `TemplateParseError` beside `ParseConfigError`.
- **Avoid stutter** when items are used through their module path: `template::Error` reads better than `template::TemplateError`. If the type is usually imported bare (`use shoji_protocol::PaneId;`), the full name is fine. Pick one style per crate and stay consistent.

## Imports

- Group: `std`/`core` → external crates → `crate::` / `super::`. rustfmt orders within groups.
- No glob imports (`use foo::*`) except preludes and `use super::*;` inside `#[cfg(test)] mod tests`.
- Import types; call functions through their module (`pty::open(…)`) when it clarifies where they come from.

## Red flags

- `get_` prefixes, `PTY`/`VT` all-caps in type names.
- `to_` methods that are free or `as_` methods that allocate.
- Hand-formatted code fighting rustfmt.
- Glob imports in non-test code.

## Related

- [api-design.md](api-design.md)
- [../principles/naming.md](../principles/naming.md)
