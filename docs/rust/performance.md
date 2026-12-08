# Rust: performance

> **Use this when:** working on a hot path (PTY output, VT parsing, screen diffing, protocol encoding), or optimizing anything.
> **Tier:** 1 (language idiom). Targets: [../architecture/performance-budgets.md](../architecture/performance-budgets.md).

Speed is a core feature of shoji, but **clarity is the default** and optimization is
done **with measurements, behind clean interfaces**. An optimization nobody measured
is just complexity.

## The hot path

```
PTY read ──► VT engine (libghostty) ──► dirty-region diff ──► encode ──► socket write ──► app
   bytes          terminal state           changed cells        frames
```

This path runs for every byte a program prints. `cat` of a 1 GB file, or a build
spewing logs, must not stall input handling, other panes, or other clients.

## Rules

### 1. Measure before and after
- **Benchmarks:** `criterion` or `divan` in `benches/`, for anything on the hot path. A change that claims a speedup includes before/after numbers in its description.
- **Profiling:** `samply` or `cargo flamegraph` on a release build with debug line tables.
- **Tracing spans** around stages (parse, diff, encode) to find where latency goes in real use.

### 2. Don't allocate per byte, per cell or per frame
- Reuse buffers: keep a `Vec<u8>` / `BytesMut` in the owning struct and `clear()` it rather than allocating a new one.
- Preallocate with `Vec::with_capacity` when the size is known.
- Avoid `format!`, `to_string()` and `String` building on hot paths. Write into a reused buffer.
- Output-parameter style (`fn encode_into(&self, out: &mut Vec<u8>)`) is acceptable **here** for buffer reuse; name it `…_into`.

### 3. Batch work
- Read PTY output in large chunks and parse them in one call, not byte by byte.
- Coalesce screen updates: send **the current state of dirty regions** at most once per client frame, not every intermediate change. See [async-and-concurrency.md](async-and-concurrency.md#5-bound-every-channel-and-decide-the-overflow-policy).
- Don't spawn a task per message or per chunk.

### 4. Choose data layouts for the access pattern
- Contiguous `Vec`s over linked structures and maps where iteration dominates.
- Index by id into a `Vec`/slab rather than chasing `Arc` pointers.
- Keep hot structs small; move rarely-used fields behind a `Box`.
- `SmallVec` / arena allocation only after a profile shows allocation cost.

### 5. Avoid dynamic dispatch and locks inside tight loops
Hoist `dyn Trait` calls, lock acquisitions and hash lookups out of per-cell loops.
Do them once per batch.

### 6. Keep optimized code behind a clean interface
Fast code is often less obvious. Contain it inside a deep module with a simple
interface, and comment **why** it's written that way (with the benchmark that justified
it). Callers should never have to know.

### 7. Release profile
```toml
[profile.release]
lto = "thin"
codegen-units = 1
debug = "line-tables-only"   # keeps profiles readable; strip separately for distribution
```
Consider a different global allocator (e.g. `mimalloc`) only with a benchmark showing it helps `shojid`.

## Red flags

- "Optimization" without a benchmark or profile.
- `clone()`, `format!` or `Vec::new()` inside a per-byte or per-cell loop.
- A task or channel message per PTY read chunk per client without coalescing.
- Unsafe code added for speed without a measured gain.

## Related

- [../architecture/performance-budgets.md](../architecture/performance-budgets.md)
- [async-and-concurrency.md](async-and-concurrency.md)
- [testing.md](testing.md#benchmarks)
