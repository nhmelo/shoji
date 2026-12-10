//! Which protocol version this build speaks.

use crate::ProtocolVersion;

/// The protocol version this build speaks.
///
/// Bump `minor` when adding to the schema, and `major` (with a new `shoji.vN` package)
/// for any change that isn't an addition. See the compatibility rules at the top of
/// `shoji.proto`.
pub const PROTOCOL_VERSION: ProtocolVersion = ProtocolVersion { major: 1, minor: 4 };

impl ProtocolVersion {
    /// Whether a side speaking `self` can talk to one speaking `other`: their major
    /// versions are equal. Minor versions only say which additions each side knows.
    #[must_use]
    pub fn is_compatible_with(self, other: Self) -> bool {
        self.major == other.major
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_with_the_same_major_are_compatible() {
        let newer = ProtocolVersion { major: 1, minor: 7 };
        assert!(PROTOCOL_VERSION.is_compatible_with(newer));
        assert!(newer.is_compatible_with(PROTOCOL_VERSION));
    }

    #[test]
    fn versions_with_different_majors_are_not() {
        let next = ProtocolVersion { major: 2, minor: 0 };
        assert!(!PROTOCOL_VERSION.is_compatible_with(next));
    }
}
