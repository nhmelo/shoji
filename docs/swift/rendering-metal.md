# Swift: rendering with Metal

> **Use this when:** working on terminal drawing, glyphs, the frame loop, scrolling or anything per-frame.
> **Tier:** 1 (language idiom). Budgets: [../architecture/performance-budgets.md](../architecture/performance-budgets.md).

> **Status:** the renderer exists in `TerminalRendering`. The design choices and
> measurements below are from building it; refine them as the app grows.

Smoothness is a headline feature. The renderer's job is to put the current screen on
the display **every refresh, on time**, with scrolling that tracks the user's fingers
pixel by pixel.

## Architecture

```
ScreenSnapshot (immutable, Sendable)   ← built from daemon updates, off the main thread
        │
        ▼
SurfaceRenderer  – owns the CAMetalLayer and the host view's display link; draws at the
        │          next refresh after a change (snapshot, scroll offset, size or scale)
        ▼
FrameRenderer    – builds instance data from the snapshot into a ring slot (only when the
        │          content, scale or atlas changed) and encodes three instanced draws
        ▼
GlyphAtlas       – rasterizes each glyph once with Core Text (TerminalFont) and uploads it
```

The renderer consumes **immutable snapshots**. It never reads mutable model state that
another thread may be changing. `SurfaceRenderer` is the module's interface; the host view
embeds its `layer`, calls `drawInStep(with:)` once, calls `show(_:)`, sets `scrollOffset` and
calls `resize(to:scale:)`.
`FrameRenderer` draws into any texture, which is how the tests render offscreen.

## Rules

### 1. Drive frames from the display, draw only when needed
- Use the host view's display link (`NSView.displayLink(target:selector:)`) and draw into `layer.nextDrawable()`, so frames align with the refresh of whichever display the view is on, including 120 Hz ProMotion. Not `CAMetalDisplayLink`: in a real window it gave three frames, then none for about a second (its drawables weren't returned), so scrolling updated about once a second.
- **Render only when something changed** (new snapshot, scroll offset, cursor blink, selection). An idle terminal draws nothing.
- **Take updates at the rate you draw them.** The renderer calls `frameDrawn` after each frame, and the window controller passes it to `WorkspaceStore.screenDrawn()`, which tells the daemon the screen was shown so it sends the next update. Without it, a pane printing as fast as it could sent the app about 11,000 updates a second, nearly all never drawn: the daemon and the app each used nearly two cores, and output went through at 46 MiB/s. Paced, the app took one update per refresh, used 0.07 cores, and output went through at 195 MiB/s.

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
- **A wheel glides.** Events with no gesture phase (`phase` and `momentumPhase` empty) are wheel notches, in lines or, from some mouse drivers, in points. Moved at once they jump, so `WheelGlide` eases the view to where the notches say: a critically damped spring (stiffness 13, so a notch settles in about 0.36 s, chosen by feel), stepped by the view's display link only while it glides. A notch mid-glide keeps the current speed. Trackpad and Magic Mouse gestures follow the fingers 1:1.
- The app keeps enough scrollback **locally** to scroll without waiting on the daemon, and prefetches more ahead of the viewport. Scrolling never blocks on a round trip.
- How it's done: `WorkspaceStore.screen` is a snapshot of the rows on view plus a screen above and below, and an offset in rows into it. Within the snapshot, a scroll only moves the offset, and the window controller sets `scrollOffset` without a new `show(_:)`. Rows not fetched yet are blank until they arrive. The store fetches three screens of rows each way (`FetchRows`, by row number) and forgets rows far from the view. Input sends the view back to the bottom, and the rest of that flick's momentum is ignored.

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

## How `TerminalRendering` does it

- **The frame loop runs on the main thread.** The view's display link is on the main run loop and is paused whenever nothing is left to draw, so an idle surface wakes nothing. `nextDrawable()` could wait (up to its one-second timeout) only if every drawable were still on screen or queued for it, which at one frame per refresh doesn't happen; a frame with no drawable is skipped (signpost `No drawable`) and retried. A full screen builds well inside the 2 ms main-thread budget (see [measurements](#measurements)), so there is no render thread. Move frame building off the main thread when a measurement says so, for example with many visible surfaces.
- **The GPU is never waited on.** Three ring slots are guarded by a semaphore that is only polled. When the GPU holds all three, the frame is skipped and retried at the next refresh.
- **Only what changed is rebuilt.** Instance data is rebuilt for new content, a new scale or a replaced atlas. A scroll-only frame redraws the last slot with a new offset. Each new snapshot rebuilds the whole screen for now; build from dirty rows when measurements call for it.
- **Three draw calls.** First backgrounds, then the block cursor last among them so it covers both halves of a wide grapheme. Then glyphs. Then underlines, strikethroughs and bar or underline cursors. The vertex shader reads instances from `device` buffers by `instance_id`, with no vertex descriptors. The Swift instance structs mirror the shader's, and a test checks their sizes.
- **Everything lands on whole pixels.** Cell sizes and glyph offsets are whole pixels, and the shader rounds the scroll offset. So glyphs are copied texel for texel with `texture.read`, with no sampler and no filtering.
- **Color.** The drawable is `bgra8Unorm` and the layer's color space is sRGB; snapshot colors are sRGB bytes. Glyph coverage is blended premultiplied in sRGB-encoded values, with font smoothing off. Display P3 and linear-light blending are still open.
- **Glyph atlas.** It has two textures: `r8Unorm` coverage, tinted with the foreground color, and premultiplied `bgra8Unorm` color for emoji. Glyphs are keyed by grapheme, bold, italic and width. The font and scale belong to the atlas, so a scale change replaces it.
  - **Font faces.** `TerminalFont` finds the bold and italic faces once, when the renderer is made. A scale change or a replaced atlas resizes the faces it already has, which needs no lookup. A lookup is a synchronous call to the system font service (`fontd`) that can take milliseconds, and it has been seen never to return (see [testing.md](testing.md#7-render-tests-compare-images-with-tolerance)).
  - **Rasterizing.** A glyph is rasterized on first use from a `CTLine`, so font fallback and grapheme clusters just work. The first glyph that falls back to a font the process hasn't used yet waits on `fontd`, on the main thread: about 10 ms for the first CJK glyph, against 0.07 ms for the first emoji. Moving rasterizing off the main thread is still open.
  - **Uploading.** New glyphs are uploaded by a blit from a staging buffer, encoded in the same command buffer before the draws. So uploads never race frames in flight.
  - **Growth and eviction.** A full texture doubles, its old contents are blitted over, and shelf packing keeps every glyph where it was. Textures stop growing at 8192². A glyph that still doesn't fit marks the atlas full, and the atlas is replaced when the next snapshot arrives: never mid-frame, and a screen that alone overflows it can't rebuild in a loop.
- **Wide graphemes and emoji.** A wide grapheme spans its cell and the next, which only contributes a background. Color glyphs are centred in their cells and shrunk if needed to fit. Other glyphs keep their natural position and may overhang, like italics.
- **Shaders are compiled ahead of time.** `cargo xtask` compiles `Shaders/*.metal` into `default.metallib` ([build.md](../workflow/build.md#bundle-layout)). The app passes the library in (`device.makeDefaultLibrary()` in the bundle); tests load it from `SHOJI_SHADER_LIBRARY`.

## Measurements

Apple M4 Max, release build. The synthetic full screen is 320 × 90 cells, a 5K display at
2× (5120 × 2880 pixels) in Menlo 13. Every cell holds a glyph, and every fourth cell has its
own background. Times are medians over 40 frames. CPU time is encoding on the calling
thread; GPU time is the command buffer's.

| Frame | CPU | GPU |
|---|---|---|
| First (rasterizes about 140 glyphs) | 4.3 ms | 8.5 ms |
| New content, glyphs already in the atlas | 0.67 ms | 0.34 ms |
| Scroll only | 0.007 ms | 0.34 ms |

**Allocations in steady state: none.** This was measured with Instruments' Allocations
template on the release test binary, over 20 new-content and 20 scroll-only frames after
warm-up. The renderer made no allocations. The whole process made five, all one-time
Objective-C method-cache inserts and a dispatch timer. Metal serves command buffers and
encoders from its own pools.

`FrameBudgetTests` renders the same screen on every `cargo xtask test`. That run is a debug
build, so it checks only the GPU times and the scroll-only CPU time against the budget.

**In a real window** (release app, 800 × 532 points on a 60 Hz display, wheel scrolling
through a 10,000-row scrollback, Instruments' Hitches and `os_signpost`): 127 frames while
gliding, 109 of the 126 gaps between them exactly one refresh, the rest between separate
glides; no hitches; no frame skipped for a drawable or a GPU slot. Encoding took 0.04 ms
median, 1.2 ms at most. Trackpad gestures weren't measured (no trackpad to hand; the
automation's events are wheel notches).

**Under a flood** (release app, 100 × 30 cells, 1600 × 1000 pixels on a 60 Hz display,
Metal System Trace and `os_signpost`, a pane printing the system word list as fast as it
can): 636 frames in 10.6 s, every one presented one refresh after the last (16.67 ms
median, 16.83 ms at most). Per frame on the main thread: `Build` 0.014 ms, `Encode` 0.040
ms, `Present` 0.011 ms (medians; together under 0.1 ms at p99). GPU time 0.032 ms per
frame.

The signposts to read a scroll by: `Scroll` (each event, with its rows and phases) and
`Offset` (each new position handed to the renderer) in category `input`; `Build`, `Encode`,
`Present`, and `No drawable` or `GPU behind` for a skipped frame, in category `render`.

## Red flags

- Allocation, shader compilation or font loading inside the frame callback.
- One draw call per cell or line.
- Scrolling quantized to lines during a trackpad gesture, or a wheel notch moved in one frame.
- The renderer reading mutable model state.
- Redrawing continuously while idle.

## Related

- [memory-and-performance.md](memory-and-performance.md)
- [appkit-ui.md](appkit-ui.md#6-layout-performance)
- [../architecture/performance-budgets.md](../architecture/performance-budgets.md)
