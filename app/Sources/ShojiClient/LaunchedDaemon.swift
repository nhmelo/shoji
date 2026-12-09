import Darwin
import Foundation
import Synchronization

/// A daemon this process started, watched until it exits.
///
/// The daemon runs in a process group of its own, so a Ctrl-C in a terminal that started
/// the app never reaches it, with standard input and output on `/dev/null` and no other
/// descriptor of ours. Its standard error is read until it closes, so the daemon can
/// never block writing there; the first few kilobytes are kept to explain a failed start.
/// A thread waits for it to exit and reaps it.
///
/// This file is ShojiClient's only use of C APIs and unsafe pointers.
final class LaunchedDaemon: Sendable {
    /// The most of the daemon's standard error kept.
    private static let stderrLimit = 16 * 1024

    private struct Watch {
        var stderr = Data()
        var exited = false
    }

    private let pid: pid_t
    private let watch = Mutex(Watch())

    /// Starts `executable` with `arguments`.
    ///
    /// - Throws: ``DaemonClientError/daemonNotStarted(executable:stderr:)`` if it can't be
    ///   started at all, such as when it doesn't exist.
    init(executable: URL, arguments: [String]) throws(DaemonClientError) {
        var pipe: [Int32] = [-1, -1]
        guard Darwin.pipe(&pipe) == 0 else {
            throw .daemonNotStarted(executable: executable.path, stderr: Self.describeErrno())
        }
        let (readEnd, writeEnd) = (pipe[0], pipe[1])
        // Our ends must not leak into other programs this process starts.
        _ = fcntl(readEnd, F_SETFD, FD_CLOEXEC)
        _ = fcntl(writeEnd, F_SETFD, FD_CLOEXEC)

        var pid: pid_t = 0
        let result = Self.spawn(executable.path, arguments: arguments, stderr: writeEnd, pid: &pid)
        close(writeEnd)
        guard result == 0 else {
            close(readEnd)
            throw .daemonNotStarted(
                executable: executable.path, stderr: String(cString: strerror(result)))
        }
        self.pid = pid
        let thread = Thread { [self] in watchUntilExit(stderr: readEnd) }
        thread.name = "shojid watcher"
        thread.start()
    }

    /// Whether the daemon has exited.
    var hasExited: Bool {
        watch.withLock { $0.exited }
    }

    /// What the daemon wrote to standard error so far, trimmed.
    var stderr: String {
        let bytes = watch.withLock { $0.stderr }
        return String(decoding: bytes, as: UTF8.self).trimmingCharacters(
            in: .whitespacesAndNewlines)
    }

    /// Kills the daemon, for one that never answered.
    func kill() {
        // ESRCH (already gone) needs no handling; the watcher reaps it either way.
        _ = Darwin.kill(pid, SIGKILL)
    }

    /// Reads standard error until the daemon closes it, then reaps the daemon.
    private func watchUntilExit(stderr fd: Int32) {
        var buffer = [UInt8](repeating: 0, count: 4096)
        while true {
            let count = read(fd, &buffer, buffer.count)
            if count < 0 && errno == EINTR { continue }
            guard count > 0 else { break }
            watch.withLock { watch in
                let room = max(0, Self.stderrLimit - watch.stderr.count)
                watch.stderr.append(contentsOf: buffer.prefix(min(count, room)))
            }
        }
        close(fd)
        var status: Int32 = 0
        while waitpid(pid, &status, 0) < 0 && errno == EINTR {}
        watch.withLock { $0.exited = true }
    }

    /// Starts `path` in a new process group, with `stderr` as its standard error, and sets
    /// `pid` to its process id. Returns 0, or the `errno` value saying why it failed.
    private static func spawn(
        _ path: String, arguments: [String], stderr: Int32, pid: inout pid_t
    ) -> Int32 {
        var attributes: posix_spawnattr_t?
        posix_spawnattr_init(&attributes)
        defer { posix_spawnattr_destroy(&attributes) }
        // A new process group; only the descriptors the file actions set up are inherited;
        // every signal at its default disposition and none blocked, whatever ours are.
        let flags =
            POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGDEF
            | POSIX_SPAWN_SETSIGMASK
        posix_spawnattr_setflags(&attributes, Int16(flags))
        posix_spawnattr_setpgroup(&attributes, 0)
        var allSignals = sigset_t()
        sigfillset(&allSignals)
        posix_spawnattr_setsigdefault(&attributes, &allSignals)
        var noSignals = sigset_t()
        sigemptyset(&noSignals)
        posix_spawnattr_setsigmask(&attributes, &noSignals)

        var actions: posix_spawn_file_actions_t?
        posix_spawn_file_actions_init(&actions)
        defer { posix_spawn_file_actions_destroy(&actions) }
        posix_spawn_file_actions_addopen(&actions, STDIN_FILENO, "/dev/null", O_RDONLY, 0)
        posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0)
        posix_spawn_file_actions_adddup2(&actions, stderr, STDERR_FILENO)

        // Safe: each string is copied with strdup and freed after posix_spawn returns,
        // which has copied them into the child by then. The array ends with nil, as
        // posix_spawn requires, and lives until the call returns.
        let argv: [UnsafeMutablePointer<CChar>?] = ([path] + arguments).map { strdup($0) } + [nil]
        defer { for argument in argv { free(argument) } }
        return posix_spawn(&pid, path, &actions, &attributes, argv, environ)
    }

    private static func describeErrno() -> String {
        String(cString: strerror(errno))
    }
}
