# Swift: AppKit and UI

> **Use this when:** building windows, splits, pane views, keyboard or IME input, menus, settings, or anything the user sees outside the terminal grid itself.
> **Tier:** 1 (language idiom)

shoji must **feel native**: it behaves like a well-made Mac app in every place the user
would expect it to (menus, shortcuts, window behavior, text input, accessibility), and it is
fast everywhere.

## Rules

### 1. AppKit for the core, SwiftUI for the simple parts
| Use AppKit for | Use SwiftUI for |
|---|---|
| Terminal surfaces (`NSView` + `CAMetalLayer`) | Settings window |
| Split layout and resizing | Template editor forms, palettes, popovers |
| Windows, tabs, the responder chain, menus | Simple panels and lists |
| Keyboard and IME input | |

Host SwiftUI inside AppKit with `NSHostingView` / `NSHostingController`. Don't host
terminal surfaces inside SwiftUI layouts, because you lose control over layout passes and input.
Don't fight a framework: if something is hard in SwiftUI, do it in AppKit.

### 2. One-way data flow; the daemon is the truth
```
daemon ──events──► DaemonClient ──► WorkspaceStore (@MainActor, @Observable) ──► views
   ▲                                                                              │
   └────────────────────── commands (intents) ◄──────────────────────────────────┘
```
- **The daemon owns the truth** about sessions, panes and layouts. The app holds a **mirror** (`WorkspaceStore`) updated from daemon events.
- **Views render the store** and **send intents** ("split pane 3 right"). They never mutate the mirror directly.
- **Optimistic UI** (showing a split before the daemon confirms it) is allowed only for latency-critical interactions, must be reconciled with the daemon's answer, and must roll back on failure.

### 3. Views are thin
Views and view controllers handle layout, drawing and event forwarding. **Decisions**
(what happens on close, where focus goes, how a template maps to a layout) live in
models or controllers that can be tested **without AppKit**. A view controller longer
than a few hundred lines is a sign that logic has crept in.

### 4. Terminal input is raw, and must support input methods
- Terminal views receive raw key events (`keyDown(with:)`) and send them to the daemon as key events: the physical key, the modifiers, and the text the key produced. The daemon turns them into terminal input bytes, because the modes that decide those bytes (application cursor keys, the kitty keyboard protocol) live there. The app never encodes terminal input itself.
- Implement **`NSTextInputClient`** for IME composition (Japanese, Chinese, Korean input, dead keys, the emoji picker). Showing the marked (in-progress) text correctly is part of being native.
- App shortcuts (⌘-keys) go through the **menu** and **responder chain**, not ad-hoc key monitoring. Only keys the app doesn't claim go to the terminal.

### 5. Follow macOS conventions
- **Standard menus** (App, File, Edit, View, Window, Help) with standard key equivalents. Every command is reachable from a menu, so it's discoverable and remappable in System Settings.
- **Respect system settings**: appearance (light/dark), accent color, Reduce Motion, Increase Contrast, scroll direction and trackpad behavior.
- **Window behavior**: full screen, tabs and window restoration behave the way users expect from other Mac apps.
- **Closing** works as in Terminal: ⌘W (File ▸ Close Pane) and the window's close button close the pane on show and end its program, asking first if it runs a foreground job, and show the next running pane; the window closes when none is left. Quitting (⌘Q) is how to leave sessions running.
- **Accessibility**: all chrome (tabs, splits, sidebar, settings) is reachable by keyboard and labeled for VoiceOver. Terminal content exposes text to accessibility APIs.

### 6. Layout performance
- Split-pane resizing must hold the frame rate. Lay out terminal pane frames **manually** from the layout tree in `layout()`, rather than through a large Auto Layout constraint graph.
- During live resize, resize the rendering surface immediately and **debounce** PTY resize notifications to the daemon, sending the final size when resizing settles. Programs re-wrap on each resize, which is expensive.
- Use Auto Layout freely for ordinary chrome (toolbars, settings).

### 7. Everything UI is on the main actor
AppKit and SwiftUI types are main-actor isolated. Keep it that way. Background results
are delivered to the main actor in small, cheap updates. See [concurrency.md](concurrency.md).

## Red flags

- Business logic in an `NSView` subclass or a SwiftUI `body`.
- Views mutating the store directly instead of sending intents.
- Global `NSEvent` monitors for app shortcuts.
- A terminal view without `NSTextInputClient`.
- Commands that exist only as shortcuts with no menu item.
- A PTY resize sent on every frame of a live resize.

## Related

- [concurrency.md](concurrency.md)
- [rendering-metal.md](rendering-metal.md)
- [../architecture/README.md](../architecture/README.md)
