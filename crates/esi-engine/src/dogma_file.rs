// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Fetches the fit simulator's data file (docs/design/fit-simulator.md).
//!
//! EVEShip.fit's dogma engine reads `sde.dat`, CCP's SDE with EVEShip.fit's patches applied,
//! published in the npm package `@eveshipfit/sde`. This picks the newest version whose major
//! version the engine reads, checks the tarball against the registry's `sha512` integrity value,
//! takes `package/dist/sde.dat` out of it, loads it in the engine, and only then stores it in
//! `sde_dogma_file`. Any failure leaves the stored file as it was.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256, Sha512};
use sqlx::PgPool;
use std::collections::HashMap;
use std::io::Read;
use thiserror::Error;

pub const REGISTRY_URL: &str = "https://registry.npmjs.org/@eveshipfit/sde";
/// The major version of `@eveshipfit/sde` that the pinned engine crate reads.
pub const SUPPORTED_MAJOR: u64 = 14;
/// Where the data file sits inside the package tarball.
const FILE_IN_TARBALL: &str = "package/dist/sde.dat";
/// Refuse anything larger, packed or unpacked. Today the tarball is ~10 MB and the file ~10 MB.
const MAX_BYTES: u64 = 200 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum DogmaFileError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("no @eveshipfit/sde release with major version {0}")]
    NoRelease(u64),
    #[error("the tarball's sha512 does not match the registry's integrity value")]
    Integrity,
    #[error("the registry gave no sha512 integrity value")]
    NoIntegrity,
    #[error("the download is larger than {MAX_BYTES} bytes")]
    TooLarge,
    #[error("{FILE_IN_TARBALL} is not in the tarball")]
    NotInTarball,
    #[error("reading the tarball: {0}")]
    Tarball(#[from] std::io::Error),
    #[error("the engine refused the file: {0}")]
    Refused(String),
}

#[derive(Debug, Deserialize)]
struct Packument {
    versions: HashMap<String, PackageVersion>,
}

#[derive(Debug, Deserialize)]
struct PackageVersion {
    dist: Dist,
}

#[derive(Debug, Deserialize)]
struct Dist {
    tarball: String,
    integrity: Option<String>,
}

/// `MAJOR.MINOR.PATCH` as numbers; pre-releases and anything else are `None`. Pure.
fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    parts.next().is_none().then_some((major, minor, patch))
}

/// The newest release with the given major version. Pure.
fn pick_version<'a>(versions: impl Iterator<Item = &'a str>, major: u64) -> Option<&'a str> {
    versions
        .filter_map(|v| parse_version(v).map(|p| (p, v)))
        .filter(|((m, _, _), _)| *m == major)
        .max_by_key(|(p, _)| *p)
        .map(|(_, v)| v)
}

/// Checks `bytes` against an npm `sha512-<base64>` integrity value. Pure.
fn integrity_matches(integrity: &str, bytes: &[u8]) -> Result<(), DogmaFileError> {
    let expected = integrity
        .split_whitespace()
        .find_map(|i| i.strip_prefix("sha512-"))
        .and_then(|b64| STANDARD.decode(b64).ok())
        .ok_or(DogmaFileError::NoIntegrity)?;
    if Sha512::digest(bytes).as_slice() == expected.as_slice() {
        Ok(())
    } else {
        Err(DogmaFileError::Integrity)
    }
}

/// Takes `package/dist/sde.dat` out of a `.tgz`. Pure.
fn extract_file(tgz: &[u8]) -> Result<Vec<u8>, DogmaFileError> {
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(tgz));
    for entry in archive.entries()? {
        let entry = entry?;
        if entry.path()?.to_str() != Some(FILE_IN_TARBALL) {
            continue;
        }
        if entry.header().size()? > MAX_BYTES {
            return Err(DogmaFileError::TooLarge);
        }
        let mut out = Vec::new();
        entry.take(MAX_BYTES + 1).read_to_end(&mut out)?;
        if out.len() as u64 > MAX_BYTES {
            return Err(DogmaFileError::TooLarge);
        }
        return Ok(out);
    }
    Err(DogmaFileError::NotInTarball)
}

pub struct DogmaFileUpdater {
    http: Client,
    db: PgPool,
}

impl DogmaFileUpdater {
    pub fn new(http: Client, db: PgPool) -> Self {
        Self { http, db }
    }

    /// Fetches and stores a newer `sde.dat` when one is published. True when it stored one.
    pub async fn sync_if_outdated(&self) -> Result<bool, DogmaFileError> {
        let packument: Packument = self
            .http
            .get(REGISTRY_URL)
            // The abbreviated document: versions and their dist, nothing else.
            .header("Accept", "application/vnd.npm.install-v1+json")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let version = pick_version(
            packument.versions.keys().map(String::as_str),
            SUPPORTED_MAJOR,
        )
        .ok_or(DogmaFileError::NoRelease(SUPPORTED_MAJOR))?
        .to_string();

        let stored: Option<String> =
            sqlx::query_scalar("SELECT version FROM sde_dogma_file WHERE id = 1")
                .fetch_optional(&self.db)
                .await?;
        if stored.as_deref() == Some(version.as_str()) {
            tracing::info!(%version, "Fit simulator data is up to date");
            return Ok(false);
        }

        let dist = &packument.versions[&version].dist;
        let integrity = dist
            .integrity
            .as_deref()
            .ok_or(DogmaFileError::NoIntegrity)?;
        let res = self
            .http
            .get(&dist.tarball)
            .send()
            .await?
            .error_for_status()?;
        if res.content_length().is_some_and(|l| l > MAX_BYTES) {
            return Err(DogmaFileError::TooLarge);
        }
        let tgz = res.bytes().await?;
        if tgz.len() as u64 > MAX_BYTES {
            return Err(DogmaFileError::TooLarge);
        }
        integrity_matches(integrity, &tgz)?;

        let file = tokio::task::spawn_blocking(move || -> Result<Vec<u8>, DogmaFileError> {
            let file = extract_file(&tgz)?;
            // Only store a file the engine loads.
            esf_data::Sde::new(file.clone()).map_err(|e| DogmaFileError::Refused(e.to_string()))?;
            Ok(file)
        })
        .await
        .map_err(|e| DogmaFileError::Refused(e.to_string()))??;
        let sha256 = hex::encode(Sha256::digest(&file));

        sqlx::query(
            "INSERT INTO sde_dogma_file (id, version, sha256, data, fetched_at)
             VALUES (1, $1, $2, $3, NOW())
             ON CONFLICT (id) DO UPDATE SET
                 version = EXCLUDED.version, sha256 = EXCLUDED.sha256,
                 data = EXCLUDED.data, fetched_at = NOW()",
        )
        .bind(&version)
        .bind(&sha256)
        .bind(&file)
        .execute(&self.db)
        .await?;
        tracing::info!(old = ?stored, new = %version, bytes = file.len(), "Fit simulator data stored");
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_release_of_the_major() {
        let versions = [
            "13.9999999.0",
            "14.3662168.3",
            "14.3798390.0",
            "14.3798390.1-beta",
            "14.400000.9",
            "15.1.0",
            "junk",
        ];
        assert_eq!(
            pick_version(versions.iter().copied(), 14),
            Some("14.3798390.0")
        );
        assert_eq!(pick_version(versions.iter().copied(), 12), None);
        assert_eq!(parse_version("14.1.2"), Some((14, 1, 2)));
        assert_eq!(parse_version("14.1"), None);
        assert_eq!(parse_version("14.1.2.3"), None);
    }

    #[test]
    fn integrity_is_checked() {
        let bytes = b"hello";
        let good = format!("sha512-{}", STANDARD.encode(Sha512::digest(bytes)));
        assert!(integrity_matches(&good, bytes).is_ok());
        assert!(matches!(
            integrity_matches(&good, b"other"),
            Err(DogmaFileError::Integrity)
        ));
        assert!(matches!(
            integrity_matches("sha1-abc", bytes),
            Err(DogmaFileError::NoIntegrity)
        ));
    }

    fn tgz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (path, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, path, *data).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        std::io::Write::write_all(&mut gz, &tar).unwrap();
        gz.finish().unwrap()
    }

    #[test]
    fn takes_the_data_file_out_of_the_tarball() {
        let packed = tgz(&[
            ("package/README.md", b"readme"),
            ("package/dist/sde.dat", b"dogma"),
        ]);
        assert_eq!(extract_file(&packed).unwrap(), b"dogma");
        let without = tgz(&[("package/README.md", b"readme")]);
        assert!(matches!(
            extract_file(&without),
            Err(DogmaFileError::NotInTarball)
        ));
    }
}
