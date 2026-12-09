# Glossary

> **Use this when:** naming anything domain-related, in code, the protocol, the CLI, the UI or docs.

**One concept, one name, everywhere.** If a term here doesn't fit what you're building,
discuss and update the glossary first. Don't invent a synonym. Terms marked
*(tentative)* may change as the product takes shape.

## Domain

| Term | Meaning | Not to be confused with / don't call it |
|---|---|---|
| **Session** | The top-level unit that lives in the daemon: a named set of tabs that persists while the daemon runs. Created ad hoc or from a template. | Not "workspace", "project" or "group". |
| **Tab** | One page of a session, holding a layout of panes. | Not "window", "page" or "screen". |
| **Layout** | The tree of splits that arranges a tab's panes. Leaves are panes; inner nodes are splits with a direction and ratio. | Not "grid" (that's cells). |
| **Split** | An inner layout node dividing space between children, horizontally or vertically. | |
| **Pane** | One running program in a PTY, with its terminal state and scrollback. The leaf of a layout. | Not "terminal", "shell" or "view". |
| **Template** | A file describing a session to create: its tabs, layouts, and a pane spec for each pane. | Not "profile", "config" or "preset". |
| **Pane spec** (`PaneSpec`) | What to run in a pane: command, working directory, environment, restart policy. | |
| **Workspace** | The app's view of *everything* the daemon has: all sessions. Used for the app's mirror (`WorkspaceStore`) and UI layer (`WorkspaceUI`). | Not a synonym for session. |
| **Window** *(tentative)* | An app window displaying one session. Purely an app concept; the daemon doesn't know about windows. | Not "tab". |
| **Focus** | Which pane receives input, per tab. Owned by the daemon so all clients agree. | |

## Terminal

| Term | Meaning |
|---|---|
| **PTY** | The pseudo-terminal pair connecting a pane's process to the daemon. "Master" side is the daemon's end. |
| **VT engine** | The terminal emulator core (libghostty-vt) that turns output bytes into terminal state. |
| **Screen** | The visible grid of a pane: rows × columns of cells, plus cursor and modes. |
| **Cell** | One grid position: a grapheme, its attributes and colors. Wide characters occupy two cells. |
| **Scrollback** | Lines that have scrolled off the top of the screen, kept per pane up to a limit. |
| **Grid size** (`GridSize`) | A screen's dimensions in rows and columns. Never zero. |
| **Snapshot** (`ScreenSnapshot`) | An immutable copy of a pane's screen (and nearby scrollback) at a moment, as the app renders it. |
| **Dirty region** | The rows changed since a client's last update. |
| **Screen version** (`ScreenVersion`) | A point in a pane's screen history. A client passes the version it last saw and gets the dirty region since then, with the rows' current contents; versions let any number of clients each get their own dirty region without the pane keeping anything per client. |
| **Key event** (`KeyEvent`) | A keystroke as clients send it: the physical key (a W3C `KeyboardEvent.code` such as `KeyA`), modifiers, and the text it produced. The daemon encodes it into input bytes for the pane's keyboard modes. |
| **Reply** | Bytes the VT engine writes back to a pane's program, answering a query in its output, such as a cursor position report. |
| **Row number** | A row's position counted from the first row a pane ever had. Stable while output scrolls; renumbered only when a new *history generation* starts (a resize that rewraps lines, clearing the scrollback, a reset, or more output at once than the scrollback holds). |
| **Capture** | A pane's text as plain lines, the way a user copying it would get it: scrollback, then screen, with wrapped lines joined. |

## System

| Term | Meaning |
|---|---|
| **Daemon** (`shojid`) | The background process that owns all sessions and processes. |
| **App** | The macOS GUI client (`shoji.app`). |
| **CLI** (`shoji`) | The command-line client. |
| **Frame** | One protocol message on the socket: its length as 4 bytes, then the encoded message. |
| **Client** | Anything connected to the daemon's socket: the app, a CLI invocation, an agent. |
| **Agent** | An automated client (e.g. an AI coding agent) driving shoji through the CLI or protocol. |
| **Intent** | A request from the UI to change daemon state ("split pane 3 right"). |
| **Event** | A notification from the daemon that state changed. |
| **Attach / detach** | A client starting / stopping its subscription to a session's events. Detaching never affects processes. |
| **Surface** | The app-side view and renderer that displays one pane. |
| **Channel** | Which installation a build belongs to: `dev` (builds made while working on shoji) or `release` (the one used day to day). Each channel has its own bundle identity, daemon, state directory and logs, so dev builds never touch real sessions. See [build.md](../workflow/build.md#5-dev-builds-cant-touch-your-real-sessions). |
| **State directory** | A daemon's private directory (`0700`), one per user and channel, holding its lock file and socket. |
| **Build id** | The version and source revision stamped into every binary of one build, e.g. `0.1.0+3f2a9c1b7d04`. Used to detect a mismatched app and daemon. |
