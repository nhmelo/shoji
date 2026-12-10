# Rust: modules and crates

> **Use this when:** adding a module or crate, deciding what's `pub`, or adding a dependency.
> **Tier:** 1 (language idiom). Builds on [../principles/deep-modules.md](../principles/deep-modules.md).

## Workspace

Update the status column as crates are created. A crate is created in the change that
gives it real code, never as an empty placeholder. Product crates live in `crates/`.

| Crate | Status | Kind | Owns | Depends on |
|---|---|---|---|---|
| `shoji-protocol` | exists | lib | Wire message types (generated from the protobuf schema), framing, versioning, request access kinds, and where each channel's daemon has its socket, state and logs ([ipc-protocol](../architecture/ipc-protocol.md)) | — |
| `shoji-vt-sys` | exists | lib | Raw libghostty bindings, generated; builds and links libghostty ([build](../workflow/build.md)) | — |
| `shoji-vt` | exists | lib | Safe terminal-state API over libghostty: feeding output, reading the screen, encoding keys, capturing text | `shoji-vt-sys` |
| `shoji-template` | later | lib | Template file format → `SessionSpec` | — |
| `shoji-daemon` | exists | lib + bin (`shojid`) | Sessions and panes (programs on PTYs and their terminal state), serving clients on the socket, the counters `shoji debug stats` reports, and the daemon's lifecycle (creating its directories, the lock, logs) | `shoji-vt`, `shoji-protocol`; later `shoji-template` |
| `shoji-cli` | exists | lib + bin (`shoji`) | Command-line client: commands as protocol requests, starting the daemon on demand, output for people and `--json` | `shoji-protocol`; later `shoji-template` |
| `shoji-fuzz` (in `fuzz/`) | exists | bins | cargo-fuzz targets ([testing](testing.md#fuzzing)); never a dependency | `shoji-vt`, `shoji-protocol` |
| `xtask` | exists | lib + bin | Build, test and check tasks ([build.md](../workflow/build.md)); never a dependency of product crates | — |

**Dependency direction is one-way and downward.** Lower crates never know about higher
ones. No cycles, no "common" or "utils" crate that everything depends on.

## Rules

### 1. Crates are deep modules
A crate boundary is the strongest interface Rust has. Split crates by **independent
concern and dependency direction**, not by file count:
- Split when a piece has a **different set of dependents** (the CLI needs the protocol but not PTYs).
- Split when it **isolates something risky** (`unsafe` FFI).
- Split when it **speeds up builds** significantly (a heavy, rarely-changing dependency).
- Don't split to make crates "small". Many tiny crates is classitis at crate scale.

### 2. Narrowest visibility
- **Private** by default.
- **`pub(crate)`** for items shared within the crate.
- **`pub`** only for the crate's intended interface. Every `pub` item is a promise.
- Re-export the crate's API deliberately from `lib.rs` so users have one obvious import path; keep internal module structure private.

### 3. Binaries are thin
`main.rs` parses arguments, sets up logging and the runtime, builds the context, and calls
into the library. Logic lives in the library, where it's testable.

### 4. File layout
- Use `foo.rs` + `foo/bar.rs` (no `mod.rs` files).
- One concept per module, named for the concept (`scrollback`, `layout`, `pty`), not the kind of item (`types`, `traits`, `utils`, `helpers`).
- Tests for a module live at the bottom of that file in `#[cfg(test)] mod tests`.

### 5. Dependencies are a design decision
Before adding a crate dependency, check:
- **Is it needed?** A few lines of our own code can beat a dependency tree.
- **Is it healthy?** Maintained, widely used, reasonable `unsafe` usage, compatible license.
- **Minimal features**: `default-features = false` plus what we use.

Versions are declared once in `[workspace.dependencies]` and inherited with
`foo.workspace = true`. `cargo deny check` enforces licenses and advisories (see [tooling.md](tooling.md)).

### 6. Features are additive
A feature may only *add* functionality. Enabling a feature must never break code that
didn't use it. Avoid features in internal crates unless they cut real build cost.

## Red flags

- A crate named `common`, `utils`, `shared` or `core` that everything depends on.
- A lower crate importing a higher one, or a dependency cycle via features.
- `pub mod` exposing internal structure.
- `mod.rs` files.
- A new dependency for something the standard library does.

## Related

- [api-design.md](api-design.md)
- [unsafe-and-ffi.md](unsafe-and-ffi.md#1-unsafe-lives-only-in-designated-places)
- [../architecture/README.md](../architecture/README.md)
