// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The Sovrel add-on author kit (`docs/design/addons.md`, wiki "Writing add-ons").
//!
//! - [`package`]: the package format, which Sovrel uses to read packages too.
//! - [`WIT`]: the interface an add-on is built against.
//! - [`cli`]: the `sovrel-addon` command (`new`, `build`, `pack`, `keygen`, `dev`, `wit`).

pub mod cli;
mod dev;
pub mod package;
mod templates;

/// `sovrel-addon.wit`, the interface between Sovrel and an add-on.
pub const WIT: &str = include_str!("../wit/sovrel-addon.wit");

/// The WIT package version, such as `0.1.2`.
pub fn wit_version() -> &'static str {
    WIT.lines()
        .find_map(|l| l.strip_prefix("package sovrel:addon@"))
        .and_then(|v| v.strip_suffix(';'))
        .unwrap_or("unknown")
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_wit_version_is_read() {
        assert!(super::wit_version().starts_with("0."));
    }
}
