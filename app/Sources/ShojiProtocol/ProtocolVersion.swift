extension WireProtocolVersion {
    /// The protocol version this build speaks.
    ///
    /// The Swift twin of `PROTOCOL_VERSION` in the `shoji-protocol` crate, which is the
    /// source of truth: bump both together (docs/architecture/ipc-protocol.md). The
    /// contract tests check this against the version in the golden fixtures, which Rust
    /// writes.
    public static let current = WireProtocolVersion.with {
        $0.major = 1
        $0.minor = 4
    }

    /// Whether a side speaking this version can talk to one speaking `other`: their major
    /// versions are equal. Minor versions only say which additions each side knows.
    public func isCompatible(with other: WireProtocolVersion) -> Bool {
        major == other.major
    }
}

extension WireProtocolVersion: CustomStringConvertible {
    /// The version as people write it, such as `1.2`.
    public var description: String { "\(major).\(minor)" }
}
