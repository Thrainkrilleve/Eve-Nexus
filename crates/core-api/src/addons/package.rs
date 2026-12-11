// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The add-on package format lives in the `sovrel-addon` crate (the author kit), so authors
//! don't build Sovrel to pack one. What Sovrel adds is the plain-words list it shows on the
//! install screen.

use serde::Serialize;

pub use sovrel_addon::package::*;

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
            active: true,
        });
    }
    for c in &m.sovrel.esi_categories {
        let label = crate::scopes::category(c).map_or(c.as_str(), |c| c.label);
        out.push(Capability {
            text: format!("Borrows {label} access for pilots who agree"),
            active: true,
        });
    }
    if m.sovrel.discord {
        out.push(Capability {
            text: "Posts to a Discord channel an admin picks".into(),
            active: true,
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

#[cfg(test)]
mod tests {
    use super::*;

    const TOML: &str = r#"
slug = "zkill-feed"
name = "zKill feed"
version = "1.2.0"

[[pages]]
path = "feed"
title = "Kill feed"
permission = "view"

[permissions]
view = "See the kill feed"

[[jobs]]
name = "poll"
every = "5m"

[network]
hosts = ["zkillboard.com"]

[sovrel]
esi_categories = ["killmails"]
"#;

    #[test]
    fn capabilities_in_plain_words() {
        let m: Manifest = toml::from_str(TOML).unwrap();
        validate(&m).unwrap();
        let caps = capabilities(&m);
        for text in [
            "Adds a page: Kill feed",
            "Talks to zkillboard.com",
            "Runs 'poll' every 5 minutes",
            "Borrows Killmails access for pilots who agree",
        ] {
            assert!(caps.iter().any(|c| c.text == text && c.active), "{text}");
        }
        assert!(caps.iter().any(|c| {
            c.text
                .starts_with("Adds the permission addon.zkill-feed.view")
        }));
    }

    #[test]
    fn the_kit_knows_every_esi_category() {
        let ours: Vec<&str> = crate::scopes::CATEGORIES.iter().map(|c| c.key).collect();
        assert_eq!(ours, ESI_CATEGORIES);
    }
}
