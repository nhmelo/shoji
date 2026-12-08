# Definition of done

> **Use this when:** you're about to call a change finished, or reviewing whether someone else's is.

A change is done when **all** of these are true. If one can't be met, say so explicitly in
the change description, with the reason.

## How to work

1. **Find your guidance.** Use the routing table in [AGENTS.md](../../AGENTS.md#where-to-look). Read only the docs relevant to the task.
2. **Design before coding** anything non-trivial: write the interface comment first ([comments](../principles/comments.md#6-write-the-interface-comment-first)) and consider a second design ([design it twice](../principles/complexity.md#5-design-it-twice)).
3. **Keep the change focused.** One logical change at a time. Don't mix refactors with behavior changes, and don't reformat or "improve" unrelated code in the same change. Do leave the code you touched cleaner ([strategic programming](../principles/complexity.md#1-program-strategically-not-tactically)).
4. **Say what you're unsure about.** If you made a judgment call the docs don't cover, call it out in the change description, and add the answer to the right doc.

## Checklist

### Behavior
- [ ] It does what was asked, including edge cases and failure paths.
- [ ] No new red flags from [red-flags.md](../principles/red-flags.md), or each one is justified in a comment.

### Tests
- [ ] New behavior has tests at the right level ([testing](../principles/testing.md#7-choose-the-right-level)).
- [ ] Bug fixes include a regression test that failed before the fix.
- [ ] Protocol changes update golden fixtures and pass contract tests on both sides.

### Code quality
- [ ] Every non-private item has an interface comment; no comments repeat the code.
- [ ] Names follow the [glossary](../architecture/glossary.md) and language conventions.
- [ ] No `unwrap()` / `!` / `try!` outside tests; no new `unsafe` without a safety argument.

### Checks pass
```bash
cargo xtask check
```
It runs, in order: `cargo fmt --check` and `swift format lint --strict`; a check that
committed [generated code](build.md#generated-code) is up to date; clippy with
`-D warnings`; `cargo deny check`; `cargo nextest run` and doc tests; `swift test`; and a
full app bundle build. CI runs exactly this. See [build.md](build.md).

Changes to `unsafe` or FFI code also need a clean run of:
```bash
cargo xtask sanitize
```
Changes to code that parses bytes from outside the process also need a clean run of
`cargo xtask fuzz` (see [testing](../rust/testing.md#fuzzing)).

### Performance
- [ ] Changes on a hot path were checked against [performance budgets](../architecture/performance-budgets.md).
- [ ] Any claimed improvement includes before/after numbers.

### Docs
- [ ] Docs made wrong by this change are updated in the same change (architecture tables, crate/module lists, `unsafe` locations, glossary).
- [ ] Hard-to-reverse decisions are explained in the change description, and in the topic doc they affect.

## Commit messages

- Subject line: imperative, ≤ 72 characters, says what changes: `Make pane close idempotent`.
- Body: **why** the change was made and anything a reviewer should know (trade-offs, follow-ups, measurements).
