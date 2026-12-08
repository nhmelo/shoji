# shoji engineering docs

These docs are the engineering harness for shoji: how we design, write, test and
review code. They are written for **humans and agents alike**. Start at
[AGENTS.md](../AGENTS.md) for the routing table. This page explains how the docs are
organized and how to keep them good.

## Layout

```
docs/
├── principles/     Language-independent design rules (how to structure code)
├── rust/           Rust-specific rules (daemon, CLI, protocol, FFI)
├── swift/          Swift-specific rules (macOS app, AppKit, Metal)
├── architecture/   How shoji fits together: components, protocol, budgets, glossary
├── decisions/      Architecture Decision Records (ADRs): why things are the way they are
├── plans/          Milestone plans: scope, work items, exit criteria
└── workflow/       How work gets done: definition of done
```

| Folder | Start here |
|---|---|
| principles | [principles/README.md](principles/README.md) |
| rust | [rust/README.md](rust/README.md) |
| swift | [swift/README.md](swift/README.md) |
| architecture | [architecture/README.md](architecture/README.md) |
| decisions | [decisions/README.md](decisions/README.md) |
| plans | [plans/milestone-1-walking-skeleton.md](plans/milestone-1-walking-skeleton.md) (current) |
| workflow | [workflow/definition-of-done.md](workflow/definition-of-done.md) |

## Precedence

When rules disagree, the higher tier wins:

1. **Language idioms**: `rust/`, `swift/`
2. **Design principles**: `principles/` docs marked *Tier 2*
3. **Craft practices**: `principles/` docs marked *Tier 3*

[principles/README.md](principles/README.md#when-rules-conflict) lists every
known conflict and how it resolves.

## Doc conventions

Every guidance doc follows the same shape, so it can be skimmed and searched:

```markdown
# Title

> **Use this when:** one line saying when this doc is relevant.
> **Tier:** 1 / 2 / 3 (principles docs only)

One or two paragraphs of context.

## Rules
### 1. A rule stated as an instruction
Why it matters, in a few sentences. A ✅/❌ example where it helps.

## Red flags
- Quick symptoms that this doc's rules are being broken.

## Related
- Links to neighboring docs.
```

Writing rules for these docs:

- **One topic per file.** If a file grows past ~250 lines, it is probably two topics.
- **Rules are instructions** ("Do X"), followed by *why*. A rule without a reason can't be applied to new situations.
- **Examples use shoji's own domain** (panes, sessions, templates) where possible.
- **No duplication.** If a rule belongs in two places, it lives in one and the other links to it.
- **Docs change with the code.** A change that makes a doc wrong must fix the doc in the same change.
