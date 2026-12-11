// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The add-on package (`docs/design/addons.md`): a zip holding `addon.toml`, `addon.wasm`,
//! optional `ui/` files and an Ed25519 `signature`.
//!
//! The signature covers every other file. The signed message is
//! `sovrel-addon-v1\n` followed by one line per file, sorted by name:
//! `<sha256 hex>  <name>\n`. The `signature` file is TOML with the base64 public `key` and
//! `sig`. Sovrel trusts a key on first install; an update signed by another key needs the
//! admin to accept it.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

/// A package file, at most.
pub const MAX_PACKAGE: usize = 20 * 1024 * 1024;
/// All files unpacked, at most (a zip can compress far better than real files do).
const MAX_UNPACKED: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 1000;
const SIGNED_PREFIX: &str = "sovrel-addon-v1\n";

pub const MANIFEST: &str = "addon.toml";
pub const WASM: &str = "addon.wasm";
pub const SIGNATURE: &str = "signature";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub slug: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    /// Sovrel versions it was built for, as a semver range (`">=0.4, <0.6"`).
    #[serde(default)]
    pub sovrel_version: Option<String>,
    #[serde(default)]
    pub pages: Vec<Page>,
    /// Code → description. Each becomes `addon.<slug>.<code>` in Access Control.
    #[serde(default)]
    pub permissions: BTreeMap<String, String>,
    #[serde(default)]
    pub jobs: Vec<Job>,
    #[serde(default)]
    pub storage: Storage,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub sovrel: Reads,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub section: Option<String>,
    #[serde(default)]
    pub permission: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Job {
    pub name: String,
    pub every: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    pub quota_mb: u32,
}

impl Default for Storage {
    fn default() -> Self {
        Storage { quota_mb: 10 }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Network {
    #[serde(default)]
    pub hosts: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Reads {
    #[serde(default)]
    pub members: bool,
    #[serde(default)]
    pub esi_categories: Vec<String>,
    #[serde(default)]
    pub discord: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Signed {
    Unsigned,
    Valid(VerifyingKey),
    Invalid(String),
}

#[derive(Debug)]
pub struct Package {
    pub manifest: Manifest,
    pub wasm: Vec<u8>,
    /// `ui/` files by path, for pages (served from slice 2).
    pub ui: BTreeMap<String, Vec<u8>>,
    pub signed: Signed,
    /// sha256 of `addon.wasm`: the compiled-module cache key.
    pub wasm_sha256: [u8; 32],
}

pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The fingerprint shown for a signing key: sha256 of the key, first 16 bytes, in pairs.
pub fn fingerprint(key: &[u8]) -> String {
    sha256(key)[..16]
        .chunks(2)
        .map(hex::encode)
        .collect::<Vec<_>>()
        .join(":")
}

fn signed_message(files: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut msg = String::from(SIGNED_PREFIX);
    for (name, bytes) in files {
        if name != SIGNATURE {
            msg.push_str(&hex::encode(sha256(bytes)));
            msg.push_str("  ");
            msg.push_str(name);
            msg.push('\n');
        }
    }
    msg.into_bytes()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SignatureFile {
    key: String,
    sig: String,
}

fn check_signature(files: &BTreeMap<String, Vec<u8>>) -> Signed {
    let Some(raw) = files.get(SIGNATURE) else {
        return Signed::Unsigned;
    };
    let parsed: Result<SignatureFile, _> = std::str::from_utf8(raw)
        .map_err(|_| "not text".to_string())
        .and_then(|t| toml::from_str(t).map_err(|e| e.to_string()));
    let file = match parsed {
        Ok(f) => f,
        Err(e) => return Signed::Invalid(format!("The signature file can't be read: {e}")),
    };
    let key = STANDARD
        .decode(file.key.trim())
        .ok()
        .and_then(|k| <[u8; 32]>::try_from(k).ok())
        .and_then(|k| VerifyingKey::from_bytes(&k).ok());
    let Some(key) = key else {
        return Signed::Invalid("The signing key isn't a valid Ed25519 key".into());
    };
    let sig = STANDARD
        .decode(file.sig.trim())
        .ok()
        .and_then(|s| <[u8; 64]>::try_from(s).ok())
        .map(|s| Signature::from_bytes(&s));
    let Some(sig) = sig else {
        return Signed::Invalid("The signature isn't a valid Ed25519 signature".into());
    };
    match key.verify_strict(&signed_message(files), &sig) {
        Ok(()) => Signed::Valid(key),
        Err(_) => Signed::Invalid(
            "The signature doesn't match the files: the package was changed after it was signed"
                .into(),
        ),
    }
}

/// Unpacks every file, refusing anything that could escape or blow up.
fn unzip(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    if bytes.len() > MAX_PACKAGE {
        return Err("The package is larger than 20 MB".into());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| "This isn't an add-on package (not a zip file)".to_string())?;
    if zip.len() > MAX_FILES {
        return Err(format!("The package has more than {MAX_FILES} files"));
    }
    let mut files = BTreeMap::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|_| "The package is damaged".to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|_| "The package has a file name that isn't UTF-8".to_string())?
            .to_string();
        let safe = entry.enclosed_name().is_some()
            && !name.starts_with('/')
            && !name.contains('\\')
            && !name
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == "..");
        if !safe {
            return Err(format!(
                "The package has a file with an unsafe name: {name}"
            ));
        }
        if entry.is_symlink() {
            return Err(format!("The package has a link: {name}"));
        }
        let mut buf = Vec::new();
        (&mut entry)
            .take(MAX_UNPACKED - total + 1)
            .read_to_end(&mut buf)
            .map_err(|_| format!("Couldn't unpack {name}"))?;
        total += buf.len() as u64;
        if total > MAX_UNPACKED {
            return Err("The package unpacks to more than 64 MB".into());
        }
        if files.insert(name.clone(), buf).is_some() {
            return Err(format!("The package has {name} twice"));
        }
    }
    Ok(files)
}

/// Reads a package. Errors are messages for the admin.
pub fn read(bytes: &[u8]) -> Result<Package, String> {
    let mut files = unzip(bytes)?;
    if let Some(other) = files
        .keys()
        .find(|n| ![MANIFEST, WASM, SIGNATURE].contains(&n.as_str()) && !n.starts_with("ui/"))
    {
        return Err(format!(
            "The package has a file Sovrel doesn't know: {other}. Only addon.toml, addon.wasm, \
             signature and files under ui/ belong in it"
        ));
    }
    let signed = check_signature(&files);
    let manifest = files.get(MANIFEST).ok_or("The package has no addon.toml")?;
    let manifest: Manifest = std::str::from_utf8(manifest)
        .map_err(|_| "addon.toml isn't UTF-8 text".to_string())
        .and_then(|t| toml::from_str(t).map_err(|e| format!("addon.toml isn't valid: {e}")))?;
    validate(&manifest)?;
    let wasm = files.remove(WASM).ok_or("The package has no addon.wasm")?;
    let ui = files
        .into_iter()
        .filter_map(|(n, b)| n.strip_prefix("ui/").map(|p| (p.to_string(), b)))
        .collect();
    Ok(Package {
        manifest,
        wasm_sha256: sha256(&wasm),
        wasm,
        ui,
        signed,
    })
}

fn is_slug(s: &str, max: usize) -> bool {
    let b = s.as_bytes();
    (2..=max).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && !s.ends_with('-')
}

fn is_code(s: &str) -> bool {
    let b = s.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

fn is_hostname(h: &str) -> bool {
    h.len() <= 253
        && h.contains('.')
        && h.parse::<std::net::IpAddr>().is_err()
        && h.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        })
}

/// A job's interval in seconds: `30m`, `2h`, `1d`. One minute at the shortest.
pub fn interval_secs(every: &str) -> Option<u64> {
    let (n, unit) = every.split_at(every.len().checked_sub(1)?);
    let n: u64 = n.parse().ok()?;
    let secs = n.checked_mul(match unit {
        "m" => 60,
        "h" => 3600,
        "d" => 86_400,
        _ => return None,
    })?;
    (60..=30 * 86_400).contains(&secs).then_some(secs)
}

fn text(field: &str, value: &str, max: usize) -> Result<(), String> {
    if value.trim().is_empty() || value.chars().count() > max || value.chars().any(char::is_control)
    {
        return Err(format!(
            "addon.toml: {field} must be 1 to {max} characters of plain text"
        ));
    }
    Ok(())
}

pub fn validate(m: &Manifest) -> Result<(), String> {
    if !is_slug(&m.slug, 40) {
        return Err(
            "addon.toml: slug must be 2 to 40 lowercase letters, digits and dashes, starting \
             with a letter"
                .into(),
        );
    }
    text("name", &m.name, 80)?;
    semver::Version::parse(&m.version)
        .map_err(|_| "addon.toml: version must be a version number like 1.2.0".to_string())?;
    if let Some(d) = &m.description {
        text("description", d, 500)?;
    }
    if let Some(a) = &m.author {
        text("author", a, 80)?;
    }
    if let Some(h) = &m.homepage {
        let ok = url::Url::parse(h).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some());
        if !ok || h.len() > 300 {
            return Err("addon.toml: homepage must be an https:// address".into());
        }
    }
    if let Some(r) = &m.sovrel_version {
        semver::VersionReq::parse(r).map_err(|_| {
            "addon.toml: sovrel_version must be a version range like \">=0.4, <0.6\"".to_string()
        })?;
    }
    if m.permissions.len() > 50 {
        return Err("addon.toml: at most 50 permissions".into());
    }
    for (code, desc) in &m.permissions {
        if !is_code(code) {
            return Err(format!(
                "addon.toml: permission '{code}' must be lowercase letters, digits and \
                 underscores"
            ));
        }
        text(&format!("permissions.{code}"), desc, 200)?;
    }
    if m.pages.len() > 20 {
        return Err("addon.toml: at most 20 pages".into());
    }
    for p in &m.pages {
        let path_ok = !p.path.is_empty()
            && p.path.len() <= 100
            && p.path.split('/').all(|s| is_slug(s, 40) || is_code(s));
        if !path_ok {
            return Err(format!(
                "addon.toml: page path '{}' must be lowercase words separated by /",
                p.path
            ));
        }
        text("pages.title", &p.title, 60)?;
        if let Some(s) = &p.section {
            text("pages.section", s, 40)?;
        }
        if let Some(perm) = &p.permission
            && !m.permissions.contains_key(perm)
        {
            return Err(format!(
                "addon.toml: page '{}' needs permission '{perm}', which isn't in [permissions]",
                p.path
            ));
        }
    }
    if m.jobs.len() > 10 {
        return Err("addon.toml: at most 10 jobs".into());
    }
    for j in &m.jobs {
        if !is_code(&j.name) {
            return Err(format!(
                "addon.toml: job name '{}' must be lowercase letters, digits and underscores",
                j.name
            ));
        }
        if interval_secs(&j.every).is_none() {
            return Err(format!(
                "addon.toml: job '{}' runs every '{}'; use minutes, hours or days like 5m, 2h \
                 or 1d (one minute at the shortest, 30 days at the longest)",
                j.name, j.every
            ));
        }
    }
    if !(1..=1024).contains(&m.storage.quota_mb) {
        return Err("addon.toml: storage.quota_mb must be 1 to 1024".into());
    }
    if m.network.hosts.len() > 20 {
        return Err("addon.toml: at most 20 network hosts".into());
    }
    if let Some(h) = m.network.hosts.iter().find(|h| !is_hostname(h)) {
        return Err(format!(
            "addon.toml: network host '{h}' must be a lowercase host name like zkillboard.com \
             (no addresses, ports or wildcards)"
        ));
    }
    if let Some(c) = m
        .sovrel
        .esi_categories
        .iter()
        .find(|c| crate::scopes::category(c).is_none())
    {
        return Err(format!("addon.toml: unknown ESI category '{c}'"));
    }
    Ok(())
}

/// One thing the add-on asks for, in plain words.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Capability {
    pub text: String,
    /// False for what this Sovrel version doesn't run yet; approved now, active when it does.
    pub active: bool,
}

pub fn capabilities(m: &Manifest) -> Vec<Capability> {
    let mut out = vec![
        Capability {
            text: format!(
                "Answers requests at /api/v1/addons/{}/ from signed-in pilots",
                m.slug
            ),
            active: true,
        },
        Capability {
            text: format!("Stores up to {} MB of its own data", m.storage.quota_mb),
            active: true,
        },
    ];
    for (code, desc) in &m.permissions {
        out.push(Capability {
            text: format!("Adds the permission addon.{}.{code}: {desc}", m.slug),
            active: true,
        });
    }
    for p in &m.pages {
        out.push(Capability {
            text: format!("Adds a page: {}", p.title),
            active: true,
        });
    }
    for j in &m.jobs {
        out.push(Capability {
            text: format!("Runs '{}' every {}", j.name, every_words(&j.every)),
            active: true,
        });
    }
    if !m.network.hosts.is_empty() {
        out.push(Capability {
            text: format!("Talks to {}", m.network.hosts.join(", ")),
            active: true,
        });
    }
    if m.sovrel.members {
        out.push(Capability {
            text: "Reads every member's main, corporation, alliance, State and groups".into(),
            active: false,
        });
    }
    for c in &m.sovrel.esi_categories {
        let label = crate::scopes::category(c).map_or(c.as_str(), |c| c.label);
        out.push(Capability {
            text: format!("Borrows {label} access for pilots who agree"),
            active: false,
        });
    }
    if m.sovrel.discord {
        out.push(Capability {
            text: "Posts to Discord channels an admin picks".into(),
            active: false,
        });
    }
    out
}

/// `5m` as "5 minutes", `1h` as "hour".
fn every_words(every: &str) -> String {
    let Some((n, unit)) = every.split_at_checked(every.len().saturating_sub(1)) else {
        return every.to_string();
    };
    let unit = match unit {
        "m" => "minute",
        "h" => "hour",
        "d" => "day",
        _ => return every.to_string(),
    };
    match n {
        "1" => unit.to_string(),
        _ => format!("{n} {unit}s"),
    }
}

/// Builds a package from a folder holding `addon.toml`, `addon.wasm` and optionally `ui/`.
/// Signs it when a key is given. For the `core-api addon pack` command.
pub fn pack(dir: &std::path::Path, key: Option<&SigningKey>) -> Result<Vec<u8>, String> {
    let mut files = BTreeMap::new();
    for name in [MANIFEST, WASM] {
        let bytes =
            std::fs::read(dir.join(name)).map_err(|e| format!("Couldn't read {name}: {e}"))?;
        files.insert(name.to_string(), bytes);
    }
    let ui = dir.join("ui");
    if ui.is_dir() {
        let mut stack = vec![ui.clone()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).map_err(|e| e.to_string())? {
                let path = entry.map_err(|e| e.to_string())?.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let rel = path
                        .strip_prefix(dir)
                        .map_err(|e| e.to_string())?
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/");
                    files.insert(rel, std::fs::read(&path).map_err(|e| e.to_string())?);
                }
            }
        }
    }
    if let Some(key) = key {
        let sig = key.sign(&signed_message(&files));
        let file = SignatureFile {
            key: STANDARD.encode(key.verifying_key().as_bytes()),
            sig: STANDARD.encode(sig.to_bytes()),
        };
        files.insert(
            SIGNATURE.to_string(),
            toml::to_string(&file)
                .map_err(|e| e.to_string())?
                .into_bytes(),
        );
    }
    let mut out = Cursor::new(Vec::new());
    {
        let mut zip = zip::ZipWriter::new(&mut out);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in &files {
            zip.start_file(name.as_str(), opts)
                .map_err(|e| e.to_string())?;
            zip.write_all(bytes).map_err(|e| e.to_string())?;
        }
        zip.finish().map_err(|e| e.to_string())?;
    }
    let bytes = out.into_inner();
    read(&bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOML: &str = r#"
slug = "zkill-feed"
name = "zKill feed"
version = "1.2.0"
author = "Example Corp"
homepage = "https://github.com/example/zkill-feed"
sovrel_version = ">=0.3, <0.6"

[[pages]]
path = "feed"
title = "Kill feed"
permission = "view"

[permissions]
view = "See the kill feed"

[[jobs]]
name = "poll"
every = "5m"

[storage]
quota_mb = 50

[network]
hosts = ["zkillboard.com"]

[sovrel]
members = true
esi_categories = ["killmails"]
"#;

    fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let mut zip = zip::ZipWriter::new(&mut out);
        for (n, b) in files {
            zip.start_file(*n, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b).unwrap();
        }
        zip.finish().unwrap();
        out.into_inner()
    }

    fn folder(signed: Option<&SigningKey>) -> Vec<u8> {
        let dir = std::env::temp_dir().join(format!("sovrel-addon-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("ui/js")).unwrap();
        std::fs::write(dir.join(MANIFEST), TOML).unwrap();
        std::fs::write(dir.join(WASM), b"\0asm-not-really").unwrap();
        std::fs::write(dir.join("ui/js/app.js"), b"1").unwrap();
        let bytes = pack(&dir, signed).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        bytes
    }

    #[test]
    fn a_signed_package_reads_back_and_lists_its_capabilities() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let p = read(&folder(Some(&key))).unwrap();
        assert_eq!(p.manifest.slug, "zkill-feed");
        assert_eq!(p.signed, Signed::Valid(key.verifying_key()));
        assert_eq!(p.ui.keys().collect::<Vec<_>>(), ["js/app.js"]);
        let caps = capabilities(&p.manifest);
        assert!(
            caps.iter()
                .any(|c| c.text == "Adds a page: Kill feed" && c.active)
        );
        assert!(
            caps.iter()
                .any(|c| c.text == "Talks to zkillboard.com" && c.active)
        );
        assert!(
            caps.iter()
                .any(|c| c.text == "Runs 'poll' every 5 minutes" && c.active)
        );
        assert!(caps.iter().any(|c| {
            c.text
                .starts_with("Adds the permission addon.zkill-feed.view")
        }));
    }

    #[test]
    fn unsigned_and_tampered_packages_are_told_apart() {
        assert_eq!(read(&folder(None)).unwrap().signed, Signed::Unsigned);

        let key = SigningKey::from_bytes(&[9; 32]);
        let bytes = folder(Some(&key));
        let mut files = unzip(&bytes).unwrap();
        files.insert(WASM.into(), b"\0asm-swapped".to_vec());
        let entries: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        assert!(matches!(
            read(&zip_of(&entries)).unwrap().signed,
            Signed::Invalid(_)
        ));
    }

    #[test]
    fn unsafe_and_unknown_files_are_refused() {
        let m = TOML.as_bytes();
        let w: &[u8] = b"x";
        for name in ["../evil", "ui/../../evil", "/abs", "ui//x", "notes.txt"] {
            let err = read(&zip_of(&[(MANIFEST, m), (WASM, w), (name, w)])).unwrap_err();
            assert!(
                err.contains("unsafe name") || err.contains("doesn't know"),
                "{name}: {err}"
            );
        }
        assert!(read(b"not a zip").unwrap_err().contains("not a zip"));
        assert!(
            read(&zip_of(&[(MANIFEST, m)]))
                .unwrap_err()
                .contains("no addon.wasm")
        );
    }

    #[test]
    fn manifests_are_checked() {
        let base: Manifest = toml::from_str(TOML).unwrap();
        validate(&base).unwrap();
        let bad = |f: &dyn Fn(&mut Manifest)| {
            let mut m = base.clone();
            f(&mut m);
            validate(&m).is_err()
        };
        assert!(bad(&|m| m.slug = "Bad Slug".into()));
        assert!(bad(&|m| m.version = "one".into()));
        assert!(bad(&|m| m.homepage = Some("http://x.com".into())));
        assert!(bad(&|m| m.jobs[0].every = "30s".into()));
        assert!(bad(&|m| m.network.hosts = vec!["10.0.0.1".into()]));
        assert!(bad(&|m| m.network.hosts = vec!["*.evil.com".into()]));
        assert!(bad(&|m| m.pages[0].permission = Some("nope".into())));
        assert!(bad(&|m| m.sovrel.esi_categories = vec!["everything".into()]));
        assert!(bad(&|m| m.storage.quota_mb = 0));
        assert!(
            toml::from_str::<Manifest>(&format!("{TOML}\n[extra]\nx = 1\n")).is_err(),
            "unknown sections are refused"
        );
    }

    #[test]
    fn intervals_and_fingerprints() {
        assert_eq!(interval_secs("5m"), Some(300));
        assert_eq!(interval_secs("2h"), Some(7200));
        assert_eq!(interval_secs("0m"), None);
        assert_eq!(interval_secs("m"), None);
        assert_eq!(fingerprint(&[0; 32]).split(':').count(), 8);
    }
}
