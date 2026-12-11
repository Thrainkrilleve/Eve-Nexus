// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! `sovrel-addon dev`: builds and installs the add-on on a Sovrel each time a file changes,
//! through the same admin API as the Add-ons page, and prints its new log lines.
//!
//! It installs without the review screen, so it only talks to a server on this machine
//! unless `--remote` is given. The admin session comes from `SOVREL_SESSION`.

use ed25519_dalek::SigningKey;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::cli;
use crate::package::{MANIFEST, WASM};

fn is_local(server: &str) -> bool {
    let Some(rest) = server
        .strip_prefix("http://")
        .or_else(|| server.strip_prefix("https://"))
    else {
        return false;
    };
    let host = rest.split(['/', ':']).next().unwrap_or("");
    let host = if rest.starts_with('[') {
        rest.split(']').next().map(|h| &h[1..]).unwrap_or("")
    } else {
        host
    };
    matches!(host, "localhost" | "127.0.0.1" | "::1") || host.ends_with(".localhost")
}

/// Every source file's path, size and time, to notice a save. Skips build output.
fn snapshot(dir: &Path) -> Vec<(String, u64, SystemTime)> {
    const SKIP: &[&str] = &["target", "node_modules", ".git", "src/types"];
    let mut out = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path
                .strip_prefix(dir)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_default();
            if SKIP.contains(&rel.as_str())
                || rel == WASM
                || rel.ends_with(".sovrel-addon")
                || rel.ends_with(".key")
            {
                continue;
            }
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(meta) = entry.metadata() {
                let at = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                out.push((rel, meta.len(), at));
            }
        }
    }
    out.sort();
    out
}

struct Dev<'a> {
    http: Client,
    server: String,
    cookie: String,
    dir: &'a Path,
    key: Option<&'a SigningKey>,
    /// The newest log line printed, by time.
    seen: Option<String>,
}

impl Dev<'_> {
    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{path}", self.server)
    }

    /// Turns a Sovrel answer into its JSON, or a readable error.
    fn answer(res: reqwest::Result<reqwest::blocking::Response>) -> Result<Value, String> {
        let res = res.map_err(|e| format!("Couldn't reach Sovrel: {e}"))?;
        let status = res.status();
        let text = res.text().unwrap_or_default();
        if status.is_success() {
            return Ok(serde_json::from_str(&text).unwrap_or(Value::Null));
        }
        Err(if text.starts_with("step_up_required") {
            "Sovrel wants you to confirm it's you before installing. Confirm with your \
             passkey in the browser (Admin → Add-ons), then save a file to try again."
                .into()
        } else if status == reqwest::StatusCode::UNAUTHORIZED {
            "Sovrel didn't accept SOVREL_SESSION; sign in again and copy the new cookie.".into()
        } else {
            format!("Sovrel answered {status}: {text}")
        })
    }

    fn install(&self) -> Result<String, String> {
        cli::build(self.dir)?;
        let (bytes, m) = cli::pack_folder(self.dir, self.key)?;
        let review = Self::answer(
            self.http
                .post(self.url("/admin/addons/inspect"))
                .header("cookie", &self.cookie)
                .header("origin", &self.server)
                .header("content-type", "application/octet-stream")
                .body(bytes)
                .send(),
        )?;
        let blocking: Vec<&str> = review["problems"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["blocking"] == true)
            .filter_map(|p| p["text"].as_str())
            .collect();
        if !blocking.is_empty() {
            return Err(format!(
                "Sovrel won't install it:\n  {}",
                blocking.join("\n  ")
            ));
        }
        if review["key"] == "changed" {
            return Err(
                "It's signed by a different key than the installed copy. Use that \
                        key, or uninstall the add-on on Admin → Add-ons first."
                    .into(),
            );
        }
        for added in review["added"].as_array().into_iter().flatten() {
            println!("  new: {}", added.as_str().unwrap_or_default());
        }
        Self::answer(
            self.http
                .post(self.url("/admin/addons/install"))
                .header("cookie", &self.cookie)
                .header("origin", &self.server)
                .json(&json!({
                    "upload_id": review["upload_id"],
                    "trust_unsigned": true,
                    "accept_new_key": false,
                }))
                .send(),
        )?;
        Ok(format!("{} {}", m.slug, m.version))
    }

    /// Prints log lines newer than the last ones printed. The first call only notes where
    /// the log stands.
    fn logs(&mut self, slug: &str) {
        let Ok(lines) = Self::answer(
            self.http
                .get(self.url(&format!("/admin/addons/{slug}/logs")))
                .header("cookie", &self.cookie)
                .send(),
        ) else {
            return;
        };
        // Newest first.
        let lines: Vec<&Value> = lines.as_array().into_iter().flatten().collect();
        let newest = lines
            .first()
            .and_then(|l| l["at"].as_str())
            .map(String::from);
        if let Some(seen) = &self.seen {
            for l in lines.iter().rev() {
                let at = l["at"].as_str().unwrap_or_default();
                if at > seen.as_str() {
                    println!(
                        "  log {} {}: {}",
                        &at[11..19.min(at.len())],
                        l["level"].as_str().unwrap_or_default(),
                        l["line"].as_str().unwrap_or_default()
                    );
                }
            }
        }
        if newest.is_some() || self.seen.is_none() {
            self.seen = newest.or(Some(String::new()));
        }
    }
}

pub fn run(dir: &Path, server: &str, key: Option<&SigningKey>, remote: bool) -> Result<(), String> {
    let server = server.trim_end_matches('/').to_string();
    if !remote && !is_local(&server) {
        return Err(format!(
            "{server} isn't on this machine. dev installs every save without the review \
             screen; add --remote if you mean it."
        ));
    }
    let session = std::env::var("SOVREL_SESSION")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or(
            "Set SOVREL_SESSION to your admin session: the sovrel_session cookie of a signed-in \
         Sovrel tab (the browser's developer tools, Application → Cookies).",
        )?;
    let slug = cli::manifest(dir)?.slug;
    let mut dev = Dev {
        http: Client::builder()
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| e.to_string())?,
        cookie: format!("sovrel_session={session}"),
        server,
        dir,
        key,
        seen: None,
    };
    println!(
        "Watching {} for changes; installing on {}. Ctrl+C stops.",
        dir.display(),
        dev.server
    );
    let mut last = vec![];
    loop {
        let now = snapshot(dir);
        if now != last {
            match dev.install() {
                Ok(what) => println!("Installed {what}"),
                Err(e) => eprintln!("{e}"),
            }
            // A build can touch tracked files (generated types); don't rebuild for that.
            last = snapshot(dir);
        }
        if dir.join(MANIFEST).is_file() {
            dev.logs(&slug);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_machine_without_remote() {
        for s in [
            "http://localhost:8080",
            "http://127.0.0.1:18082",
            "https://sovrel.localhost",
            "http://[::1]:8080",
        ] {
            assert!(is_local(s), "{s}");
        }
        for s in [
            "https://sovrel.example.com",
            "http://localhost.evil.com",
            "ftp://localhost",
        ] {
            assert!(!is_local(s), "{s}");
        }
    }
}
