# Rust: `unsafe` and FFI

> **Use this when:** writing or reviewing any `unsafe` code, calling C (libghostty, libc), or doing PTY and process syscalls.
> **Tier:** 1 (language idiom)

`unsafe` means "the compiler can't check this; a human promises it's correct". In
shoji, unsafe code sits at the bottom of the most critical process. A memory bug
there takes down every shell the user has. Keep it **small, isolated, documented and
tested**.

## Rules

### 1. `unsafe` lives only in designated places
Only these crates/modules may contain `unsafe` (update this list when it changes):

| Location | Why |
|---|---|
| `shoji-vt-sys` | Raw bindings to libghostty (generated, no logic); its link tests call the C API directly |
| `shoji-vt::{ffi, terminal, render, history, key}` | Safe wrapper over `shoji-vt-sys`: object ownership and result codes, the terminal and its callbacks, reading the screen, numbering rows and reading history through tracked references and viewport scrolling, encoding keys |
| `shoji-daemon::pty` | Setting up a pane's program between `fork` and `exec` (new session, controlling terminal), registering the PTY master with tokio, marking inherited descriptors close-on-exec and closing leaked ones in the child, naming the foreground job with `proc_name` |
| `shoji-daemon::account` | Reading the user's entry (login shell, home) from the user database with `getpwuid_r` |

The workspace denies `unsafe_code` everywhere (see [tooling.md](tooling.md)). A designated
module opts back in with `#![allow(unsafe_code, reason = "…")]` at the top of that module only.
Adding a new location means updating this table in the same change.

### 2. Every `unsafe` block has a `// SAFETY:` comment
The comment explains **why each requirement of the unsafe operation is satisfied here**,
not what the code does:

```rust
// (Illustrative: function names depend on the real libghostty C API.)
// SAFETY: `term` was created by `ghostty_terminal_new` in `Terminal::new` and is
// only freed in `Drop`, so it is valid for the lifetime of `&self`. `bytes` is a
// valid slice for the duration of the call; libghostty does not retain it.
unsafe { sys::ghostty_terminal_feed(self.term.as_ptr(), bytes.as_ptr(), bytes.len()) };
```

Every `unsafe fn` has a `# Safety` doc section listing the caller's obligations.
Clippy enforces both (`undocumented_unsafe_blocks`, `missing_safety_doc`).

### 3. Wrap unsafe in a sound, safe API
The safe wrapper must be **sound**: **no** sequence of safe calls, with any inputs, can
cause undefined behavior. If a safe function could cause UB for some input, that's a
critical bug, even if "nobody calls it that way".

- Keep unsafe blocks **as small as possible**. Do the safe preparation outside them.
- Prefer existing safe crates for syscalls (`rustix`, `nix`) over raw `libc` where they cover what you need.

### 4. FFI structure: `-sys` crate + safe wrapper
- **`*-sys` crate**: `bindgen` output and linking only. No logic, no "helpful" wrappers.
- **Wrapper crate**: owns all `unsafe` calls and exposes an idiomatic Rust API: RAII types, `Result` errors, slices instead of pointer+length, `&str`/`CStr` instead of raw `char*`.
- Document **ownership across the boundary** on every wrapper: who allocates, who frees, how long pointers remain valid, whether C retains anything.
- C handles are wrapped in a type that frees them in `Drop`. Use `NonNull<T>` for non-null pointers and `Option<NonNull<T>>` for nullable ones.
- `#[repr(C)]` on any struct shared with C.

### 5. Never unwind across FFI
A Rust panic must never unwind into C. Plain `extern "C"` functions abort the process if a
panic reaches the boundary. For **callbacks C calls into Rust**, wrap the body in
`std::panic::catch_unwind` and convert a panic into an error code or logged no-op, because
an abort here kills the daemon and all user shells.

### 6. Don't assume thread safety
Don't implement `Send` or `Sync` for an FFI wrapper unless the C library's
documentation guarantees it, and cite that guarantee in a `// SAFETY:` comment on the
`unsafe impl`. When in doubt, confine the handle to one task or thread.

### 7. Handle strings and lengths at the boundary
- Rust → C: `CString::new` (fails on interior NUL, so handle it). Keep the `CString` alive for as long as C uses the pointer.
- C → Rust: `CStr::from_ptr`, then decide explicitly between `to_str()` (fail on invalid UTF-8) and `to_string_lossy()`.
- Terminal data is **bytes**, not text. Keep it as `&[u8]` until something needs text.

### 8. PTY and process specifics
- Set `O_CLOEXEC` on every fd the daemon opens, so children don't inherit daemon fds. On
  macOS, std's pipes and accepted sockets only get it in a second call, so a fork on
  another thread can catch one without it; the child closes those before `exec`.
- Between `fork` and `exec`, only async-signal-safe operations (no allocation, no locks, no logging). Prefer `posix_spawn`-style APIs or a well-reviewed crate that handles this.
- Reap children (`SIGCHLD` / `waitpid`) so they don't become zombies; the pane's exit status comes from here.

### 9. Test unsafe code harder
- Pure-Rust unsafe: run tests under **Miri** (`cargo +nightly miri test -p <crate>`).
- FFI code: run tests under **AddressSanitizer** with `cargo xtask sanitize` (the pinned nightly, `-Zsanitizer=address`) for every change to it.
- Fuzz anything that feeds external bytes into C (see [testing.md](testing.md#fuzzing)).

## Red flags

- `unsafe` outside the designated locations.
- An `unsafe` block without `// SAFETY:`, or one that just says "this is safe".
- A safe `pub fn` that takes a raw pointer.
- `unsafe impl Send/Sync` without a citation.
- Logic in a `-sys` crate.
- An `extern "C"` callback with no `catch_unwind`.

## Related

- [error-handling.md](error-handling.md#daemon-resilience)
- [../swift/c-interop.md](../swift/c-interop.md): the Swift equivalent
- [../principles/layers-and-abstractions.md](../principles/layers-and-abstractions.md): why safety wrappers aren't pass-throughs
