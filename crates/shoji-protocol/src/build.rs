//! The identity `cargo xtask` stamps into the daemon and the CLI when it builds them
//! (docs/workflow/build.md): the build id, which both sides send in their hellos, and the
//! channel the build belongs to.

/// This build's id, such as `0.1.0+3f2a9c1b7d04`, which `cargo xtask` stamps through
/// `SHOJI_BUILD_ID`. A plain `cargo build` has only the crate version.
pub const BUILD_ID: &str = match option_env!("SHOJI_BUILD_ID") {
    Some(id) => id,
    None => env!("CARGO_PKG_VERSION"),
};

/// The name of the channel this build belongs to, which `cargo xtask` stamps through
/// `SHOJI_CHANNEL`: the channel the daemon and CLI use unless told otherwise. A plain
/// `cargo build` is `dev`.
pub const DEFAULT_CHANNEL: &str = match option_env!("SHOJI_CHANNEL") {
    Some(channel) => channel,
    None => "dev",
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channel;

    #[test]
    fn the_default_channel_is_a_channel() {
        assert!(DEFAULT_CHANNEL.parse::<Channel>().is_ok());
    }

    #[test]
    fn the_build_id_starts_with_the_version() {
        assert!(BUILD_ID.starts_with(env!("CARGO_PKG_VERSION")));
    }
}
