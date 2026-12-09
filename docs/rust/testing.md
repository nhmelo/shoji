# Rust: testing

> **Use this when:** writing Rust tests of any kind.
> **Tier:** 1 (language idiom). Principles: [../principles/testing.md](../principles/testing.md).

## Where tests live

| Kind | Location | Tests through |
|---|---|---|
| Unit | `#[cfg(test)] mod tests` at the bottom of the module | Module internals allowed, but prefer the module's interface |
| Integration | `crates/<crate>/tests/*.rs` | The crate's public API only |
| Doc tests | `/// # Examples` in doc comments | Public API, also serves as documentation |
| Benchmarks | `crates/<crate>/benches/` | Public API |
| Fuzz targets | `fuzz/` (cargo-fuzz) | Decoders and parsers |

## Rules

### 1. Run with nextest
`cargo nextest run --workspace` runs each test in its own process, which isolates
failures and runs in parallel. Doc tests run separately: `cargo test --doc --workspace`.
A test still running after 2 minutes counts as hung: nextest kills it and fails the run
(`slow-timeout` in `.config/nextest.toml`). Keep tests well under that; the slowest take
about a second.

### 2. Name tests for behavior
```rust
#[test]
fn closing_an_exited_pane_is_a_no_op() { … }

#[test]
fn template_with_unknown_key_reports_its_line() { … }
```
No `test_` prefix. The `#[test]` attribute already says it.

### 3. Use `?` in tests when it reads better
```rust
#[test]
fn round_trips_resize_message() -> anyhow::Result<()> {
    let msg = ClientMessage::Resize { pane: PaneId(3), size: GridSize::new(40, 120)? };
    assert_eq!(decode(&encode(&msg))?, msg);
    Ok(())
}
```
`unwrap`/`expect` are also allowed in tests.

### 4. Control time in async tests
Use `#[tokio::test(start_paused = true)]` so `sleep` and `timeout` advance instantly and
deterministically. Never use real wall-clock waits. Wait on conditions (a message
arriving, a state change) with a timeout.

### 5. Property-test parsers and encoders
Anything that parses or encodes gets `proptest` properties:
- **Round-trip**: `decode(encode(x)) == x` for all valid `x`.
- **Never panics**: arbitrary bytes into a decoder return `Ok` or `Err`, never panic.
- **Invariants**: resizing to any size keeps the cursor inside the grid.

Commit the `.proptest-regressions` file proptest writes next to a failing test. It
replays every saved case before generating new ones, so a found bug stays covered.

### 6. Snapshot-test complex output
Use `insta` for outputs that are large but should be stable: rendered screen state after
an escape sequence, parsed templates, CLI help text. Review snapshot changes like code;
never accept them blindly.

### 7. Integration tests use real PTYs, hermetically
Daemon integration tests spawn real processes in real PTYs, but:
- run a fixed program (`/bin/sh -c '…'` with a clean environment), not the user's login shell;
- use a temp directory for sockets and state (`tempfile`);
- never depend on `$HOME`, the user's dotfiles or the locale.

A test that takes the daemon lock twice in one process must live in a test binary that
starts no children: a child shares its parent's `flock` until it calls `exec`, so a lock the
test just released can look held for a moment while another test spawns a process.

## Fuzzing

Every decoder that accepts bytes from outside the process (protocol frames from clients,
template files, anything forwarded to libghostty) has a `cargo-fuzz` target in `fuzz/`.
Crashes found by fuzzing become regular regression tests.

`cargo xtask fuzz [--seconds N]` runs every target for N seconds (default 60). Run it,
and report how long, for changes to code a target covers. A target drives the code the
way the daemon does: `vt_feed` interleaves program output with resizes, screen reads,
text capture and key encoding; `protocol_decode` reads arbitrary byte streams as frames
from either side and checks every decoded message survives re-encoding. The corpus is kept in `target/fuzz/corpus/` between runs;
a crashing input lands in `target/fuzz/artifacts/`.

## Benchmarks

Hot-path benchmarks (see [performance.md](performance.md)) live in `benches/` using
`criterion` or `divan`. Benchmarks are not run on every change but must be run, with
numbers reported, for any change that claims a performance effect.

## Red flags

- `std::thread::sleep` or real-time `tokio::time::sleep` in tests.
- An integration test reaching into private internals.
- A parser or decoder without property tests.
- Snapshot updates in a commit that didn't intend to change output.

## Related

- [../principles/testing.md](../principles/testing.md)
- [tooling.md](tooling.md)
