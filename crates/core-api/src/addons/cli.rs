// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! `core-api addon ...`: tools for add-on authors until the `sovrel-addon` kit ships.
//!
//! - `core-api addon keygen <key-file>` makes a signing key (keep it secret) and prints its
//!   fingerprint.
//! - `core-api addon pack <folder> <out.sovrel-addon> [--key <key-file>]` builds a package from
//!   a folder holding `addon.toml`, `addon.wasm` and optionally `ui/`, signed when a key is
//!   given.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
use std::path::Path;

use super::package;

const USAGE: &str = "Usage:
  core-api addon keygen <key-file>
  core-api addon pack <folder> <out.sovrel-addon> [--key <key-file>]";

fn read_key(path: &Path) -> Result<SigningKey, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("Couldn't read the key: {e}"))?;
    let seed = STANDARD
        .decode(text.trim())
        .ok()
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .ok_or("That file isn't a key made by `core-api addon keygen`")?;
    Ok(SigningKey::from_bytes(&seed))
}

fn run_inner(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("keygen") => {
            let [_, path] = args else {
                return Err(USAGE.into());
            };
            let path = Path::new(path);
            if path.exists() {
                return Err(format!("{} exists; not overwriting it", path.display()));
            }
            let mut seed = [0u8; 32];
            rand::fill(&mut seed);
            let key = SigningKey::from_bytes(&seed);
            std::fs::write(path, STANDARD.encode(seed) + "\n")
                .map_err(|e| format!("Couldn't write the key: {e}"))?;
            println!(
                "Signing key written to {}. Keep it secret; anyone with it can sign updates \
                 as you.\nFingerprint: {}",
                path.display(),
                package::fingerprint(key.verifying_key().as_bytes())
            );
            Ok(())
        }
        Some("pack") => {
            let (dir, out, key) = match args {
                [_, dir, out] => (dir, out, None),
                [_, dir, out, flag, key] if flag == "--key" => (dir, out, Some(key)),
                _ => return Err(USAGE.into()),
            };
            let key = key.map(|k| read_key(Path::new(k))).transpose()?;
            let bytes = package::pack(Path::new(dir), key.as_ref())?;
            std::fs::write(out, &bytes).map_err(|e| format!("Couldn't write {out}: {e}"))?;
            match &key {
                Some(k) => println!(
                    "Wrote {out} ({} bytes), signed by {}",
                    bytes.len(),
                    package::fingerprint(k.verifying_key().as_bytes())
                ),
                None => println!("Wrote {out} ({} bytes), unsigned", bytes.len()),
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// Exit code for `main`.
pub fn run(args: &[String]) -> i32 {
    match run_inner(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
