# Red flags: review checklist

> **Use this when:** reviewing any change (your own before finishing, or someone else's). Each flag links to the doc that explains the fix.

A red flag isn't automatically wrong, but each one needs a reason. If you see one
and can't articulate why it's justified, fix it.

## Module design

| Flag | Symptom | See |
|---|---|---|
| Shallow module | Interface about as complex as the implementation | [deep-modules](deep-modules.md#1-make-modules-deep) |
| Classitis | Many tiny types, each doing almost nothing | [deep-modules](deep-modules.md#3-avoid-classitis) |
| Information leakage | Same decision/format/constant known by two modules | [information-hiding](information-hiding.md#2-eliminate-information-leakage) |
| Temporal decomposition | Modules split by "first/then/finally" instead of by knowledge | [information-hiding](information-hiding.md#3-dont-decompose-by-time-order) |
| Overexposure | Common use requires knowing rare features | [information-hiding](information-hiding.md#4-dont-overexpose) |
| Special-general mixture | General-purpose code full of one caller's special cases | [deep-modules](deep-modules.md#7-decide-together-or-apart-deliberately) |
| Complexity pushed up | A config knob callers can't reasonably set | [deep-modules](deep-modules.md#6-pull-complexity-downward) |

## Layers

| Flag | Symptom | See |
|---|---|---|
| Pass-through method | Body is one forwarding call with the same arguments | [layers](layers-and-abstractions.md#1-no-pass-through-methods) |
| Pass-through variable | Parameter a function only forwards | [layers](layers-and-abstractions.md#2-no-pass-through-variables) |
| Repeated abstraction | Adjacent layers with the same method list | [layers](layers-and-abstractions.md) |
| Boundary leak | Wire types in UI or core logic | [layers](layers-and-abstractions.md#4-convert-at-the-boundary-once) |

## Functions and naming

| Flag | Symptom | See |
|---|---|---|
| Conjoined methods | Can't understand one without reading another | [functions](functions.md#2-length-is-not-the-measure-depth-is) |
| Flag argument | `true`/`false` literal at a call site | [functions](functions.md#3-few-parameters-each-meaningful) |
| Hidden side effect | A query that mutates; an effect not in the name | [functions](functions.md#4-no-hidden-side-effects) |
| Vague name | Could mean many things | [naming](naming.md#1-be-precise) |
| Hard to name | No short precise name exists | [naming](naming.md#4-a-hard-to-name-thing-is-a-design-smell) |
| Inconsistent term | Concept called different things in different places | [glossary](../architecture/glossary.md) |
| Nonobvious code | Needed two reads to understand | [obviousness](obviousness-and-consistency.md) |

## Comments

| Flag | Symptom | See |
|---|---|---|
| Missing interface comment | Public item without a doc comment | [comments](comments.md#1-every-interface-gets-a-comment) |
| Comment repeats code | Says what the next line obviously does | [comments](comments.md#2-dont-repeat-the-code) |
| Implementation in interface docs | Interface comment mentions internals | [comments](comments.md#4-interface-comments-must-not-describe-the-implementation) |
| Hard to describe | A simple thing needs a long explanation | [comments](comments.md#6-write-the-interface-comment-first) |
| Stale comment | Comment disagrees with code | [comments](comments.md#8-comments-change-with-the-code) |

## Errors

| Flag | Symptom | See |
|---|---|---|
| Avoidable error case | An error every caller handles the same way | [errors](errors.md#1-define-errors-out-of-existence) |
| Bug reported as error / failure crashes | Wrong side of the bug-vs-failure line | [errors](errors.md#2-separate-bugs-from-failures) |
| Log-and-rethrow | Same error logged at several levels | [errors](errors.md#5-handle-each-error-once) |
| Context-free error | "failed", "invalid", "not found" | [errors](errors.md#6-errors-carry-context) |

## Tests

| Flag | Symptom | See |
|---|---|---|
| Untested change | New behavior without a test | [testing](testing.md) |
| Sleep in test | Time-based waiting | [testing](testing.md#4-determinism-is-mandatory) |
| Implementation-coupled test | Breaks on refactor, not on behavior change | [testing](testing.md#1-test-behavior-through-interfaces) |

## Language-specific

- **Rust:** `unwrap()` outside tests, `unsafe` without `// SAFETY:`, lock held across `.await`, unbounded channel, blocking call in async, `as` casts on integers, `clone()` to silence the borrow checker. → [../rust/README.md](../rust/README.md)
- **Swift:** force unwrap / `try!` / `as!`, `@unchecked Sendable` without justification, unstructured `Task {}` not stored or cancelled, work on the main actor beyond the frame budget, protocol with one conformer. → [../swift/README.md](../swift/README.md)

## Process

- Docs not updated with the change → [definition-of-done](../workflow/definition-of-done.md)
- Hard-to-reverse decision with no written reasoning → [complexity](complexity.md#5-design-it-twice)
