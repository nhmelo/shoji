# Security and privacy

> **Use this when:** touching the daemon socket, client permissions, the agent API, templates, clipboard or escape-sequence handling, or anything that stores or transmits pane contents.

shoji sees **everything** a developer does in a terminal: secrets in output, passwords
typed at prompts, tokens in environment variables. It also **runs commands** and lets agents drive
terminals. Mistakes here are serious.

## Rules

### 1. The socket is private to the user
- The daemon's socket lives in its state directory, `~/Library/Application Support/shoji/<channel>/`, which the daemon creates with mode `0700` (tightening it if it's looser, refusing it if another user owns it); the socket itself is `0600`. Its path must fit macOS's 103-byte limit, which `DaemonPaths` checks before the daemon starts.
- On every connection, verify the peer is the same user (`getpeereid`) and reject anything else.
- **No network listeners.** Remote access, if ever added, is a separate, explicit, authenticated feature with its own ADR.

### 2. Every client can do a lot, so say so
Any client on the socket can read pane contents, send input and start commands. That's by
design (agents need it), but it must be **documented to users**. Future work: per-client
**capability scopes** (e.g. read-only agents, or agents limited to one session). Design
protocol additions so scopes can be enforced later (operations clearly categorized as
read / input / control).

### 3. Templates are code
A template runs arbitrary commands, so loading one is like running a script.
- Templates in shoji's own config directory are trusted.
- Templates from anywhere else (e.g. a `.shoji/` file in a cloned repository) require **explicit user approval** the first time and again after they change. Never auto-run them.
- Show the user what will run before running it.

### 4. Terminal output is untrusted input
Programs (and anything they print, such as a file you `cat`) can emit escape sequences.
- **Clipboard writes** (OSC 52) are governed by a user setting; **clipboard reads** by programs are off by default.
- **Hyperlinks** (OSC 8) are shown with their real target before opening.
- Window/tab **titles** set by programs are sanitized by the daemon, so every client gets them clean: cut to 256 characters, with control characters and bidirectional-text controls stripped.
- Nothing in terminal output is ever executed or interpreted as a shoji command.
- The VT engine is fed untrusted bytes, so it's fuzzed (see [../rust/testing.md](../rust/testing.md#fuzzing)).

### 5. User content stays local
Pane contents, input, scrollback and environment never leave the machine, and are never
logged (see [observability.md](observability.md#4-never-log-user-content)). Anything
persisted to disk (e.g. saved scrollback, if ever added) is stored with user-only
permissions and documented.

### 6. Child processes get a clean inheritance
Children inherit only what they should: no daemon file descriptors (`O_CLOEXEC` everywhere,
`shojid` marks any descriptor it inherited close-on-exec at startup, and the child closes
any other that isn't before it runs the program), and an environment
the daemon builds for each pane. It starts from the user's account (`HOME`, `USER`,
`LOGNAME` and `SHELL` from the user database), the system's default `PATH`, and
`LC_CTYPE=UTF-8` unless the client sets a locale; then come the variables the client asked
for, which win; last are three the daemon always sets: `TERM=xterm-256color`,
`COLORTERM=truecolor` and `SHOJI_PANE`, the pane's id. Nothing from the daemon's own environment leaks through.
`shoji new-session` asks for its own `PATH`, `LANG` and `LC_*` variables, so commands are
found and speak the same language as they would there, plus those given with `-e`;
never the rest of its environment, which describes the terminal it runs in.

### 7. Validate all protocol input
Every message field is bounds-checked, every size capped, and every id verified to belong to
the requesting context. See [ipc-protocol.md](ipc-protocol.md#8-validate-everything-from-outside).

## Red flags

- A socket or state file without explicit permissions.
- A connection accepted without a peer-credential check.
- A template run without the trust check.
- Program-controlled strings displayed or used without sanitizing.
- Pane content written to logs, crash reports or disk.

## Related

- [ipc-protocol.md](ipc-protocol.md)
- [observability.md](observability.md)
- [../rust/unsafe-and-ffi.md](../rust/unsafe-and-ffi.md#8-pty-and-process-specifics)
