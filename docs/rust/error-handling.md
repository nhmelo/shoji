# Rust: error handling

> **Use this when:** writing a fallible function, defining an error type, or reaching for `unwrap`, `expect` or `panic!`.
> **Tier:** 1 (language idiom). Principles: [../principles/errors.md](../principles/errors.md).

## Rules

### 1. `Result` for failures, panics for bugs
- **Expected failures** (missing file, exited process, bad template, closed socket) return `Result<T, E>`.
- **Panics mean "this is a bug; stop"**: a broken invariant or impossible state. Never panic on input the environment or a user can produce. Never use panics as a way to propagate errors.
- First ask whether the type system can make the bug impossible. Prefer that to a runtime panic.

### 2. No `unwrap()` outside tests
- `unwrap()` hides the reasoning. It's denied by clippy in non-test code.
- When something truly can't fail, use **`expect`** with a message that states the invariant, phrased as the reason it holds:
  ```rust
  let size = GridSize::new(rows, cols).expect("rows and cols were clamped to >= 1 above");
  ```
- In tests, `unwrap()`/`expect()` are fine, or return `Result` from the test and use `?`.

### 3. Library crates define concrete error types
Every crate except binaries' top-level code defines its own errors with `thiserror`:

```rust
/// Errors from loading a workspace template.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TemplateError {
    #[error("template '{name}' not found in {dir}")]
    NotFound { name: String, dir: PathBuf },

    #[error("invalid template at line {line}")]
    Parse { line: usize, #[source] source: toml::de::Error },

    #[error("pane '{pane}' has an empty command")]
    EmptyCommand { pane: String },
}
```

- **Variants are things callers might handle differently.** If no caller would ever distinguish two variants, merge them.
- When one operation has many failure sources, a struct with a `kind()` method can be cleaner than a large enum.
- **Messages:** lowercase, no trailing punctuation, concise. They get chained: `"loading template 'work': invalid template at line 4: expected '='"`.
- **Chain, don't duplicate:** expose the cause via `#[source]` / `#[from]` and **don't** also format it into your own message, or it prints twice.
- Error types are `Send + Sync + 'static` so they cross tasks.

### 4. Binaries use `anyhow` at the top
`shojid`'s and the CLI's `main` and top-level command functions may use `anyhow::Result`
with `.context("…")` / `.with_context(|| format!(…))` to add what was being attempted.
Don't use `anyhow` in library crates: it erases types callers might need to match on.

### 5. Add context at meaningful boundaries
Each layer adds what *it* was doing, once:
```rust
let template = Template::load(&path)
    .with_context(|| format!("loading template '{}'", name))?;
```
Don't add context at every `?`. Add it where the vocabulary changes.

### 6. Handle once, log at the handler
Propagate with `?` until the place that decides what to do (retry, report to the client,
mark the pane failed). Log **there**, not on the way up. See [../principles/errors.md](../principles/errors.md#5-handle-each-error-once).

### 7. Don't use `Option` to mean failure
`Option` means "may be absent" (a normal outcome). If something went *wrong*, return
`Result` with a reason.

## Daemon resilience

`shojid` owns every shell the user has open. **If it dies, all their processes die.**
That makes its error policy stricter than usual:

- **Panics in the daemon are severe bugs.** Treat any `expect`/indexing/arithmetic that could panic with extra suspicion. Use `get()` over `[i]` and checked arithmetic on values derived from external input (PTY sizes, protocol fields, template contents).
- **Contain failures per session and per client.** Each session and each client connection runs in its own task(s). An error in one is reported to that client and doesn't affect others.
- **Don't use `catch_unwind` as error handling.** tokio will surface a panicking task as a `JoinError`. The owning supervisor logs it at `error` with full context, marks the affected session failed, and keeps the daemon running. That is damage control for a bug that must still be fixed, not a recovery strategy.
- **Malformed client input is a failure, never a panic.** The protocol decoder returns errors; it's fuzzed (see [testing.md](testing.md#fuzzing)).
- Keep `panic = "unwind"` for `shojid` so the above works. Panics must never cross FFI (see [unsafe-and-ffi.md](unsafe-and-ffi.md#5-never-unwind-across-ffi)).

## Red flags

- `unwrap()` in non-test code; `expect("")` or `expect("failed")`.
- `Box<dyn Error>` or `anyhow::Error` in a library crate's public API.
- An error enum with a `Other(String)` catch-all used for real cases.
- An error message that includes its source's message *and* sets `#[source]`.
- Indexing (`v[i]`) on daemon data that came from outside.

## Related

- [../principles/errors.md](../principles/errors.md)
- [async-and-concurrency.md](async-and-concurrency.md#4-every-task-has-an-owner)
- [../architecture/ipc-protocol.md](../architecture/ipc-protocol.md#errors)
