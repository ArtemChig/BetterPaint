//! On macOS, BetterPaint is installed by dragging it from the .dmg into Applications.

/// A build straight out of `cargo` (never offer updates to those).
pub fn is_dev_build() -> bool {
    std::env::current_exe().map(|p| p.to_string_lossy().contains("/target/")).unwrap_or(false)
}

/// Nothing to register on macOS.
pub fn sync_registration() {}
