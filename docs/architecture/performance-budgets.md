# Performance budgets

> **Use this when:** working on anything in the input, output or rendering path, or claiming a performance improvement.

"Super fast and smooth" is a product requirement, so it gets **numbers**. These budgets
are **initial targets**. Measure them on the prototype, then revise them here with the
data. A change that breaks a budget is a bug, even if it's functionally correct.

## Budgets

| What | Budget | How to measure |
|---|---|---|
| **Frame time** (app) | Every frame finishes within the display interval: **8.3 ms at 120 Hz**. Main-thread work per frame stays well under that (aim ≤ 2 ms). Measured offscreen for a full 5K screen: 0.67 ms CPU and 0.34 ms GPU for new content. In a real window showing a pane that prints as fast as it can (release, 1600 × 1000 pixels, 60 Hz): every frame one refresh after the last, main-thread work 0.07 ms median and 0.09 ms p99, GPU 0.03 ms ([numbers](../swift/rendering-metal.md#measurements)). | Metal System Trace, Animation Hitches instrument, signposts, `FrameBudgetTests` |
| **Dropped frames while scrolling** | **Zero** during trackpad scrolling of a full scrollback. Wheel scrolling through 10,000 rows, release build, 60 Hz: no hitches, a frame every refresh while gliding ([numbers](../swift/rendering-metal.md#measurements)). Trackpad not yet measured | Hitches and `os_signpost` instruments (the Animation Hitches template records the whole system: gigabytes in a minute) |
| **Daemon hop latency** | The daemon adds **< 1 ms p99** between PTY output and the client receiving it, and between client input and the PTY write Release build, M4 Max, the app attached: output p99 66 µs for typed echo, 123 µs for a pane printing every 10 ms, 426 µs (worst 613 µs) for a pane printing as fast as it can; input p99 36 µs | `shoji debug stats`: input latency per pane, output latency per client ([observability rule 6](observability.md#6-count-what-matters-for-the-budgets)) |
| **Input to screen** | Keystroke-to-photon no worse than a fast native GPU terminal running the same program | High-speed camera or the typing-latency tool of choice; compare side by side |
| **Throughput isolation** | A pane printing as fast as it can (`cat` a huge file, `yes`) must not make **other** panes' input or rendering laggy | Manual test + benchmark with a flood pane and a latency probe pane. `a_flooding_pane_does_not_slow_input_to_another` (in `shoji-daemon`) measures a probe pane's echo latency, from input sent to the change seen by a client, with and without a `yes` pane that a client keeps reading. Release build, M4 Max: p99 35–58 µs flooded, 40–70 µs quiet, so no measurable effect. Not yet measured: through the socket, or in the app |
| **Throughput** | Processing output is comparable to fast GPU terminals. Release build, M4 Max, `cat` of the system word list in a loop: 174 MiB/s with no client and 195 MiB/s with the app attached (it was 46 MiB/s before the app paced its updates). Not yet compared side by side with another terminal | `cat` a large file benchmark; `shoji debug stats` gives the bytes |
| **Idle** | ~0% CPU and **no periodic wakeups** when nothing changes (apart from cursor blink, if enabled). Release build, shell at a prompt: the daemon 0 wakeups and no CPU time over minutes; the app 0 idle wakeups since launch and 10 ms of CPU in a minute | `top -stats pid,cpu,idlew,time` (`IDLEW` is a running total), Activity Monitor energy tab, `powermetrics` |
| **Reattach** | Opening the app with existing sessions shows the first frame **< 200 ms** after launch. Release build, M4 Max: 153 ms median (131–171 ms, five launches), of which about 80 ms passes before the app's delegate runs (AppKit, Metal and font setup) | `xctrace record --instrument os_signpost --instrument "dyld Activity" --launch`: dyld's first activity to the first `Present` signpost |
| **Template startup** | Panes in a template spawn **concurrently**; layout appears immediately while commands start | Tracing |
| **Memory** | Bounded per pane by the scrollback limit; no growth with time for a steady workload. Release build, three panes (80 × 24, 300 × 80, 200 × 50 with colors) printing as fast as they can for 10 minutes, 74 GiB in all: daemon RSS 47 MiB at the start, 53 MiB after 10 s, then flat at 52 MiB | Allocations instrument, daemon RSS over a long run |

## Rules

### 1. Measure, then claim
Any change that claims to improve performance includes **before/after numbers** for
the relevant budget. Any change to a hot path is checked against the budgets.

### 2. Protect the hot paths
- **Daemon:** PTY read → VT → diff → encode → send. No blocking, no per-byte allocation, no per-client stalls. See [../rust/performance.md](../rust/performance.md).
- **App:** decode → snapshot → frame build → present. Nothing blocking or allocating per frame. See [../swift/rendering-metal.md](../swift/rendering-metal.md).
- **Input:** event → bytes → socket → PTY. Never queued behind output.

### 3. Isolate, don't just accelerate
Most "feels slow" problems are one slow thing blocking a fast one. Prefer designs where
work for one pane or client **can't** delay another (separate tasks, bounded queues,
coalescing) over making everything faster.

### 4. Update the numbers
When measurements show a budget is wrong (too lax or impossible), update this file with
the data and reasoning. Don't silently ignore it.

## Related

- [../rust/performance.md](../rust/performance.md)
- [../swift/rendering-metal.md](../swift/rendering-metal.md)
- [../swift/memory-and-performance.md](../swift/memory-and-performance.md)
- [observability.md](observability.md)
