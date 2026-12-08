# Swift: rendering with Metal

> **Use this when:** working on terminal drawing, glyphs, the frame loop, scrolling or anything per-frame.
> **Tier:** 1 (language idiom). Budgets: [../architecture/performance-budgets.md](../architecture/performance-budgets.md).

> **Status:** initial guidance. Refine it with measurements from the prototype, and record major design choices in an [ADR](../decisions/README.md).

Smoothness is a headline feature. The renderer's job is to put the current screen on
the display **every refresh, on time**, with scrolling that tracks the user's fingers
pixel by pixel.

## Architecture

```
ScreenSnapshot (immutable, Sendable)      ← built from daemon updates, off the main thread
        │
        ▼
FrameBuilder   – turns cells into instance data (glyph index, position, colors)
        │
        ▼
Renderer       – encodes draw calls into a CAMetalLayer drawable, once per display frame
```

The renderer consumes **immutable snapshots**. It never reads mutable model state that
another thread may be changing.

## Rules

### 1. Drive frames from the display, draw only when needed
- Use the display-synchronized link (`CAMetalDisplayLink`, or the `NSView` display link) so frames align with the screen's refresh, including 120 Hz ProMotion.
- **Render only when something changed** (new snapshot, scroll offset, cursor blink, selection). An idle terminal draws nothing.

### 2. Zero allocations in steady state
- Create **pipeline states, samplers and other long-lived objects at startup**. Never compile shaders on the frame path.
- Use a small **ring of reusable buffers** (typically three) for per-frame data, guarded so the CPU never writes a buffer the GPU is still reading.
- Reuse CPU-side arrays between frames (`removeAll(keepingCapacity: true)`).
- No `String` work, dictionary building or object creation per cell or per frame.

### 3. Rasterize glyphs once into an atlas
- Rasterize glyphs with Core Text into a **glyph atlas texture** on first use; cache by (font, glyph, style, scale).
- Handle atlas growth and eviction deliberately (e.g. grow, then rebuild when full), and never mid-frame.
- Re-rasterize on backing scale factor changes (moving between Retina and non-Retina displays).

### 4. Draw the grid with few draw calls
Draw cell backgrounds, glyphs, and decorations (cursor, underline, selection) as **instanced
quads**, one draw call per layer, not per cell or per line.

### 5. Scrolling is pixel-precise and local
- Scroll offsets are in **pixels**, not lines. The shader applies a sub-line offset, so motion is continuous.
- Use `NSEvent.scrollingDeltaY` with `hasPreciseScrollingDeltas`, and honor the **momentum phase** so trackpad inertia feels like the rest of macOS. Never round to whole lines during a gesture.
- The app keeps enough scrollback **locally** to scroll without waiting on the daemon, and prefetches more ahead of the viewport. Scrolling never blocks on a round trip.

### 6. Keep the frame on time
- CPU work for a frame (building instance data from a snapshot) must fit well inside the frame budget. Build incrementally from **dirty rows**, not the whole grid, whenever possible.
- Do frame preparation **off the main thread** when it's measurable; the main thread handles input and layout.
- Never wait on the GPU on the main thread.

### 7. Color and correctness
- Set the layer's color space explicitly and handle sRGB vs Display P3 deliberately.
- Text rendering must match platform expectations: correct font fallback, ligatures (when enabled), wide (CJK) and emoji glyphs spanning two cells.

### 8. Measure with the right tools
- **Metal System Trace** and the **Metal HUD** for frame pacing and GPU time.
- `os_signpost` intervals around frame phases (snapshot → build → encode → present), so traces show where time goes.
- Frame-time regressions are bugs. Add a benchmark or a signpost-based check for anything you optimize.

## Red flags

- Allocation, shader compilation or font loading inside the frame callback.
- One draw call per cell or line.
- Scrolling quantized to lines during a trackpad gesture.
- The renderer reading mutable model state.
- Redrawing continuously while idle.

## Related

- [memory-and-performance.md](memory-and-performance.md)
- [appkit-ui.md](appkit-ui.md#6-layout-performance)
- [../architecture/performance-budgets.md](../architecture/performance-budgets.md)
