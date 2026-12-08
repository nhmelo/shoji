# Complexity

> **Use this when:** you're about to take a shortcut, a change feels harder than it should, or you're judging whether a design is "good enough".
> **Tier:** 2 (design principle)

Complexity is **anything about the structure of the code that makes it hard to
understand or change**. It isn't size: a large system can be simple to work in, and a
small one can be a minefield. Complexity is measured by the experience of the
*next* person who changes the code, and in this repo that person is often an agent
with limited context.

## How complexity shows up

| Symptom | What it looks like | shoji example |
|---|---|---|
| **Change amplification** | A simple change needs edits in many places. | Adding a pane property means editing the daemon, the protocol, the CLI and the app, each by hand. |
| **Cognitive load** | You must hold a lot in your head to make a change safely. | To resize a pane you must know the PTY ioctl order, the renderer's cell metrics and the layout tree's invariants. |
| **Unknown unknowns** | It isn't obvious what you need to know, or which code to touch. | Changing scrollback size silently breaks a hard-coded buffer elsewhere. |

Unknown unknowns are the worst of the three: you can't defend against what you can't see.

## Where it comes from

- **Dependencies**: code that can't be understood or changed in isolation.
- **Obscurity**: important information that isn't obvious (vague names, hidden side effects, undocumented invariants, inconsistent conventions).

Complexity is **incremental**. No single shortcut ruins a codebase; hundreds of
"just this once" decisions do.

## Rules

### 1. Program strategically, not tactically
Working code is necessary but not enough. The goal is a **great design that also
works**. A tactical change gets the feature in as fast as possible. A strategic
change also leaves the design at least as clean as it was. Spend a small, steady
share of every task (roughly 10–20%) improving the structure around it.

❌ "The template loader needs a new field, so I'll add a special case in the spawn loop."
✅ "The template loader needs a new field. The spawn loop already special-cases two fields, so I'll pull per-pane options into a `PaneSpec` the loop consumes uniformly."

### 2. Zero tolerance for "just this once"
If a hack is unavoidable (a deadline, an upstream bug), make it **visible**: isolate it,
comment *why* it exists and what would remove it, and link an issue. Untracked
hacks become permanent architecture.

### 3. Minimize what the reader must hold in their head
Before finishing, reread your change as someone who has never seen it. What do they
need to know to modify it safely? Can a better name, a type, an invariant enforced by
construction, or a one-line comment shrink that list?

### 4. Make dependencies few and explicit
A dependency you can see (a parameter, an import, a type) is fine. A dependency you can't
see (a shared global, an ordering requirement, a file format two modules both assume)
is a trap. Eliminate it, or make it explicit and documented.

### 5. Design it twice
For anything non-trivial (a module interface, a protocol message, a data structure),
sketch **at least two substantially different designs** before writing code. Compare
them on interface simplicity, generality and how hard they are to misuse. The first idea is
rarely the best, and the comparison takes minutes. Record the rejected option in the
PR description or an ADR if the choice matters.

### 6. Write for the reader, not the writer
Code is read far more than it's written. Something easier to *write* but harder to
*read* (clever one-liners, implicit conventions, abbreviations) is a net loss.

## Red flags

- You had to edit many files for a conceptually small change.
- You can't explain what a module does in one or two sentences.
- You added a special case to make a test pass.
- "I'll clean it up later" with no issue or comment.
- The change works, but you wouldn't want to modify it next week.

## Related

- [deep-modules.md](deep-modules.md): the main structural defense
- [obviousness-and-consistency.md](obviousness-and-consistency.md): fighting obscurity
- [red-flags.md](red-flags.md): the full checklist
