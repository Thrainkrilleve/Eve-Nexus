// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The `sovrel-addon` command. `core-api addon ...` runs the same commands.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::SigningKey;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::package::{self, MANIFEST, Manifest, WASM};
use crate::templates::{self, Lang};

const USAGE: &str = "sovrel-addon: make Sovrel add-ons

  sovrel-addon new <folder> [--rust | --ts] [--name <name>]
      Starts an add-on from a template (Rust unless --ts): a page, an API route,
      a background job and storage. The folder's name becomes its slug.
  sovrel-addon build [folder]
      Builds addon.wasm: cargo for Rust, `npm run build` for TypeScript.
  sovrel-addon pack [folder] [--key <key-file>] [--out <file>] [--no-build]
      Builds, then writes <slug>-<version>.sovrel-addon, signed when a key is given
      (or SOVREL_ADDON_KEY names one).
  sovrel-addon keygen <key-file>
      Makes a signing key. Keep it secret and keep it safe: updates must be signed
      by the same key.
  sovrel-addon dev [folder] --server <url> [--key <key-file>] [--remote]
      Builds and installs the add-on on a local Sovrel each time a file changes, and
      prints its log. Your admin session comes from SOVREL_SESSION. --remote allows a
      server that isn't on this machine.
  sovrel-addon wit [folder]
      Writes wit/sovrel-addon.wit, the interface this kit knows.";

/// Positional arguments and `--flag [value]` pairs.
struct Args {
    positional: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

impl Args {
    fn parse(args: &[String], with_value: &[&str]) -> Result<Self, String> {
        let mut out = Args {
            positional: vec![],
            flags: vec![],
        };
        let mut it = args.iter();
        while let Some(a) = it.next() {
            if let Some(flag) = a.strip_prefix("--") {
                let value = if with_value.contains(&flag) {
                    Some(it.next().ok_or(format!("--{flag} needs a value"))?.clone())
                } else {
                    None
                };
                out.flags.push((flag.to_string(), value));
            } else {
                out.positional.push(a.clone());
            }
        }
        Ok(out)
    }

    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|(f, _)| f == flag)
    }

    fn value(&self, flag: &str) -> Option<&str> {
        self.flags
            .iter()
            .find(|(f, _)| f == flag)
            .and_then(|(_, v)| v.as_deref())
    }

    /// The folder argument, `.` when left out.
    fn folder(&self) -> Result<PathBuf, String> {
        match self.positional.as_slice() {
            [] => Ok(PathBuf::from(".")),
            [d] => Ok(PathBuf::from(d)),
            _ => Err(USAGE.into()),
        }
    }

    fn only(&self, allowed: &[&str]) -> Result<(), String> {
        match self
            .flags
            .iter()
            .find(|(f, _)| !allowed.contains(&f.as_str()))
        {
            Some((f, _)) => Err(format!("Unknown option --{f}\n\n{USAGE}")),
            None => Ok(()),
        }
    }
}

pub(crate) fn read_key(path: &Path) -> Result<SigningKey, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| format!("Couldn't read the key {}: {e}", path.display()))?;
    let seed = STANDARD
        .decode(text.trim())
        .ok()
        .and_then(|b| <[u8; 32]>::try_from(b).ok())
        .ok_or("That file isn't a key made by `sovrel-addon keygen`")?;
    Ok(SigningKey::from_bytes(&seed))
}

/// The key from `--key`, or the file `SOVREL_ADDON_KEY` names.
pub(crate) fn key_from(flag: Option<&str>) -> Result<Option<SigningKey>, String> {
    let env = std::env::var("SOVREL_ADDON_KEY")
        .ok()
        .filter(|v| !v.is_empty());
    flag.map(str::to_string)
        .or(env)
        .map(|p| read_key(Path::new(&p)))
        .transpose()
}

/// The folder's `addon.toml`, checked.
pub(crate) fn manifest(dir: &Path) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(dir.join(MANIFEST)).map_err(|e| {
        format!(
            "Couldn't read {}: {e}. Is this an add-on folder?",
            dir.join(MANIFEST).display()
        )
    })?;
    let m: Manifest = toml::from_str(&text).map_err(|e| format!("addon.toml: {e}"))?;
    package::validate(&m)?;
    Ok(m)
}

fn npm() -> &'static str {
    if cfg!(windows) { "npm.cmd" } else { "npm" }
}

/// Builds `addon.wasm` in the folder.
pub(crate) fn build(dir: &Path) -> Result<(), String> {
    manifest(dir)?;
    if dir.join("Cargo.toml").is_file() {
        build_rust(dir)
    } else if dir.join("package.json").is_file() {
        if !dir.join("node_modules").is_dir() {
            run_tool(
                Command::new(npm()).arg("install").current_dir(dir),
                "npm install",
            )?;
        }
        let _ = std::fs::remove_file(dir.join(WASM));
        run_tool(
            Command::new(npm()).args(["run", "build"]).current_dir(dir),
            "npm run build",
        )?;
        if !dir.join(WASM).is_file() {
            return Err("`npm run build` didn't write addon.wasm".into());
        }
        Ok(())
    } else {
        Err(
            "Neither Cargo.toml nor package.json is here: nothing to build addon.wasm with. \
             Put a built component in addon.wasm and use `pack --no-build`."
                .into(),
        )
    }
}

fn run_tool(cmd: &mut Command, what: &str) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("Couldn't run {what}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what} failed"))
    }
}

fn build_rust(dir: &Path) -> Result<(), String> {
    let out = Command::new("cargo")
        .args([
            "build",
            "--release",
            "--target",
            "wasm32-wasip2",
            "--message-format=json-render-diagnostics",
        ])
        .current_dir(dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("Couldn't run cargo: {e}"))?;
    if !out.status.success() {
        return Err("cargo build failed. If it says the target is missing, run \
                    `rustup target add wasm32-wasip2`."
            .into());
    }
    // The last .wasm cargo reports building is the add-on.
    let wasm = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["reason"] == "compiler-artifact")
        .flat_map(|v| {
            v["filenames"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|f| f.as_str().map(String::from))
        })
        .rfind(|f| f.ends_with(".wasm"))
        .ok_or("cargo built no .wasm; is the crate-type \"cdylib\"?")?;
    std::fs::copy(&wasm, dir.join(WASM)).map_err(|e| format!("Couldn't copy {wasm}: {e}"))?;
    Ok(())
}

/// Packs the folder (already built) and returns the bytes and the manifest.
pub(crate) fn pack_folder(
    dir: &Path,
    key: Option<&SigningKey>,
) -> Result<(Vec<u8>, Manifest), String> {
    let m = manifest(dir)?;
    let bytes = package::pack(dir, key)?;
    Ok((bytes, m))
}

fn signed_by(key: Option<&SigningKey>) -> String {
    match key {
        Some(k) => format!(
            "signed by {}",
            package::fingerprint(k.verifying_key().as_bytes())
        ),
        None => "unsigned".into(),
    }
}

fn slug_of(dir: &Path) -> Result<String, String> {
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Give the new add-on's folder, such as `sovrel-addon new zkill-feed`")?;
    let slug = name.to_ascii_lowercase().replace(['_', ' '], "-");
    let ok = (3..=40).contains(&slug.len())
        && slug.starts_with(|c: char| c.is_ascii_lowercase())
        && slug
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(slug)
    } else {
        Err(format!(
            "'{name}' can't be a slug: use 3 to 40 lowercase letters, digits and dashes, \
             starting with a letter"
        ))
    }
}

fn run_inner(args: &[String]) -> Result<(), String> {
    let Some((cmd, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    match cmd.as_str() {
        "new" => {
            let a = Args::parse(rest, &["name"])?;
            a.only(&["rust", "ts", "name"])?;
            let [dir] = a.positional.as_slice() else {
                return Err(USAGE.into());
            };
            let dir = PathBuf::from(dir);
            let slug = slug_of(&dir)?;
            let lang = if a.has("ts") {
                Lang::TypeScript
            } else {
                Lang::Rust
            };
            let name = a
                .value("name")
                .map(String::from)
                .unwrap_or_else(|| templates::title(&slug));
            if dir.exists()
                && std::fs::read_dir(&dir)
                    .map(|mut d| d.next().is_some())
                    .unwrap_or(true)
            {
                return Err(format!(
                    "{} isn't empty; not writing into it",
                    dir.display()
                ));
            }
            for (path, text) in templates::files(lang, &slug, &name) {
                let to = dir.join(&path);
                if let Some(parent) = to.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                std::fs::write(&to, text)
                    .map_err(|e| format!("Couldn't write {}: {e}", to.display()))?;
            }
            println!(
                "Made {name} ({slug}) in {}, from the {} template.\n\nNext:\n  cd {}\n  \
                 sovrel-addon keygen ../{slug}.key\n  sovrel-addon pack --key ../{slug}.key\n\n\
                 README.md in the folder says what each file is for.",
                dir.display(),
                lang.label(),
                dir.display()
            );
            Ok(())
        }
        "build" => {
            let a = Args::parse(rest, &[])?;
            a.only(&[])?;
            let dir = a.folder()?;
            build(&dir)?;
            println!("Built {}", dir.join(WASM).display());
            Ok(())
        }
        "pack" => {
            let a = Args::parse(rest, &["key", "out"])?;
            a.only(&["key", "out", "no-build"])?;
            let dir = a.folder()?;
            let key = key_from(a.value("key"))?;
            if !a.has("no-build") {
                build(&dir)?;
            }
            let (bytes, m) = pack_folder(&dir, key.as_ref())?;
            let out = a
                .value("out")
                .map(PathBuf::from)
                .unwrap_or_else(|| dir.join(format!("{}-{}.sovrel-addon", m.slug, m.version)));
            std::fs::write(&out, &bytes)
                .map_err(|e| format!("Couldn't write {}: {e}", out.display()))?;
            println!(
                "Wrote {} ({} bytes), {}",
                out.display(),
                bytes.len(),
                signed_by(key.as_ref())
            );
            Ok(())
        }
        "keygen" => {
            let a = Args::parse(rest, &[])?;
            a.only(&[])?;
            let [path] = a.positional.as_slice() else {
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
                "Signing key written to {}. Keep it secret: anyone with it can sign updates \
                 as you. Keep a copy: updates must be signed by it.\nFingerprint: {}",
                path.display(),
                package::fingerprint(key.verifying_key().as_bytes())
            );
            Ok(())
        }
        "dev" => {
            let a = Args::parse(rest, &["server", "key"])?;
            a.only(&["server", "key", "remote"])?;
            let dir = a.folder()?;
            let server = a
                .value("server")
                .ok_or("dev needs --server, such as --server http://localhost:8080")?;
            let key = key_from(a.value("key"))?;
            crate::dev::run(&dir, server, key.as_ref(), a.has("remote"))
        }
        "wit" => {
            let a = Args::parse(rest, &[])?;
            a.only(&[])?;
            let dir = a.folder()?;
            let to = dir.join("wit").join("sovrel-addon.wit");
            std::fs::create_dir_all(dir.join("wit")).map_err(|e| e.to_string())?;
            std::fs::write(&to, crate::WIT).map_err(|e| e.to_string())?;
            println!(
                "Wrote {} (sovrel:addon@{}). A TypeScript add-on: run `npm run types` next.",
                to.display(),
                crate::wit_version()
            );
            Ok(())
        }
        "--version" | "version" => {
            println!(
                "sovrel-addon {} (sovrel:addon@{})",
                env!("CARGO_PKG_VERSION"),
                crate::wit_version()
            );
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

/// Runs a command line (without the program name) and returns the exit code.
pub fn run(args: &[String]) -> i32 {
    match run_inner(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_come_from_the_folder() {
        assert_eq!(slug_of(Path::new("x/zkill_feed")).unwrap(), "zkill-feed");
        assert!(slug_of(Path::new("9lives")).is_err());
        assert!(slug_of(Path::new("ab")).is_err());
    }

    #[test]
    fn flags_and_values() {
        let s = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let a = Args::parse(&s(&["dir", "--key", "k", "--no-build"]), &["key"]).unwrap();
        assert_eq!(a.folder().unwrap(), PathBuf::from("dir"));
        assert_eq!(a.value("key"), Some("k"));
        assert!(a.has("no-build"));
        assert!(a.only(&["key"]).is_err());
        assert!(Args::parse(&s(&["--key"]), &["key"]).is_err());
    }
}
