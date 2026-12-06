// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

// sqlx::migrate!() embeds migration files at compile time; without this, editing a migration
// doesn't trigger a rebuild and the binary keeps applying the stale version.
fn main() {
    println!("cargo:rerun-if-changed=../../migrations");
}
