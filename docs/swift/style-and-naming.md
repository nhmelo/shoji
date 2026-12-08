# Swift: style and naming

> **Use this when:** naming any Swift declaration, choosing argument labels, or deciding how a call site should read.
> **Tier:** 1 (language idiom). General naming principles: [../principles/naming.md](../principles/naming.md).

The guiding rule of Swift API design is **clarity at the point of use**. Declarations
are written once and read at every call site, so evaluate names **by writing the call
site**, never by reading the declaration alone. **Clarity beats brevity.**

## Rules

### 1. Include the words needed to avoid ambiguity
```swift
panes.remove(at: index)     // ✅ "at" says it's a position, not a value
panes.remove(index)         // ❌ remove the element equal to index?
```

### 2. Omit needless words
Words that repeat type information add nothing:
```swift
session.removePane(pane)    // ❌ "Pane" repeats the argument's type
session.remove(pane)        // ✅
```

### 3. Name by role, not by type
```swift
var string = "make dev"     // ❌
var command = "make dev"    // ✅

func restore(from template: Template)   // ✅ parameter named for its role
```
When a parameter's type is weak (`String`, `Int`, `Any`, `NSObject`), add a role noun
to its label to compensate: `func sendInput(_ text: String, toPane paneID: PaneID)`.

### 4. Call sites read as grammatical English
- **Methods with side effects** read as imperative verb phrases: `pane.close()`, `layout.split(pane, direction: .right)`.
- **Methods without side effects** read as noun phrases: `grid.cell(at: position)`, `scrollback.lines(in: range)`.
- **Factory methods** begin with `make`: `makeRenderer(for: surface)`.
- **Initializers'** first argument doesn't continue a phrase with the type name: `GridSize(rows: 40, columns: 120)`.

### 5. Mutating / non-mutating pairs
| Operation is naturally a… | Mutating | Non-mutating |
|---|---|---|
| Verb | `sort()`, `append(_:)` | `sorted()`, `appending(_:)` (`-ed` / `-ing`) |
| Noun | `formUnion(_:)` | `union(_:)` (`form` prefix for the mutating one) |

### 6. Booleans and protocols
- Boolean properties and methods read as assertions: `isRunning`, `hasExited`, `canResize`, `isEmpty`.
- Protocols that describe **what something is** are nouns: `TerminalSurface`.
- Protocols that describe **a capability** end in `-able`, `-ible` or `-ing`: `Restorable`, `ProgressReporting`.

### 7. Casing
- `UpperCamelCase` for types and protocols; `lowerCamelCase` for everything else, including enum cases and constants.
- **Acronyms are uniformly cased** for their position: `paneID`, `url`, `ptySize`, `URLSession`, `TTYMode`, `utf8Bytes`.

### 8. Argument labels
- Omit the first label only when the argument is the direct object of the base name and the phrase reads naturally (`remove(pane)`), or the arguments can't be usefully distinguished (`min(a, b)`), or it's a value-preserving conversion (`Int64(someInt)`).
- When the first argument forms a prepositional phrase, label it with the preposition: `move(to: point)`, `split(pane, direction: .right)`.
- **Prefer default parameter values** over families of overloads, and put defaulted parameters at the end.

### 9. Use established terms correctly
Use terms of art (`scrollback`, `grid`, `glyph`, `atlas`) with their standard meaning,
and take shoji's domain terms from the [glossary](../architecture/glossary.md).
Avoid abbreviations other than well-known ones.

### 10. Organize files predictably
- One primary type per file, named after it: `PaneView.swift`.
- Conformances in extensions, either in the same file under `// MARK: - Protocol` or in `Type+Protocol.swift` when large.
- `// MARK: -` to section a file. No banner comments.
- Formatting is decided by `swift-format` (see [tooling.md](tooling.md)).

## Red flags

- A name that only makes sense if you read the declaration.
- Type names repeated in method names (`removePane(_ pane: Pane)`).
- `get` prefixes (`getTitle()`). Use a property.
- `ID`/`Id`/`id` inconsistently mixed.
- Overload families that differ only by an optional parameter.

## Related

- [api-design.md](api-design.md)
- [../principles/naming.md](../principles/naming.md)
- [../architecture/glossary.md](../architecture/glossary.md)
