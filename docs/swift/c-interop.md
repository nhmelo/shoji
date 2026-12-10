# Swift: C interop and unsafe pointers

> **Use this when:** calling a C API (libghostty, system C APIs, Core Text/Core Graphics C functions), using `Unsafe*Pointer`, or passing callbacks to C.
> **Tier:** 1 (language idiom). The Rust equivalent: [../rust/unsafe-and-ffi.md](../rust/unsafe-and-ffi.md).

Swift's `Unsafe…` APIs switch off the compiler's memory-safety guarantees. Treat them
like Rust `unsafe`: **small, wrapped, documented**.

## Rules

### 1. Wrap every C handle in an owning Swift type
```swift
/// A libghostty font context. Owns the underlying handle and frees it on deinit.
final class FontContext {
    private let handle: OpaquePointer

    init(config: FontConfig) throws {
        guard let handle = font_context_new(config.cValue) else {   // illustrative C API
            throw FontError.creationFailed
        }
        self.handle = handle
    }

    deinit { font_context_free(handle) }
}
```
- Raw pointers and C types **never escape** the wrapper's interface. Callers see Swift types.
- `deinit` (or a clear `close()` with documented semantics) releases the resource.
- Keep all C calls for one library in **one module**, so the surface is auditable.

### 2. Scoped pointers stay in scope
Pointers from `withUnsafeBytes`, `withUnsafeBufferPointer`, `withCString` and friends are
valid **only inside the closure**. Never store them, return them or capture them in an
escaping closure.

### 3. Document why each unsafe use is safe
Every non-trivial unsafe operation gets a comment saying why it's valid, the same way Rust
uses `// SAFETY:` comments:
```swift
// Safe: `buffer` outlives the call; the C function copies the bytes and doesn't retain the pointer.
bytes.withUnsafeBufferPointer { buffer in
    terminal_feed(handle, buffer.baseAddress, buffer.count)
}
```

### 4. Callbacks and context pointers
- Pass Swift objects to C as context using `Unmanaged`:
  - `passUnretained` when the Swift object is guaranteed to outlive the C registration (unregister in `deinit`).
  - `passRetained` when C holds it independently. Balance it with exactly one `release()` when C is done.
- C callbacks are `@convention(c)` and can't capture context; recover the object from the context pointer.
- State which thread or queue C calls back on, and hop to the right actor before touching isolated state.

### 5. Strings and sizes at the boundary
- Swift → C strings: `withCString` for the duration of the call.
- C → Swift: `String(cString:)` for NUL-terminated UTF-8. If the encoding isn't guaranteed, decode explicitly and handle failure.
- Convert integer types explicitly and checked (`Int32(exactly:)`, or clamp). Don't use truncating initializers on external values.

### 6. Thread safety follows the C library's documentation
Assume a C handle is **not** thread-safe unless documented otherwise. Confine it to one
actor or thread. Marking a wrapper `Sendable` requires a cited guarantee (see
[concurrency.md](concurrency.md#1-swift-6-mode-complete-checking-no-shortcuts)).

### 7. Test with sanitizers
Run the tests under **Address Sanitizer** and **Thread Sanitizer** with `cargo xtask sanitize`
([tooling](tooling.md#sanitizers)) for every interop change.

## Red flags

- `UnsafePointer`/`OpaquePointer` in a public or internal API outside the wrapper module.
- A pointer obtained from `withUnsafe…` used after the closure returns.
- `Unmanaged.passRetained` without a matching `release()`.
- C callbacks touching main-actor state without hopping to it.
- An unsafe block with no "why it's safe" comment.

## Related

- [../rust/unsafe-and-ffi.md](../rust/unsafe-and-ffi.md)
- [memory-and-performance.md](memory-and-performance.md)
