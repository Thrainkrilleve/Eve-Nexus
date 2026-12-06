// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Turns EVE IDs into display names.
//!
//! Two namespaces, because CCP's IDs overlap between them (type 25 and group 25 are different
//! things, and type IDs share the 0..500,000 range with other "various" IDs):
//!
//! * [`NameResolver::resolve_types`]: inventory type IDs, answered from the SDE tables with the
//!   type's group and category.
//! * [`NameResolver::resolve`]: everything in CCP's universe-wide ID ranges (factions, regions,
//!   constellations, solar systems, NPC stations, characters, corporations, alliances). Static
//!   locations come from the SDE; stations from `GET /universe/stations/{id}/`; the rest from
//!   ESI `POST /universe/names`, cached in `eve_entity_names`. Player structures are separate:
//!   they need the character's token (`NameResolver::resolve_structures`).
//!
//! ESI rejects a whole `/universe/names` batch with 404 if any single ID is unknown, so IDs are
//! filtered by CCP's documented ranges first (developers.eveonline.com/docs/guides/id-ranges/)
//! and a rejected batch is split in half until the bad IDs are isolated.

use crate::client::{DEFAULT_COMPATIBILITY_DATE, ESI_BASE_URL};
use crate::rate_limit::RateLimitTracker;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// `/universe/names` accepts at most this many IDs per request.
const ESI_BATCH: usize = 1000;
/// Hard cap on ESI requests per `resolve` call. Every 404 while bisecting costs error budget.
const MAX_ESI_REQUESTS: usize = 24;
/// Re-resolve cached names after this long (corporations can be renamed).
pub(crate) const NAME_TTL: Duration = Duration::from_secs(7 * 24 * 3600);
/// Retry IDs ESI rejected after this long.
pub(crate) const UNRESOLVABLE_TTL: Duration = Duration::from_secs(3600);
/// At most this many `/universe/names` 404s per minute, across all callers. Each 404 spends
/// ESI's per-IP error budget (100/min, shared with sign-in and every sync job), so name lookups
/// for made-up IDs must never be able to exhaust it. Enough to isolate a bad ID in a full
/// 1000-ID batch (about 10 splits).
const MAX_NOT_FOUND_PER_MINUTE: u32 = 20;

/// Fixed one-minute window counting `/universe/names` 404s.
#[derive(Debug)]
struct NotFoundWindow {
    started: Instant,
    count: u32,
}

impl NotFoundWindow {
    fn roll(&mut self, now: Instant) {
        if now.duration_since(self.started) >= Duration::from_secs(60) {
            self.started = now;
            self.count = 0;
        }
    }

    fn has_room(&mut self, now: Instant) -> bool {
        self.roll(now);
        self.count < MAX_NOT_FOUND_PER_MINUTE
    }

    fn record(&mut self, now: Instant) {
        self.roll(now);
        self.count += 1;
    }
}

/// What kind of thing an ID is, judged only by CCP's ID ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdRange {
    Faction,
    NpcCorporation,
    NpcCharacter,
    Region,
    Constellation,
    SolarSystem,
    /// Planets, moons, belts, suns: no name source here.
    Celestial,
    Stargate,
    Station,
    /// Player characters, corporations or alliances (ranges overlap before 2010).
    PlayerEntity,
    /// Upwell structures and other spawned items. Names need an authenticated ESI call.
    Item,
    /// Ranges ESI cannot name (0..500,000 "various", asteroids, etc.).
    Other,
}

pub fn classify(id: i64) -> IdRange {
    match id {
        500_000..=599_999 => IdRange::Faction,
        1_000_000..=1_999_999 => IdRange::NpcCorporation,
        3_000_000..=3_999_999 => IdRange::NpcCharacter,
        10_000_000..=19_999_999 => IdRange::Region,
        20_000_000..=29_999_999 => IdRange::Constellation,
        30_000_000..=39_999_999 => IdRange::SolarSystem,
        40_000_000..=49_999_999 => IdRange::Celestial,
        50_000_000..=59_999_999 => IdRange::Stargate,
        60_000_000..=63_999_999 => IdRange::Station,
        90_000_000..=2_129_999_999 => IdRange::PlayerEntity,
        1_000_000_000_000.. => IdRange::Item,
        _ => IdRange::Other,
    }
}

/// Whether ESI `/universe/names` can name an ID in this range.
/// Stations use `GET /universe/stations/{id}/` instead: a station in a `/universe/names`
/// batch makes ESI reject the whole batch.
fn esi_can_name(range: IdRange) -> bool {
    matches!(
        range,
        IdRange::Faction
            | IdRange::NpcCorporation
            | IdRange::NpcCharacter
            | IdRange::Region
            | IdRange::Constellation
            | IdRange::SolarSystem
            | IdRange::PlayerEntity
    )
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EntityName {
    pub id: i64,
    pub name: String,
    /// ESI's category: character, corporation, alliance, faction, station, solar_system,
    /// constellation, region.
    pub category: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
pub struct TypeName {
    pub type_id: i32,
    pub name: String,
    pub group_id: i32,
    pub group_name: Option<String>,
    pub category_id: Option<i32>,
    pub category_name: Option<String>,
    pub published: bool,
}

#[derive(Clone)]
pub struct NameResolver {
    pub(crate) http: Client,
    pub(crate) db: PgPool,
    /// Shared with other ESI callers so name lookups honour (and report) the error budget.
    pub(crate) limiter: RateLimitTracker,
    not_found: Arc<Mutex<NotFoundWindow>>,
}

impl NameResolver {
    pub fn new(http: Client, db: PgPool, limiter: RateLimitTracker) -> Self {
        Self {
            http,
            db,
            limiter,
            not_found: Arc::new(Mutex::new(NotFoundWindow {
                started: Instant::now(),
                count: 0,
            })),
        }
    }

    fn not_found_budget_left(&self) -> bool {
        self.not_found
            .lock()
            .map(|mut w| w.has_room(Instant::now()))
            .unwrap_or(false)
    }

    fn record_not_found(&self) {
        if let Ok(mut w) = self.not_found.lock() {
            w.record(Instant::now());
        }
    }

    /// Inventory type names with their group and category, from the SDE.
    /// IDs missing from the SDE (or before the first import) are simply absent from the map.
    pub async fn resolve_types(&self, ids: &[i32]) -> Result<HashMap<i32, TypeName>, sqlx::Error> {
        let ids: Vec<i32> = ids
            .iter()
            .copied()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<TypeName> = sqlx::query_as(
            "SELECT t.type_id, t.name, t.group_id, g.name AS group_name, g.category_id,
                    c.name AS category_name, t.published
             FROM sde_types t
             LEFT JOIN sde_groups g ON g.group_id = t.group_id
             LEFT JOIN sde_categories c ON c.category_id = g.category_id
             WHERE t.type_id = ANY($1)",
        )
        .bind(&ids)
        .fetch_all(&self.db)
        .await?;
        Ok(rows.into_iter().map(|r| (r.type_id, r)).collect())
    }

    /// Names for universe-range IDs. IDs that cannot be named (celestials, structures, unknown
    /// IDs, or ESI unavailable) are absent from the map; callers show the raw ID instead.
    /// Stations are named from `GET /universe/stations/{id}/`. Player structures need a
    /// character token and are resolved by [`NameResolver::resolve_structures`].
    /// Only database errors fail the call: ESI trouble degrades to fewer names.
    pub async fn resolve(&self, ids: &[i64]) -> Result<HashMap<i64, EntityName>, sqlx::Error> {
        let mut out = crate::structures::resolve_stations(self, ids).await?;
        let wanted: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|&id| esi_can_name(classify(id)))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if wanted.is_empty() {
            return Ok(out);
        }

        // 1. Static names from the SDE.
        let sde: Vec<(i64, String, String)> = sqlx::query_as(
            "SELECT id, name, category FROM (
                 SELECT faction_id::bigint AS id, name, 'faction' AS category FROM sde_factions
                 UNION ALL SELECT region_id, name, 'region' FROM sde_regions
                 UNION ALL SELECT constellation_id, name, 'constellation' FROM sde_constellations
                 UNION ALL SELECT solar_system_id, name, 'solar_system' FROM sde_solar_systems
             ) s
             WHERE id = ANY($1)",
        )
        .bind(&wanted)
        .fetch_all(&self.db)
        .await?;
        for (id, name, category) in sde {
            out.insert(id, EntityName { id, name, category });
        }

        // 2. Cached ESI names (fresh entries only; fresh 'unresolvable' rows suppress retries).
        let pending: Vec<i64> = wanted
            .iter()
            .copied()
            .filter(|id| !out.contains_key(id))
            .collect();
        if pending.is_empty() {
            return Ok(out);
        }
        let cached: Vec<(i64, String, Option<String>)> = sqlx::query_as(
            "SELECT id, category, name FROM eve_entity_names
             WHERE id = ANY($1)
               AND resolved_at > NOW() - CASE WHEN name IS NULL THEN $2 ELSE $3 END * INTERVAL '1 second'",
        )
        .bind(&pending)
        .bind(UNRESOLVABLE_TTL.as_secs() as f64)
        .bind(NAME_TTL.as_secs() as f64)
        .fetch_all(&self.db)
        .await?;
        let mut known: HashSet<i64> = HashSet::new();
        for (id, category, name) in cached {
            known.insert(id);
            if let Some(name) = name {
                out.insert(id, EntityName { id, name, category });
            }
        }

        // 3. Ask ESI for the rest and cache the answers.
        let missing: Vec<i64> = pending
            .into_iter()
            .filter(|id| !known.contains(id))
            .collect();
        if missing.is_empty() {
            return Ok(out);
        }
        let fetched = self.fetch_from_esi(&missing).await;
        self.store(&fetched).await?;
        for f in fetched {
            if let Fetched::Named(n) = f {
                out.insert(n.id, n);
            }
        }
        Ok(out)
    }

    async fn fetch_from_esi(&self, ids: &[i64]) -> Vec<Fetched> {
        let mut results = Vec::new();
        let mut budget = MAX_ESI_REQUESTS;
        let mut queue: Vec<Vec<i64>> = ids.chunks(ESI_BATCH).map(<[i64]>::to_vec).collect();

        while let Some(batch) = queue.pop() {
            if budget == 0 {
                tracing::warn!(
                    left = batch.len() + queue.iter().map(Vec::len).sum::<usize>(),
                    "Name lookup budget spent"
                );
                break;
            }
            if !self.not_found_budget_left() {
                tracing::warn!(
                    left = batch.len() + queue.iter().map(Vec::len).sum::<usize>(),
                    "Too many unknown IDs looked up this minute; showing raw IDs"
                );
                break;
            }
            budget -= 1;
            match self.post_names(&batch).await {
                Ok(Some(names)) => {
                    let returned: HashSet<i64> = names.iter().map(|n| n.id).collect();
                    results.extend(names.into_iter().map(Fetched::Named));
                    // ESI answered 200 but left some out: treat those as unknown.
                    results.extend(
                        batch
                            .into_iter()
                            .filter(|id| !returned.contains(id))
                            .map(Fetched::Unresolvable),
                    );
                }
                // 404: at least one ID in this batch is invalid. Split to find it.
                Ok(None) if batch.len() == 1 => results.push(Fetched::Unresolvable(batch[0])),
                Ok(None) => {
                    let (a, b) = batch.split_at(batch.len() / 2);
                    queue.push(a.to_vec());
                    queue.push(b.to_vec());
                }
                Err(e) => {
                    // Outage or error-limited: don't cache anything, try again next time.
                    tracing::warn!(error = %e, "ESI /universe/names failed; showing raw IDs");
                    break;
                }
            }
        }
        results
    }

    /// `Ok(None)` means ESI rejected the batch as containing an invalid ID.
    async fn post_names(&self, ids: &[i64]) -> Result<Option<Vec<EntityName>>, String> {
        // Names are a nicety: never block a page on ESI's error budget, just skip ESI.
        if self.limiter.error_budget_low().await {
            return Err("ESI error budget is low".into());
        }
        let res = self
            .http
            .post(format!("{ESI_BASE_URL}/universe/names"))
            .header("X-Compatibility-Date", DEFAULT_COMPATIBILITY_DATE)
            .json(ids)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        self.limiter
            .record_headers(res.status().as_u16(), res.headers())
            .await;
        match res.status() {
            StatusCode::NOT_FOUND => {
                self.record_not_found();
                Ok(None)
            }
            s if s.is_success() => res.json().await.map(Some).map_err(|e| e.to_string()),
            s => Err(format!("ESI returned {s}")),
        }
    }

    pub(crate) async fn store(&self, fetched: &[Fetched]) -> Result<(), sqlx::Error> {
        if fetched.is_empty() {
            return Ok(());
        }
        let mut ids = Vec::with_capacity(fetched.len());
        let mut categories = Vec::with_capacity(fetched.len());
        let mut names: Vec<Option<String>> = Vec::with_capacity(fetched.len());
        for f in fetched {
            match f {
                Fetched::Named(n) => {
                    ids.push(n.id);
                    categories.push(n.category.clone());
                    names.push(Some(n.name.clone()));
                }
                Fetched::Unresolvable(id) => {
                    ids.push(*id);
                    categories.push("unresolvable".to_string());
                    names.push(None);
                }
            }
        }
        sqlx::query(
            "INSERT INTO eve_entity_names (id, category, name, resolved_at)
             SELECT *, NOW() FROM UNNEST($1::bigint[], $2::text[], $3::text[])
             ON CONFLICT (id) DO UPDATE SET
                 category = EXCLUDED.category, name = EXCLUDED.name, resolved_at = NOW()",
        )
        .bind(ids)
        .bind(categories)
        .bind(names)
        .execute(&self.db)
        .await?;
        Ok(())
    }
}

pub(crate) enum Fetched {
    Named(EntityName),
    Unresolvable(i64),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_documented_ranges() {
        assert_eq!(classify(500_001), IdRange::Faction);
        assert_eq!(classify(1_000_035), IdRange::NpcCorporation);
        assert_eq!(classify(3_004_069), IdRange::NpcCharacter);
        assert_eq!(classify(10_000_002), IdRange::Region);
        assert_eq!(classify(20_000_020), IdRange::Constellation);
        assert_eq!(classify(30_000_142), IdRange::SolarSystem);
        assert_eq!(classify(31_000_005), IdRange::SolarSystem); // wormhole
        assert_eq!(classify(40_009_087), IdRange::Celestial);
        assert_eq!(classify(50_001_248), IdRange::Stargate);
        assert_eq!(classify(60_003_760), IdRange::Station);
        assert_eq!(classify(98_787_030), IdRange::PlayerEntity); // corporation
        assert_eq!(classify(99_003_581), IdRange::PlayerEntity); // alliance
        assert_eq!(classify(2_120_829_300), IdRange::PlayerEntity); // character
        assert_eq!(classify(1_035_466_617_946), IdRange::Item); // Upwell structure
        assert_eq!(classify(34), IdRange::Other); // a type ID, not a universe ID
        assert_eq!(classify(0), IdRange::Other);
        assert_eq!(classify(-1), IdRange::Other);
    }

    #[test]
    fn not_found_window_caps_per_minute_then_resets() {
        let t0 = Instant::now();
        let mut w = NotFoundWindow {
            started: t0,
            count: 0,
        };
        for _ in 0..MAX_NOT_FOUND_PER_MINUTE {
            assert!(w.has_room(t0));
            w.record(t0);
        }
        assert!(!w.has_room(t0 + Duration::from_secs(59)));
        assert!(w.has_room(t0 + Duration::from_secs(60)));
    }

    #[test]
    fn esi_is_only_asked_for_nameable_ranges() {
        // Stations have their own route. A station ID in POST /universe/names fails the batch.
        assert!(!esi_can_name(classify(60_003_760)));
        assert!(esi_can_name(classify(2_120_829_300)));
        assert!(!esi_can_name(classify(40_009_087)));
        assert!(!esi_can_name(classify(1_035_466_617_946)));
        assert!(!esi_can_name(classify(587)));
    }
}
