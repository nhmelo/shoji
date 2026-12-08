# Testing

> **Use this when:** writing or reviewing tests, fixing a bug, or deciding what kind of test a change needs.
> **Tier:** 3 (craft practice). Tools and mechanics: [../rust/testing.md](../rust/testing.md), [../swift/testing.md](../swift/testing.md).

Tests are how we keep shoji close to bug-free while changing it quickly. Tests are
part of the change, not a follow-up. **Untested code is unfinished code.**

## Rules

### 1. Test behavior through interfaces
Test what a module **promises** (its interface), not how it works internally. Tests
coupled to internals break on every refactor and protect nothing. Deep modules make
this easy: a small interface is a small test surface.

### 2. One behavior per test, named for that behavior
A test checks one behavior. Several assertions about that behavior are fine. The
name states the scenario and expectation:
`closing_an_exited_pane_is_a_no_op`, `resize_clamps_to_minimum_size`,
`template_with_unknown_key_reports_line_number`.

### 3. Tests are fast, independent, repeatable, self-checking
- **Fast:** the unit suite runs in seconds. Slow tests don't get run.
- **Independent:** no test depends on another's side effects or order. Tests run in parallel.
- **Repeatable:** same result every run, on every machine.
- **Self-checking:** pass/fail with no human reading output.

### 4. Determinism is mandatory
- **No sleeps** to wait for something. Wait on the actual condition, with a timeout.
- **Inject time.** Use a controllable clock (paused runtime time in Rust, an injected `Clock` in Swift).
- **No real network**; no dependence on the user's shell config, `$HOME` or locale.
- A flaky test is a **bug**: fix it or delete it, never retry it.

### 5. Use test doubles only at boundaries you own
Fake the edges of the system (PTY, socket, clock, filesystem) behind interfaces shoji
defines. Prefer **fakes** (working lightweight implementations) to mocks that assert
call sequences. Don't mock types you don't own. Wrap them first, then fake the wrapper.
Don't introduce an interface *only* to mock it if a real instance is cheap.

### 6. A bug fix starts with a failing test
Reproduce the bug in a test, watch it fail, then fix it. This proves the fix and stops
regressions.

### 7. Choose the right level

| Level | Covers | Example |
|---|---|---|
| **Unit** | Pure logic, data structures | Layout math, template parsing, scrollback indexing |
| **Property / fuzz** | Parsers, encoders, anything fed external bytes | Protocol round-trip, VT input, template files |
| **Integration** | A component with real dependencies | Daemon spawning a real shell in a real PTY |
| **Contract** | Two sides of a boundary agree | Rust and Swift decode the same golden protocol fixtures |
| **UI / snapshot** | Rendering and interaction | Offscreen render compared to a reference image |
| **Benchmark** | Performance budgets | Input-to-render latency, throughput of `cat large_file` |

Push tests down to the cheapest level that can catch the bug.

### 8. Test code is real code
Same naming and clarity standards as production code. Arrange-act-assert should be
visible. Prefer explicit setup in the test over clever shared fixtures. **Clarity beats
DRY in tests.** Shared helpers are fine when they hide noise, not meaning.

## Red flags

- A test that changed in the same commit as an unrelated refactor.
- `sleep` in a test.
- A test that passes when the code under test is deleted.
- Mocks asserting call order on internal collaborators.
- A bug fix without a regression test.

## Related

- [../rust/testing.md](../rust/testing.md)
- [../swift/testing.md](../swift/testing.md)
- [../architecture/performance-budgets.md](../architecture/performance-budgets.md)
