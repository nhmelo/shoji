# Building shoji

> **Use this when:** building, testing or checking shoji, setting up a new machine, bumping a pinned tool, or changing how the build works.

The build has three goals: **reproducible** (same inputs, same result, on any Mac),
**one command** (the same command locally and in CI), and **loud when something is wrong**
(it says what to install or run, rather than failing deep inside a tool). Why it works
this way: [ADR 0002](../decisions/0002-build-orchestration.md) and
[ADR 0003](../decisions/0003-no-xcode-project.md).

## First time on a machine

1. Install Xcode (27.0 or newer), open it once, and make sure it's selected:
   `sudo xcode-select --switch /Applications/Xcode.app`.
2. Install [rustup](https://rustup.rs). From the repository root, run `rustup toolchain install`. It installs the Rust version pinned in `rust-toolchain.toml`.
3. Run `cargo xtask setup`. It installs the pinned build tools into `.tools/`, then runs `doctor`.

`cargo xtask doctor` can be run any time. Every task also runs the same checks first and
stops with the fix if one fails.

## Tasks

Everything goes through `cargo xtask` (a Cargo alias for the `xtask` crate):

| Command | Does |
|---|---|
| `cargo xtask doctor` | Checks every prerequisite and its version; prints the fix for each problem |
| `cargo xtask setup` | Installs the pinned Cargo tools into `.tools/`, skipping any already right |
| `cargo xtask build [--release] [--channel dev\|release]` | Builds and signs `target/bundle/<channel>-<profile>/shoji.app` |
| `cargo xtask run [--release]` | Builds, then opens the app |
| `cargo xtask test` | All Rust and Swift tests |
| `cargo xtask check` | Everything in the [definition of done](definition-of-done.md): formatting, lints, `cargo deny`, tests, and a full build. CI runs exactly this. |
| `cargo xtask clean` | Removes all build output (`.tools/` is kept) |

`cargo xtask <task> --help` describes each one.

## What is pinned, and where

| Input | Version | Pinned in |
|---|---|---|
| Rust | 1.100.1, with `rustfmt` and `clippy` | `rust-toolchain.toml` |
| Rust dependencies | exact | `Cargo.lock`; every build uses `--locked` |
| cargo-nextest | 0.9.152 | `CargoTool::version` in `xtask/src/toolchain.rs` |
| cargo-deny | 0.22.3 | same |
| Xcode | 27.0 or newer (minimum, not exact) | `MIN_XCODE` in `xtask/src/toolchain.rs` |
| Swift language and package tools | Swift 6, tools 6.2 | `app/Package.swift` |
| Minimum macOS | 26.0 | `app/Package.swift` and `MINIMUM_MACOS` in `xtask/src/bundle.rs`, kept equal ([ADR 0004](../decisions/0004-minimum-macos.md)) |

Xcode is the one input with a minimum instead of an exact version: it can't be installed
per project. Every Apple tool runs with `DEVELOPER_DIR` set to the Xcode that `doctor`
verified, so the build doesn't depend on whatever `xcode-select` points at later.

**Bumping a pin** is its own change: update the pin, update the table above, run
`cargo xtask setup` and `cargo xtask check`, and say why in the commit message.

## Rules

### 1. One entry point
Build logic lives in `xtask` and nowhere else: no shell scripts, Makefiles or CI-only
steps. If CI needs something, it's an `xtask` task that also runs locally. `xtask` is
held to the same standards as the rest of the Rust code.

### 2. Every output goes under `target/`
Cargo's output, SwiftPM's scratch directory (`target/swift`) and app bundles
(`target/bundle`). `cargo xtask clean` really resets the build. The only other directory
the build writes is `.tools/`, for the pinned tools.

### 3. Nothing unpinned is downloaded
`setup` installs exact versions. Builds use lockfiles with `--locked`. When later work
adds downloads (Zig and libghostty, in milestone 1's W1), each is pinned by version and
SHA-256 and fetched only by `setup`, so a build after `setup` works offline.

### 4. Bundles are replaced atomically
A bundle is assembled in a staging directory, validated (`plutil -lint`) and signed,
then moved into place. A failed build leaves the previous bundle intact, never a
half-built one.

### 5. Dev builds can't touch your real sessions
Every build has a **channel** (see the [glossary](../architecture/glossary.md#system)):
`dev` (the default for `build` and `run`) or `release`. The channel sets the bundle
identifier (`io.shoji.app.dev` or `io.shoji.app`) and the app name ("shoji Dev" or "shoji").
When the daemon lands, it will also set the socket, lock and log locations, so a dev
build can never attach to or restart the daemon that holds your real shells.

### 6. One build, one identity
`xtask` stamps a **build id** into the bundle's `Info.plist` (`ShojiBuildID`): the version,
the commit, and `.dirty` if the tree had uncommitted changes, e.g. `0.1.0+3f2a9c1b7d04`.
The daemon and CLI will carry the same id, and the protocol handshake will compare them,
so a mismatched app and daemon are detected instead of silently mixed.

### 7. Local builds are ad-hoc signed
`codesign --sign -` and `codesign --verify --strict` on every build. Developer ID
signing, the hardened runtime and notarization come later and slot into the same step.

## Bundle layout

```
shoji.app/Contents/
  Info.plist     identity, version, build id, channel
  MacOS/shoji     the app (SwiftPM product ShojiApp)
```

Planned additions, each with the work item that creates it: `Helpers/shojid` and
`Helpers/shoji` (the daemon and CLI), `Resources/default.metallib` (shaders, compiled ahead
of time with Xcode's Metal toolchain).

## Red flags

- A build step that only CI runs, or a script outside `xtask`.
- A tool found through `PATH` when a pinned copy exists.
- A download without a pinned version and hash.
- Build output written outside `target/` and `.tools/`.
- A pin bumped as part of an unrelated change.

## Related

- [definition-of-done.md](definition-of-done.md)
- [../rust/tooling.md](../rust/tooling.md)
- [../swift/tooling.md](../swift/tooling.md)
- [Milestone 1 plan](../plans/milestone-1-walking-skeleton.md)
