//! Gives `firecraft.exe` its icon and version information on Windows (PRD-043, REL-010): writes
//! them as a compiled resource file into `OUT_DIR` and hands it to the linker, which takes a
//! `.res` file as an input. Nothing runs but this script: no resource compiler, no other tool.
//! See `build/resources.rs` for the format. Other targets get nothing from here; on macOS the
//! icon comes from the app bundle.

use std::io::{self, Write};
use std::path::PathBuf;

#[path = "build/resources.rs"]
mod resources;

/// The icon file `cargo xtask icon --write` renders.
const ICON: &str = "assets/icon/firecraft.ico";

fn main() -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "cargo::rerun-if-changed=build.rs")?;
    writeln!(out, "cargo::rerun-if-changed=build/resources.rs")?;
    writeln!(out, "cargo::rerun-if-changed={ICON}")?;
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    // The MSVC linker reads a `.res` file; the GNU one would need it converted first, and FireCraft
    // ships MSVC builds only.
    if target_os != "windows" || target_env != "msvc" {
        return Ok(());
    }
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let ico = std::fs::read(manifest_dir.join(ICON))?;
    let product = resources::Product {
        name: "FireCraft",
        file_name: "firecraft.exe",
        copyright: "Copyright the FireCraft contributors. MIT OR Apache-2.0.",
    };
    let res = resources::resources(&ico, &version, &product).map_err(io::Error::other)?;
    let path = out_dir.join("firecraft.res");
    std::fs::write(&path, res)?;
    writeln!(out, "cargo::rustc-link-arg-bins={}", path.display())?;
    Ok(())
}
