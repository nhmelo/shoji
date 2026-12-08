# Rust: tooling

> **Use this when:** setting up or changing lints, formatting, CI checks or the toolchain, or when a lint fires and you want to silence it.
> **Tier:** 1 (language idiom)

## Commands

Every change must pass `cargo xtask check` ([build.md](../workflow/build.md)). Its Rust
steps are:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo deny --workspace check          # pinned copy in .tools/bin
cargo nextest run --workspace --locked # pinned copy in .tools/bin
cargo test --doc --workspace --locked
```

## Toolchain

`rust-toolchain.toml` pins an exact stable release (with `rustfmt` and `clippy`) so every
agent and machine builds the same way. cargo-nextest, cargo-deny and cargo-fuzz are pinned too and
installed into `.tools/` by `cargo xtask setup`. Versions and how to bump them:
[build.md](../workflow/build.md#what-is-pinned-and-where).

All crates use `edition = "2024"` via `[workspace.package]`.

## Lints

Lints are configured **once** in the workspace `Cargo.toml`. Each crate opts in with
`[lints] workspace = true`.

```toml
[workspace.lints.rust]
unsafe_code = "deny"              # designated modules opt in; see unsafe-and-ffi.md
missing_docs = "warn"
unreachable_pub = "warn"

[workspace.lints.clippy]
all = { level = "warn", priority = -1 }
pedantic = { level = "warn", priority = -1 }

# Pedantic lints we deliberately turn off (each with a reason):
module_name_repetitions = "allow" # we decide stutter per crate; see style-and-naming.md
must_use_candidate = "allow"      # too noisy; we add #[must_use] where it matters

# Restriction lints we opt into:
unwrap_used = "deny"              # see error-handling.md
dbg_macro = "deny"
print_stdout = "warn"             # use tracing; the CLI allows it in its output module
print_stderr = "warn"
todo = "warn"
undocumented_unsafe_blocks = "deny"
multiple_unsafe_ops_per_block = "warn"
allow_attributes_without_reason = "warn"
```

`clippy.toml`:
```toml
allow-unwrap-in-tests = true
allow-expect-in-tests = true

# Product names that are written without backticks in docs. ".." keeps clippy's defaults.
doc-valid-idents = ["SwiftPM", "AppKit", "AddressSanitizer", "libghostty", ".."]
```

## Silencing a lint

1. First, try to fix the code. Most lints are right.
2. If the lint is wrong *here*, use the narrowest scope and give a reason:
   ```rust
   #[expect(clippy::cast_possible_truncation, reason = "cols is clamped to u16::MAX above")]
   ```
   Prefer `#[expect]` over `#[allow]`: it warns when the lint no longer fires, so stale suppressions get cleaned up.
3. If the lint is wrong *everywhere* for us, change the workspace config above with a comment, in its own change.

## Formatting

`rustfmt.toml` at the repo root:
```toml
edition = "2024"
use_field_init_shorthand = true
use_try_shorthand = true
```
Don't add options without a strong reason. Defaults are what every Rust developer reads fluently.

## Dependency hygiene

- **`cargo deny`** (`deny.toml`): allowed licenses, banned crates, security advisories, duplicate versions.
- **`cargo machete`** (occasionally): find unused dependencies.
- Dependency versions live in `[workspace.dependencies]`. See [modules-and-crates.md](modules-and-crates.md#5-dependencies-are-a-design-decision).

## Related

- [../workflow/definition-of-done.md](../workflow/definition-of-done.md)
- [../swift/tooling.md](../swift/tooling.md)
