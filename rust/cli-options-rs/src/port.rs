//! The Rust port of `src/cli-options.js`.
//!
//! `readPackageVersion` reads the repository's `package.json` from the filesystem, which the
//! gate's `runtime` rule keeps out of a port; it stays faithful here (it diffs exactly) but the
//! function is expected to remain in the original. `parseCliArgs` reads `process.env` and is not
//! ported at all.

#![forbid(unsafe_code)]

/// Port of `readPackageVersion` (`src/cli-options.js:46`).
pub fn read_package_version() -> Result<serde_json::Value, String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("package.json");
    let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let package: serde_json::Value =
        serde_json::from_str(&text).map_err(|error| error.to_string())?;
    Ok(package
        .get("version")
        .cloned()
        .unwrap_or(serde_json::Value::Null))
}
