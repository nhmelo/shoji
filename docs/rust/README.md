# Rust guide

> **Use this when:** writing or reviewing any Rust in shoji (the daemon `shojid`, the CLI, the protocol crate, or the libghostty wrapper).

Rust idioms are **Tier 1**: they override the general principles where the two
disagree. Everything here assumes you've absorbed [../principles](../principles/README.md).

## Baseline

- **Edition 2024**, stable toolchain pinned in `rust-toolchain.toml`.
- **tokio** for async. One runtime, built in `main`.
- **`thiserror`** for library error types, **`anyhow`** only in binaries' top level.
- **`tracing`** for logs and spans. Never `println!` outside the CLI's user output.
- Lints are configured once in the workspace `Cargo.toml`: [tooling.md](tooling.md).

## Index

| Doc | Read when |
|---|---|
| [style-and-naming.md](style-and-naming.md) | Naming anything; casing; conversion and getter names |
| [api-design.md](api-design.md) | Designing a public type, function or trait; doc comments |
| [types-and-ownership.md](types-and-ownership.md) | Modeling state; borrowing vs cloning; making invalid states unrepresentable |
| [error-handling.md](error-handling.md) | `Result`, error types, `unwrap`/`expect`, panics, daemon resilience |
| [async-and-concurrency.md](async-and-concurrency.md) | tokio tasks, channels, locks, cancellation, backpressure |
| [unsafe-and-ffi.md](unsafe-and-ffi.md) | Any `unsafe`; libghostty bindings; PTY/syscalls |
| [modules-and-crates.md](modules-and-crates.md) | Adding a module or crate; visibility; dependencies |
| [performance.md](performance.md) | Hot paths, allocation, profiling, benchmarks |
| [testing.md](testing.md) | Unit, integration, property, snapshot and fuzz tests |
| [tooling.md](tooling.md) | rustfmt, clippy config, CI commands, cargo-deny |

## The ten rules you'll use most

1. **Run `cargo fmt` and `cargo clippy -D warnings`.** Never hand-format; never `#[allow]` without a comment saying why.
2. **No `unwrap()` outside tests.** Use `?`, or `expect("why this can't fail")` for true invariants. → [error-handling](error-handling.md)
3. **Panics are bugs, not errors.** Expected failures return `Result`. → [error-handling](error-handling.md)
4. **Model state with enums and newtypes** so invalid states don't compile. → [types-and-ownership](types-and-ownership.md)
5. **Borrow first; clone deliberately.** A `.clone()` to quiet the borrow checker is a design question. → [types-and-ownership](types-and-ownership.md)
6. **Never block inside async; never hold a lock across `.await`.** → [async-and-concurrency](async-and-concurrency.md)
7. **Every channel is bounded, and every task has an owner.** → [async-and-concurrency](async-and-concurrency.md)
8. **`unsafe` lives in designated modules, each block with a `// SAFETY:` comment.** → [unsafe-and-ffi](unsafe-and-ffi.md)
9. **Every `pub` item has a doc comment** with `# Errors` / `# Panics` / `# Safety` sections where relevant. → [api-design](api-design.md#documentation)
10. **Narrowest visibility:** private → `pub(crate)` → `pub`. → [modules-and-crates](modules-and-crates.md)
