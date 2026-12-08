//! Compiling the app's Metal shaders ahead of time into one library.
//!
//! SwiftPM doesn't compile Metal, and compiling shaders at runtime would cost every
//! launch. So every `.metal` file in [`SOURCE_DIR`] is compiled with Xcode's Metal
//! toolchain into `default.metallib`, which the bundle carries in `Contents/Resources`
//! and the Swift tests load from the path in [`LIBRARY_ENV`].

use std::fs;
use std::path::{Path, PathBuf};

use crate::process::Invocation;
use crate::toolchain::Toolchain;
use crate::{Error, create_dir_all, output};

/// The directory of shader sources, relative to the workspace root.
const SOURCE_DIR: &str = "app/Sources/TerminalRendering/Shaders";

/// The library's file name. `default` is the name Metal looks for in a bundle's resources.
pub(crate) const LIBRARY_NAME: &str = "default.metallib";

/// The environment variable that tells the Swift tests where the compiled library is.
pub(crate) const LIBRARY_ENV: &str = "SHOJI_SHADER_LIBRARY";

/// Compiles every shader source into `target/shaders/default.metallib` and returns its path.
///
/// # Errors
///
/// Returns an error if there are no sources, or if the Metal compiler reports any error
/// or warning.
pub(crate) fn compile(toolchain: &Toolchain, root: &Path) -> Result<PathBuf, Error> {
    output::step("Compiling shaders");
    let sources = sources(&root.join(SOURCE_DIR))?;
    let out_dir = root.join("target/shaders");
    create_dir_all(&out_dir)?;
    let library = out_dir.join(LIBRARY_NAME);
    compiler_arguments(toolchain.xcrun("metal"), &sources, &library).run()?;
    Ok(library)
}

/// Adds the compiler arguments that turn `sources` into the library `out` to `metal`, an
/// invocation of Xcode's `metal` compiler driver.
fn compiler_arguments(metal: Invocation, sources: &[PathBuf], out: &Path) -> Invocation {
    metal
        .args(["-std=metal4.0", "-Wall", "-Werror"])
        .arg(format!(
            "-mmacosx-version-min={}",
            env!("MACOSX_DEPLOYMENT_TARGET")
        ))
        .arg("-o")
        .arg(out)
        .args(sources)
}

/// The `.metal` files directly in `dir`, sorted so the build is reproducible.
fn sources(dir: &Path) -> Result<Vec<PathBuf>, Error> {
    let io_error = |source| Error::Io {
        action: "listing shader sources in",
        path: dir.to_path_buf(),
        source,
    };
    let mut sources = Vec::new();
    for entry in fs::read_dir(dir).map_err(io_error)? {
        let path = entry.map_err(io_error)?.path();
        if path
            .extension()
            .is_some_and(|extension| extension == "metal")
        {
            sources.push(path);
        }
    }
    if sources.is_empty() {
        return Err(Error::Io {
            action: "finding shader sources in",
            path: dir.to_path_buf(),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "no .metal files"),
        });
    }
    sources.sort();
    Ok(sources)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh, empty directory for one test.
    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .into()
    }

    #[test]
    fn sources_are_the_metal_files_in_order() {
        let dir = scratch_dir("shader-sources");
        for name in ["b.metal", "a.metal", "notes.md"] {
            fs::write(dir.join(name), "").unwrap();
        }

        let found = sources(&dir).unwrap();

        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, [dir.join("a.metal"), dir.join("b.metal")]);
    }

    #[test]
    fn no_sources_is_an_error() {
        let dir = scratch_dir("shader-sources-empty");

        let outcome = sources(&dir);

        fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(outcome, Err(Error::Io { .. })));
    }

    #[test]
    fn the_app_shaders_compile_without_warnings() {
        let dir = scratch_dir("shader-library");
        let library = dir.join(LIBRARY_NAME);
        let sources = sources(&workspace_root().join(SOURCE_DIR)).unwrap();

        let outcome = compiler_arguments(Invocation::new("xcrun").arg("metal"), &sources, &library)
            .read()
            .map(|_| fs::metadata(&library).map(|metadata| metadata.len()));

        fs::remove_dir_all(&dir).unwrap();
        assert!(outcome.unwrap().unwrap() > 0);
    }
}
