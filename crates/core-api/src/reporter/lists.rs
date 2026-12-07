// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Hostile and friendly lists, merged from what Sovrel already has.
//!
//! Sources, lowest priority first:
//! 1. Home entities: corporations and alliances in the org tree (and the alliances of home
//!    corporations). Always friendly, never hostile.
//! 2. Standings held by home corporations and alliances (`contact_standings`, read by the
//!    contacts sweep): standing ≤ hostile_standing_max → hostile; ≥ friendly_standing_min →
//!    friendly. When home entities disagree, hostile wins.
//! 3. Blacklists (`blacklist_entries`): hostile, with the blacklist as source, whatever the
//!    standings say; never a home corporation or alliance.
//! 4. Manual entries (`reporter_list_entries`). These override everything, so a wrong blacklist
//!    match can be cleared with a friendly entry.
//!
//! No ESI calls: all of this is data Sovrel has already fetched.

use super::{Config, blacklist};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListName {
    Hostile,
    Friendly,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListHit {
    pub list: ListName,
    /// Human-readable, e.g. "standing -10 from Some Alliance".
    pub source: String,
}

/// How an entity matched: itself, or through its corporation or alliance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Direct,
    Corporation,
    Alliance,
}

impl Via {
    pub fn as_str(self) -> &'static str {
        match self {
            Via::Direct => "direct",
            Via::Corporation => "corporation",
            Via::Alliance => "alliance",
        }
    }
}

/// A hostile match: the entry, how it matched, and the entity that matched.
#[derive(Clone, Debug, PartialEq)]
pub struct HostileHit {
    pub hit: ListHit,
    pub via: Via,
    pub entity_id: i64,
}

impl HostileHit {
    /// The evidence shape ISK, contract and corp-stay findings keep under "hostile".
    pub fn flag(&self) -> serde_json::Value {
        serde_json::json!({ "via": self.via.as_str(), "source": self.hit.source, "entity_id": self.entity_id })
    }
}

#[derive(Default)]
pub struct EntityLists {
    entries: HashMap<i64, ListHit>,
    /// Entity → (corporation, alliance): Sovrel's characters, looked-up counterparties, and
    /// corporations' alliances.
    affiliations: HashMap<i64, (Option<i64>, Option<i64>)>,
}

impl EntityLists {
    pub fn new(
        entries: HashMap<i64, ListHit>,
        affiliations: HashMap<i64, (Option<i64>, Option<i64>)>,
    ) -> Self {
        EntityLists {
            entries,
            affiliations,
        }
    }

    pub fn get(&self, id: i64) -> Option<&ListHit> {
        self.entries.get(&id)
    }

    pub fn is_home(&self, id: Option<i64>) -> bool {
        id.and_then(|i| self.get(i))
            .is_some_and(|h| h.list == ListName::Friendly && h.source.starts_with("home "))
    }

    pub fn is_friendly(&self, id: i64) -> bool {
        self.get(id).is_some_and(|h| h.list == ListName::Friendly)
    }

    /// Whether the entity, or its corporation or alliance, is hostile. The most specific entry
    /// decides: the entity's own, else its corporation's, else its alliance's. A friendly entry
    /// stops the search, so a member of a home corporation is never hostile through an alliance
    /// link, and a standing set on a corp beats its alliance's.
    pub fn hostile_hit(&self, id: i64) -> Option<HostileHit> {
        let (corp, alliance) = self.affiliations.get(&id).copied().unwrap_or((None, None));
        self.hostile_at(Some(id), corp, alliance)
    }

    /// Like `hostile_hit`, with the corp and alliance given (as they were on a killmail).
    pub fn hostile_at(
        &self,
        id: Option<i64>,
        corp: Option<i64>,
        alliance: Option<i64>,
    ) -> Option<HostileHit> {
        for (candidate, via) in [
            (id, Via::Direct),
            (corp, Via::Corporation),
            (alliance, Via::Alliance),
        ] {
            let Some(c) = candidate else { continue };
            if let Some(hit) = self.get(c) {
                return (hit.list == ListName::Hostile).then(|| HostileHit {
                    hit: hit.clone(),
                    via,
                    entity_id: c,
                });
            }
        }
        None
    }

    pub fn has_hostiles(&self) -> bool {
        self.entries.values().any(|h| h.list == ListName::Hostile)
    }

    /// Changes whenever the hostile list does, including an entry moving on or off a blacklist.
    pub fn fingerprint(&self) -> String {
        let mut keys: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, h)| h.list == ListName::Hostile)
            .map(|(i, h)| {
                format!(
                    "{i}{}",
                    if blacklist::is_blacklist_source(&h.source) {
                        "b"
                    } else {
                        ""
                    }
                )
            })
            .collect();
        keys.sort();
        hex::encode(Sha256::digest(keys.join(",").as_bytes()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn hostile_count(&self) -> usize {
        self.entries
            .values()
            .filter(|h| h.list == ListName::Hostile)
            .count()
    }
}

/// Home corporations and alliances: (corporation ID → name, alliance ID → name).
pub async fn home_entities(
    db: &PgPool,
) -> Result<(HashMap<i64, String>, HashMap<i64, String>), sqlx::Error> {
    let corps: Vec<(i64, String)> = sqlx::query_as(
        "SELECT eve_id, name FROM org_units WHERE kind = 'corporation' AND eve_id IS NOT NULL",
    )
    .fetch_all(db)
    .await?;
    // A corporation's alliance is home too, so a stale contact can't put it on the hostile list.
    let alliances: Vec<(i64, String)> = sqlx::query_as(
        "SELECT eve_id, name FROM org_units WHERE kind = 'alliance' AND eve_id IS NOT NULL
         UNION
         SELECT i.alliance_id, COALESCE(n.name, i.alliance_id::text)
         FROM org_units u JOIN eve_corporation_info i ON i.corporation_id = u.eve_id
         LEFT JOIN eve_entity_names n ON n.id = i.alliance_id
         WHERE u.kind = 'corporation' AND i.alliance_id IS NOT NULL",
    )
    .fetch_all(db)
    .await?;
    Ok((corps.into_iter().collect(), alliances.into_iter().collect()))
}

pub async fn build(db: &PgPool, config: &Config) -> Result<EntityLists, sqlx::Error> {
    let hostile_at = config.threshold("hostile_standing_max");
    let friendly_at = config.threshold("friendly_standing_min");

    let (corps, alliances) = home_entities(db).await?;
    let mut entries: HashMap<i64, ListHit> = HashMap::new();
    for (id, name) in &corps {
        entries.insert(
            *id,
            ListHit {
                list: ListName::Friendly,
                source: format!("home corporation {name}"),
            },
        );
    }
    for (id, name) in &alliances {
        entries.insert(
            *id,
            ListHit {
                list: ListName::Friendly,
                source: format!("home alliance {name}"),
            },
        );
    }
    let home: HashSet<i64> = entries.keys().copied().collect();

    let holders: Vec<i64> = home.iter().copied().collect();
    let standings: Vec<(i64, f32, i64)> = sqlx::query_as(
        "SELECT contact_id, standing, owner_id FROM contact_standings
         WHERE owner_id = ANY($1) ORDER BY owner_id, contact_id",
    )
    .bind(&holders)
    .fetch_all(db)
    .await?;
    for (id, standing, owner) in standings {
        if home.contains(&id) {
            continue;
        }
        let standing = standing as f64;
        let list = if standing <= hostile_at {
            ListName::Hostile
        } else if standing >= friendly_at {
            ListName::Friendly
        } else {
            continue;
        };
        let holder = corps
            .get(&owner)
            .or_else(|| alliances.get(&owner))
            .cloned()
            .unwrap_or_else(|| owner.to_string());
        let hit = ListHit {
            list,
            source: format!("standing {} from {holder}", signed(standing)),
        };
        match entries.get(&id) {
            Some(current) if !(current.list == ListName::Friendly && list == ListName::Hostile) => {
            }
            _ => {
                entries.insert(id, hit);
            }
        }
    }

    for (id, source) in blacklist::blacklisted(db).await? {
        if !home.contains(&id) {
            entries.insert(
                id,
                ListHit {
                    list: ListName::Hostile,
                    source,
                },
            );
        }
    }

    let manual: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT entity_id, list_name, name FROM reporter_list_entries ORDER BY id")
            .fetch_all(db)
            .await?;
    for (id, list, name) in manual {
        let list_name = if list == "hostile" {
            ListName::Hostile
        } else {
            ListName::Friendly
        };
        entries.insert(
            id,
            ListHit {
                list: list_name,
                source: format!("{list} list (manual): {name}"),
            },
        );
    }

    Ok(EntityLists::new(entries, affiliations(db).await?))
}

/// "+10", "-5", "+7.5"
pub fn signed(v: f64) -> String {
    let s = if v.fract() == 0.0 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    };
    if v > 0.0 { format!("+{s}") } else { s }
}

/// Current corp and alliance for every character Sovrel knows and every looked-up counterparty
/// (Sovrel's own records win), plus every known corporation's alliance.
async fn affiliations(
    db: &PgPool,
) -> Result<HashMap<i64, (Option<i64>, Option<i64>)>, sqlx::Error> {
    let rows: Vec<(i64, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT character_id, corporation_id, alliance_id FROM reporter_lookups
         WHERE fetched_at IS NOT NULL AND error = '' AND corporation_id IS NOT NULL
           AND character_id NOT IN (SELECT character_id FROM characters)
         UNION ALL
         SELECT character_id, corporation_id, alliance_id FROM characters
         UNION ALL
         SELECT corporation_id, NULL, alliance_id FROM eve_corporation_info",
    )
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|(i, c, a)| (i, (c, a))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lists() -> EntityLists {
        let mut e = HashMap::new();
        e.insert(
            10,
            ListHit {
                list: ListName::Hostile,
                source: "standing -10 from Home".into(),
            },
        );
        e.insert(
            20,
            ListHit {
                list: ListName::Friendly,
                source: "home corporation Home".into(),
            },
        );
        e.insert(
            30,
            ListHit {
                list: ListName::Hostile,
                source: "alliance blacklist".into(),
            },
        );
        let mut a = HashMap::new();
        a.insert(1, (Some(20), Some(10))); // home corp in a hostile alliance (stale link)
        a.insert(2, (Some(40), Some(10))); // some corp in the hostile alliance
        a.insert(3, (Some(30), None));
        EntityLists::new(e, a)
    }

    #[test]
    fn most_specific_entry_decides() {
        let l = lists();
        assert_eq!(
            l.hostile_hit(1),
            None,
            "a home corp member is never hostile"
        );
        let hit = l.hostile_hit(2).unwrap();
        assert_eq!((hit.via, hit.entity_id), (Via::Alliance, 10));
        let hit = l.hostile_hit(3).unwrap();
        assert_eq!((hit.via, hit.entity_id), (Via::Corporation, 30));
        assert_eq!(l.hostile_hit(99), None);
        assert!(l.is_home(Some(20)));
        assert!(!l.is_home(Some(10)));
    }

    #[test]
    fn fingerprint_tracks_hostiles_and_blacklists() {
        let a = lists().fingerprint();
        // SHA-256 of the sorted hostile keys "10,30b" (30 is a blacklist source).
        assert_eq!(
            a,
            "08fba48c7b6dc5877e4be357a759ab58e1aa54d84c7850664dd951becc7be186"
        );
        let mut b = lists();
        b.entries.get_mut(&30).unwrap().source = "standing -10 from Home".into();
        assert_ne!(a, b.fingerprint(), "moving off a blacklist changes it");
        let mut c = lists();
        c.entries.insert(
            50,
            ListHit {
                list: ListName::Friendly,
                source: "x".into(),
            },
        );
        assert_eq!(a, c.fingerprint(), "friendly entries don't");
    }

    #[test]
    fn signed_standings() {
        assert_eq!(signed(10.0), "+10");
        assert_eq!(signed(-5.0), "-5");
        assert_eq!(signed(7.5), "+7.5");
    }
}
