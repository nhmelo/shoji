# Design principles

> **Use this when:** you are deciding how to structure code in any language, or two rules seem to disagree.

These docs are language-independent. Rust and Swift specifics live in
[../rust](../rust/README.md) and [../swift](../swift/README.md). Those idioms
override anything here.

## The one idea behind everything

**The enemy is complexity**: anything about the code that makes it hard to
understand or change. Every rule in this folder is a tactic for keeping
complexity down. When no rule fits your situation, ask: *which option will make
the next person's change easiest and least surprising?*

## Index

### Tier 2: Design principles

| Doc | Core idea |
|---|---|
| [complexity.md](complexity.md) | What complexity is, how it shows up, and the strategic mindset that prevents it |
| [deep-modules.md](deep-modules.md) | Modules should hide a lot behind a small interface |
| [information-hiding.md](information-hiding.md) | Each design decision lives in exactly one module |
| [layers-and-abstractions.md](layers-and-abstractions.md) | Each layer adds a new abstraction; no pass-through methods or variables |
| [comments.md](comments.md) | Comments capture what code can't; interface comments are required |
| [errors.md](errors.md) | Fewer error cases, handled in fewer places |

### Tier 3: Craft practices

| Doc | Core idea |
|---|---|
| [naming.md](naming.md) | Precise, consistent names that create the right picture |
| [functions.md](functions.md) | Functions that do one coherent thing at one level of abstraction |
| [obviousness-and-consistency.md](obviousness-and-consistency.md) | Code where the reader's first guess is right |
| [testing.md](testing.md) | Fast, deterministic tests of behavior through interfaces |

### Review aid

| Doc | Core idea |
|---|---|
| [red-flags.md](red-flags.md) | One-page checklist of symptoms to look for in any change |

## When rules conflict

The higher tier wins: **language idioms (1) > design principles (2) > craft practices (3)**.
These are the conflicts we know about and how they resolve:

| Topic | Tier 3 says | Higher tier says | Resolution |
|---|---|---|---|
| **Comments** | Good code explains itself; a comment is a last resort. | (2) Interface comments are part of the abstraction and must exist. (1) Rust and Swift both expect doc comments on public declarations. | **Write interface comments.** Don't write comments that repeat the code. See [comments.md](comments.md). |
| **Function length** | Functions should be tiny; extract until you can't. | (2) Length isn't the measure; depth is. Splitting into pieces that must be read together adds complexity. | **Split only when the piece is a clean abstraction on its own.** See [functions.md](functions.md). |
| **Number of types** | Many small classes, each with one responsibility. | (2) Fewer, deeper modules. Lots of tiny types ("classitis") is a red flag. | **Prefer deep types.** "One reason to change" is still a good test for what belongs together. |
| **Exceptions vs return values** | Prefer exceptions to error codes. | (1) Rust uses `Result`; Swift uses `throws`. | **Use the language's mechanism.** |
| **Null** | Don't return or pass null. | (1) `Option` / `Optional` make absence type-checked and idiomatic. | **Use `Option`/`Optional` when absence is meaningful**; never use sentinel values. |
| **Getters** | `getX()` naming. | (1) Rust omits `get_`; Swift uses properties. | **Follow the language.** |
| **Throwing errors** | Throw whenever something goes wrong. | (2) Every error you throw is work for every caller. Define errors out of existence. | **Design APIs so fewer errors can happen.** See [errors.md](errors.md). |
| **DRY** | Remove all duplication. | (2) A shallow helper that hides two lines adds an interface without hiding anything. | **Remove duplication of knowledge**, not every similar-looking line. |
| **One assert per test** | Each test has a single assertion. | n/a | **One behavior per test**; multiple asserts about that behavior are fine. |

If you hit a new conflict, resolve it by tier, then **add a row to this table**.
