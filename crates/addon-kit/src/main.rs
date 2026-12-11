// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! `sovrel-addon`: makes, builds, packs, signs and test-installs Sovrel add-ons.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(sovrel_addon::cli::run(&args));
}
