# Building shoji

> **Use this when:** building, testing or checking shoji, setting up a new machine, bumping a pinned tool, or changing how the build works.

The build has three goals: **reproducible** (same inputs, same result, on any Mac),
**one command** (the same command locally and in CI), and **loud when something is wrong**
(it says what to install or run, rather than failing deep inside a tool).

## First time on a machine

1. Install Xcode (27.0 or newer), open it once, and make sure it's selected:
   `sudo xcode-select --switch /Applications/Xcode.app`. Then install its Metal
   toolchain: `xcodebuild -downloadComponent MetalToolchain`.
2. Install [rustup](https://rustup.rs). From the repository root, run `rustup toolchain install`. It installs the Rust version pinned in `rust-toolchain.toml`.
3. Run `cargo xtask setup`. It installs the pinned Cargo tools, downloads and verifies the
   pinned Zig and libghostty-vt into `.tools/` (about 60 MB), installs the pinned nightly
   toolchain used only for AddressSanitizer, runs `doctor`, then fetches the pinned Swift
   packages into `.tools/swiftpm`.

After `setup`, builds need no network. The first build compiles libghostty, which takes
about 80 s; Cargo caches it after that.

`cargo xtask doctor` can be run any time. Every task also runs the same checks first and
stops with the fix if one fails.

## Tasks

Everything goes through `cargo xtask` (a Cargo alias for the `xtask` crate):

| Command | Does |
|---|---|
| `cargo xtask doctor` | Checks every prerequisite and its version; prints the fix for each problem |
| `cargo xtask setup` | Installs every pinned tool and download ([tools layout](#tools-layout)), skipping any already right |
| `cargo xtask build [--release] [--channel dev\|release]` | Builds and signs `target/bundle/<channel>-<profile>/shoji.app` |
| `cargo xtask run [--release] [--channel dev\|release]` | Builds, then opens the app |
| `cargo xtask codegen` | Regenerates committed [generated code](#generated-code) |
| `cargo xtask test` | All Rust and Swift tests. A hung test fails the run instead of stalling it: nextest kills any Rust test still running after 2 minutes (`.config/nextest.toml`), and the Swift tests are stopped if they run for 5 minutes in all (`SWIFT_TEST_LIMIT` in `xtask/src/lib.rs`) |
| `cargo xtask sanitize` | All Rust tests under AddressSanitizer, with the pinned nightly, then all Swift tests under AddressSanitizer and under ThreadSanitizer; for changes to `unsafe` or FFI code, Swift concurrency or the renderer ([unsafe-and-ffi](../rust/unsafe-and-ffi.md#9-test-unsafe-code-harder), [Swift tooling](../swift/tooling.md#sanitizers)) |
| `cargo xtask fuzz [--seconds N]` | Every [fuzz target](../rust/testing.md#fuzzing) for N seconds each (default 60); for changes to code that parses outside bytes |
| `cargo xtask check` | Everything in the [definition of done](definition-of-done.md): formatting, generated code freshness, lints, `cargo deny`, tests, and a full build. CI, once there is one, runs exactly this. |
| `cargo xtask clean` | Removes all build output (`.tools/` is kept) |

`cargo xtask <task> --help` describes each one.

## What is pinned, and where

| Input | Version | Pinned in |
|---|---|---|
| Rust | 1.100.1, with `rustfmt` and `clippy` | `rust-toolchain.toml` |
| Rust dependencies | exact | `Cargo.lock`; every build uses `--locked` |
| cargo-nextest | 0.9.152 | `CargoTool::version` in `xtask/src/toolchain.rs` |
| cargo-deny | 0.22.3 | same |
| bindgen-cli | 0.73.2 | same |
| swift-protobuf (runtime and `protoc-gen-swift`) | 1.42.1 | `app/Package.swift` (`exact:`) and `app/Package.resolved` |
| cargo-fuzz | 0.13.2 | same |
| Nightly Rust, for AddressSanitizer only | nightly-2026-12-01 | `SANITIZER_TOOLCHAIN` in `xtask/src/toolchain.rs` |
| Zig | 0.17.1, by SHA-256 | `Vendored` in `xtask/src/vendored.rs` |
| libghostty-vt, source and deps tarballs | 1.0.2, by SHA-256 | same |
| Xcode | 27.0 or newer (minimum, not exact) | `MIN_XCODE` in `xtask/src/toolchain.rs` |
| Metal toolchain | the one matching Xcode | installed with Xcode's `-downloadComponent`; `doctor` checks it |
| Swift language and package tools | Swift 6, tools 6.2 | `app/Package.swift` |
| Minimum macOS | 26.0 | `MACOSX_DEPLOYMENT_TARGET` in `.cargo/config.toml` (rustc, libghostty and `Info.plist` read it) and `app/Package.swift`, kept equal |

Xcode is the one input with a minimum instead of an exact version: it can't be installed
per project. Every Apple tool runs with `DEVELOPER_DIR` set to the Xcode that `doctor`
verified and `SDKROOT` set to that Xcode's macOS SDK, so the build doesn't depend on
whatever `xcode-select` points at later, or on the Command Line Tools.

**Bumping a pin** is its own change: update the pin, update the table above, run
`cargo xtask setup` and `cargo xtask check`, and say why in the commit message. For a
download, the new SHA-256 comes from the project's published checksums, never from a
file you just downloaded. Bumping libghostty also means running `cargo xtask codegen` and
reviewing the bindings diff. Minor and patch releases of libghostty-vt only add to its
API; a new major version needs a review of `shoji-vt`.

## Tools layout

`cargo xtask setup` writes only to `.tools/` (ignored by git). `SHOJI_TOOLS_DIR` in
`.cargo/config.toml` points builds at it, and `crates/shoji-vt-sys/build.rs` relies on
this layout:

```
.tools/
  bin/                     cargo-nextest, cargo-deny, bindgen, cargo-fuzz
  swiftpm/                 SwiftPM's cache of the pinned Swift packages
  downloads/               verified tarballs, reused by later setups
  zig/zig                  the Zig compiler
  libghostty-vt/src/       the libghostty-vt source tarball, unpacked
  libghostty-vt/deps/      its Zig packages, for offline builds
```

Each download is verified against its SHA-256 before it's unpacked, unpacked into a
temporary directory, and moved into place only once complete. Each unpacked directory
holds a `.shoji-pin` stamp with its version and checksum; `doctor` reads it, and a changed
stamp makes Cargo rebuild libghostty. Deleting `.tools/` is always safe: `setup` restores it.

## Generated code

Generators run only through `cargo xtask codegen`, never during a build. Their output is
committed, so builds don't need the generators, and every change to generated code shows
up in review. `cargo xtask check` regenerates into `target/codegen/` and fails if the
committed copy differs. Never edit generated files by hand; `.gitattributes` marks them.

| File | Generated from |
|---|---|
| `crates/shoji-vt-sys/src/bindings.rs` | `include/ghostty/vt.h` in the pinned libghostty, by the pinned bindgen with Xcode's `libclang` |
| `crates/shoji-protocol/src/wire.rs` | The protocol schema, `crates/shoji-protocol/proto/shoji/v1/shoji.proto`, compiled by protox (a protobuf compiler in Rust, so no `protoc`), with prost (types) and pbjson (their JSON form). Not formatted by rustfmt; the crate marks the module `#[rustfmt::skip]` |
| `app/Sources/ShojiProtocol/Wire.pb.swift` | The same schema, by `protoc-gen-swift` built from the pinned swift-protobuf |
| `crates/shoji-protocol/fixtures/` | The protocol's golden fixtures, written by its `fixtures` test from the samples in it. The test itself fails when they're stale, so `check` doesn't regenerate them |

## Rules

### 1. One entry point
Build logic lives in `xtask` and nowhere else: no shell scripts, Makefiles or CI-only
steps. If CI needs something, it's an `xtask` task that also runs locally. `xtask` is
held to the same standards as the rest of the Rust code.

### 2. Every output goes under `target/`
Cargo's output (including libghostty's Zig build, inside Cargo's `OUT_DIR`), SwiftPM's
scratch directory (`target/swift`), the shader library (`target/shaders`), app bundles
(`target/bundle`), sanitizer builds (`target/asan`, `target/swift-address`, `target/swift-thread`), fuzzing builds, corpora and crashes
(`target/fuzz`), codegen checks (`target/codegen`) and renderings from failed
reference-image tests (`target/render-tests`). `cargo xtask clean` really resets
the build. Only `setup` writes elsewhere: `.tools/`, and the sanitizer nightly, which
rustup keeps in its own home. The one exception is SwiftPM, which refreshes its manifest
cache in `.tools/swiftpm` as it builds.

### 3. Nothing unpinned is downloaded
`setup` installs exact versions. Builds use lockfiles with `--locked`. Every download is
pinned by version and SHA-256 (Swift packages by the commit in `Package.resolved`),
fetched over HTTPS and only by `setup`, so a build after `setup` works offline: SwiftPM
reads the packages from `.tools/swiftpm`. libghostty's Zig build reads its packages from the deps tarball
with an empty global cache, so it can't fetch anything either.

### 4. Bundles are replaced atomically
A bundle is assembled in a staging directory, validated (`plutil -lint`) and signed,
then moved into place. A failed build leaves the previous bundle intact, never a
half-built one.

### 5. Dev builds can't touch your real sessions
Every build has a **channel** (see the [glossary](../architecture/glossary.md#system)):
`dev` (the default for `build` and `run`) or `release`. The channel sets the bundle
identifier (`io.shoji.app.dev` or `io.shoji.app`) and the app name ("shoji Dev" or "shoji").
The daemon and CLI take the channel too (`shojid --channel dev|release` and
`shoji --channel dev|release`, `dev` by default), and it picks the daemon's state directory
(lock and socket) and log directory, so a dev build can never attach to or restart the
daemon that holds your real shells.

To try a build without even the dev daemon's sessions, such as an agent checking a change,
open the app's executable with `SHOJI_DAEMON_DIR` set to an empty directory: the app starts
a daemon of its own there, keeping its socket in `state/` and its logs in `logs/`.

### 6. One build, one identity
`xtask` stamps a **build id** into the bundle's `Info.plist` (`ShojiBuildID`): the version,
the commit, and `.dirty` if the tree had uncommitted changes, e.g. `0.1.0+3f2a9c1b7d04`.
The daemon and CLI carry the same id, and their default channel, compiled in from
`SHOJI_BUILD_ID` and `SHOJI_CHANNEL`, which `xtask` sets for every build and test run
(`shoji-protocol`'s `BUILD_ID` and `DEFAULT_CHANNEL`; a plain `cargo build` gets the crate
version and `dev`). Both sides send their ids in the handshake, and the app says so when
it's connected to a daemon of another build, so a mismatched pair is noticed instead of
silently mixed.

### 7. Local builds are ad-hoc signed
`codesign --sign -` and `codesign --verify --strict` on every build. Developer ID
signing, the hardened runtime and notarization come later and slot into the same step.

## Bundle layout

```
shoji.app/Contents/
  Info.plist                  identity, version, build id, channel
  MacOS/shoji                  the app (SwiftPM product ShojiApp)
  Helpers/shojid               the daemon
  Helpers/shoji                the CLI, which starts the shojid beside it
  Resources/default.metallib  the shaders
```

Each helper is signed on its own, with the bundle's identifier plus its name
(`io.shoji.app.dev.shojid`), before the bundle is.

## Shaders

SwiftPM doesn't compile Metal, so `xtask` does (`xtask/src/shaders.rs`). Every `.metal`
file in `app/Sources/TerminalRendering/Shaders/` is compiled with Xcode's Metal toolchain
(Metal 4, warnings as errors, for the minimum macOS) into `target/shaders/default.metallib`.
`build` copies it into the bundle's `Resources`, where the app finds it as its default
library. `test` compiles it first and passes its path to the Swift tests in
`SHOJI_SHADER_LIBRARY`. Shaders are never compiled at runtime.

## Red flags

- A build step that only CI runs, or a script outside `xtask`.
- A tool found through `PATH` when a pinned copy exists.
- A download without a pinned version and hash.
- Build output written outside `target/` and `.tools/`.
- A pin bumped as part of an unrelated change.
- A generator run from `build.rs`, or a generated file edited by hand.

## Related

- [definition-of-done.md](definition-of-done.md)
- [../rust/tooling.md](../rust/tooling.md)
- [../swift/tooling.md](../swift/tooling.md)
