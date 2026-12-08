# Naming

> **Use this when:** naming anything: a variable, function, type, module, file, protocol message or config key.
> **Tier:** 3 (craft practice). Language casing and conventions: [../rust/style-and-naming.md](../rust/style-and-naming.md), [../swift/style-and-naming.md](../swift/style-and-naming.md).

A name is a tiny abstraction: it creates a picture in the reader's head. A good name
lets the reader skip reading the implementation. A bad name forces them to read it,
or worse, misleads them.

## Rules

### 1. Be precise
The name should rule out wrong interpretations. Avoid generic words that could mean
anything, except in tiny scopes:

| ❌ Vague | ✅ Precise |
|---|---|
| `data`, `info`, `value`, `obj`, `tmp` | `screen_snapshot`, `exit_status`, `pending_input` |
| `count` | `visible_row_count`, `attached_client_count` |
| `handle()`, `process()`, `do_work()` | `apply_resize()`, `flush_output()` |
| `size` (bytes? cells? pixels?) | `size_in_cells`, or better a `GridSize` type |

### 2. Be consistent
- **One name per concept**, everywhere: code, protocol, CLI, docs, UI. If it's a `pane` in the daemon, it's a pane in Swift, in the CLI (`shoji pane list`) and in the protocol.
- **Never one name for two concepts.**
- The canonical vocabulary is the [glossary](../architecture/glossary.md). Add new domain terms there before using them widely.

### 3. Scope decides length
`i` is fine in a three-line loop. A field read across files needs a descriptive name.
The wider the scope and the further the reader is from the declaration, the more the
name must carry.

### 4. A hard-to-name thing is a design smell
If you can't find a short, precise name, the entity probably does too many things or
its purpose isn't clear. Fix the design, then name it.

### 5. No noise words or encodings
- No `Manager`, `Helper`, `Util`, `Processor`, `Data`, `Info` suffixes unless they are the clearest possible description. They usually mean "I didn't decide what this is."
- No type encodings (`strName`, `paneList` when it's not a list type, `IPane`).
- No abbreviations except widely known ones: `id`, `url`, `pty`, `vt`, `io`, `fd`, `cwd`, `env`, `tty`, `ansi`, `utf8`.

### 6. Booleans read as assertions
`is_running`, `has_exited`, `should_restore`, `can_resize`. Not `running_flag`,
`status`, `check`. Avoid negatives (`is_not_ready`) because they create double negatives.

### 7. Functions say what they do; values say what they are
- Functions with **side effects** use verbs: `spawn`, `close`, `send_input`.
- Functions that **return a value without side effects** read as that value: `visible_rows()`, `exit_status()`.
- Names must reveal effects. A function named like a query must not mutate.

### 8. Put units in types, or else in names
Prefer `Duration`, `GridSize` and `Pixels` types. When a primitive is unavoidable (config
files, wire formats), name the unit: `timeout_ms`, `width_px`, `scrollback_rows`.

## Red flags

- **Vague name**: could describe many different things.
- **Hard to pick a name**: the entity's purpose isn't clear.
- The same concept has two names in different places (`tab` vs `window` vs `page`).
- A query-sounding function that mutates state.
- Comments needed to explain what a variable holds.

## Related

- [../architecture/glossary.md](../architecture/glossary.md)
- [comments.md](comments.md)
- [obviousness-and-consistency.md](obviousness-and-consistency.md)
