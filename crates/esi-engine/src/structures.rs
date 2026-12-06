// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Player structures and NPC stations.
//!
//! Stations are public: `GET /universe/stations/{station_id}/`. They are not sent to
//! `POST /universe/names`, because one unknown ID fails that whole batch.
//!
//! Player structures need `GET /universe/structures/{structure_id}/` with the character's
//! token (`esi-universe.read_structures.v1`). A 200 is cached for everyone. A 403 is cached
//! for that character only, so a later page does not ask again, and another character who
//! can dock can still learn the name. When access is denied, the label is the solar system
//! name plus "structure" when the system is known, and "structure" when it is not.

use crate::client::{DEFAULT_COMPATIBILITY_DATE, ESI_BASE_URL};
use crate::names::{self, EntityName, Fetched, IdRange, NameResolver, classify};
use serde::Deserialize;
use sqlx::PgPool;
use std::collections::{HashMap, HashSet};

/// How long a 403 or 404 is remembered. Long enough that a page refresh does not hammer ESI,
/// short enough that a newly opened ACL shows the name the next day.
const DENIAL_TTL_SECS: f64 = 24.0 * 3600.0;
/// Uncached structure or station lookups per call. The rest wait for the next page view.
const MAX_LOOKUPS: usize = 25;

/// `character_id` of a name (or a confirmed missing structure) that any viewer may use.
const SHARED: i64 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceStatus {
    Ok,
    Denied,
    NotFound,
    /// Network trouble, a bad token, or ESI's error budget. Do not cache.
    Unavailable,
}

/// What a structure lookup should do with an HTTP status. 401 is unavailable, not a denial:
/// a dead token must not hide the structure for a day.
pub fn place_status(status: u16) -> PlaceStatus {
    match status {
        200 => PlaceStatus::Ok,
        403 => PlaceStatus::Denied,
        404 => PlaceStatus::NotFound,
        _ => PlaceStatus::Unavailable,
    }
}

/// Label used when ESI refuses the structure. `system` is the solar system's name.
pub fn denied_structure_label(system: Option<&str>) -> String {
    match system.map(str::trim).filter(|s| !s.is_empty()) {
        Some(system) => format!("{system} structure"),
        None => "structure".to_string(),
    }
}

pub fn is_player_structure(id: i64) -> bool {
    classify(id) == IdRange::Item
}

pub fn is_station(id: i64) -> bool {
    classify(id) == IdRange::Station
}

#[derive(Debug, Clone)]
pub struct StructureAsk {
    pub structure_id: i64,
    /// Solar system, when the caller already knows it (the character's current location).
    pub solar_system_id: Option<i32>,
}

/// Names that can be shown, and structure IDs that still have no label.
pub struct StructureNames {
    pub names: HashMap<i64, String>,
    pub unresolved: Vec<i64>,
}

#[derive(Deserialize)]
struct StationBody {
    name: String,
}

#[derive(Deserialize)]
struct StructureBody {
    name: String,
    solar_system_id: i64,
}

enum FetchedPlace<T> {
    Ok(T),
    Denied,
    NotFound,
    Unavailable,
}

/// Station names for `ids`, from the cache and then `GET /universe/stations/{id}/`.
/// ESI trouble leaves those IDs out of `out`. Database errors are returned.
pub async fn resolve_stations(
    resolver: &NameResolver,
    ids: &[i64],
) -> Result<HashMap<i64, EntityName>, sqlx::Error> {
    let ids: Vec<i64> = ids
        .iter()
        .copied()
        .filter(is_station_ref)
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }

    let cached: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT id, category, name FROM eve_entity_names
         WHERE id = ANY($1)
           AND resolved_at > NOW() - CASE WHEN name IS NULL THEN $2 ELSE $3 END * INTERVAL '1 second'",
    )
    .bind(&ids)
    .bind(names::UNRESOLVABLE_TTL.as_secs() as f64)
    .bind(names::NAME_TTL.as_secs() as f64)
    .fetch_all(&resolver.db)
    .await?;
    let mut known = HashSet::new();
    for (id, category, name) in cached {
        known.insert(id);
        if category == "station"
            && let Some(name) = name
        {
            out.insert(
                id,
                EntityName {
                    id,
                    name,
                    category: "station".to_string(),
                },
            );
        }
    }

    let missing: Vec<i64> = ids.into_iter().filter(|id| !known.contains(id)).collect();
    if missing.is_empty() || resolver.limiter.error_budget_low().await {
        return Ok(out);
    }

    let mut fetched = Vec::new();
    for id in missing.into_iter().take(MAX_LOOKUPS) {
        match get_json::<StationBody>(
            resolver,
            &format!("{ESI_BASE_URL}/universe/stations/{id}/"),
            None,
        )
        .await
        {
            FetchedPlace::Ok(body) if !body.name.trim().is_empty() => {
                let named = EntityName {
                    id,
                    name: body.name,
                    category: "station".to_string(),
                };
                out.insert(id, named.clone());
                fetched.push(Fetched::Named(named));
            }
            FetchedPlace::NotFound => fetched.push(Fetched::Unresolvable(id)),
            _ => {}
        }
    }
    resolver.store(&fetched).await?;
    Ok(out)
}

fn is_station_ref(id: &i64) -> bool {
    is_station(*id)
}

impl NameResolver {
    /// Names for player structures. `token` is that character's access token. `None` reads
    /// the cache only (the scope is missing, or the token could not be refreshed).
    /// A cached 403 becomes [`denied_structure_label`]. Database errors are returned;
    /// ESI trouble leaves the ID in `unresolved`.
    pub async fn resolve_structures(
        &self,
        character_id: i64,
        token: Option<&str>,
        asks: &[StructureAsk],
    ) -> Result<StructureNames, sqlx::Error> {
        let asks = dedupe_asks(asks);
        if asks.is_empty() {
            return Ok(StructureNames {
                names: HashMap::new(),
                unresolved: Vec::new(),
            });
        }
        let ids: Vec<i64> = asks.iter().map(|a| a.structure_id).collect();
        let known_system: HashMap<i64, i32> = asks
            .iter()
            .filter_map(|a| a.solar_system_id.map(|s| (a.structure_id, s)))
            .collect();

        let rows: Vec<CachedStructure> = sqlx::query_as(
            "SELECT structure_id, name, solar_system_id, denied
             FROM structure_name_cache
             WHERE structure_id = ANY($1)
               AND (character_id = 0 OR character_id = $2)
               AND resolved_at > NOW() - CASE WHEN denied THEN $3 ELSE $4 END * INTERVAL '1 second'",
        )
        .bind(&ids)
        .bind(character_id)
        .bind(DENIAL_TTL_SECS)
        .bind(names::NAME_TTL.as_secs() as f64)
        .fetch_all(&self.db)
        .await?;

        let mut names = HashMap::new();
        let mut denied_system: HashMap<i64, Option<i32>> = HashMap::new();
        let mut seen = HashSet::new();
        for CachedStructure {
            structure_id,
            name,
            solar_system_id: system,
            denied,
            ..
        } in rows
        {
            seen.insert(structure_id);
            if !denied {
                if let Some(name) = name.filter(|n| !n.is_empty()) {
                    names.insert(structure_id, name);
                    denied_system.remove(&structure_id);
                }
            } else if !names.contains_key(&structure_id) {
                denied_system.entry(structure_id).or_insert(system);
            }
        }

        let mut pending: Vec<StructureAsk> = asks
            .iter()
            .filter(|a| !names.contains_key(&a.structure_id) && !seen.contains(&a.structure_id))
            .cloned()
            .collect();

        if let Some(token) = token
            && !pending.is_empty()
            && !self.limiter.error_budget_low().await
        {
            let fetch_now: Vec<StructureAsk> =
                pending.drain(..pending.len().min(MAX_LOOKUPS)).collect();
            let mut stored: Vec<CacheRow> = Vec::new();
            for ask in &fetch_now {
                match get_json::<StructureBody>(
                    self,
                    &format!("{ESI_BASE_URL}/universe/structures/{}/", ask.structure_id),
                    Some(token),
                )
                .await
                {
                    FetchedPlace::Ok(body) if !body.name.trim().is_empty() => {
                        let system = i32::try_from(body.solar_system_id).ok();
                        names.insert(ask.structure_id, body.name.clone());
                        stored.push(CacheRow {
                            structure_id: ask.structure_id,
                            character_id: SHARED,
                            name: Some(body.name),
                            solar_system_id: system,
                            denied: false,
                        });
                    }
                    FetchedPlace::Denied => {
                        let system = ask
                            .solar_system_id
                            .or_else(|| known_system.get(&ask.structure_id).copied());
                        denied_system.insert(ask.structure_id, system);
                        stored.push(CacheRow {
                            structure_id: ask.structure_id,
                            character_id,
                            name: None,
                            solar_system_id: system,
                            denied: true,
                        });
                    }
                    FetchedPlace::NotFound => {
                        denied_system.insert(ask.structure_id, ask.solar_system_id);
                        stored.push(CacheRow {
                            structure_id: ask.structure_id,
                            character_id: SHARED,
                            name: None,
                            solar_system_id: ask.solar_system_id,
                            denied: true,
                        });
                    }
                    FetchedPlace::Unavailable | FetchedPlace::Ok(_) => {}
                }
            }
            // Anything past the cap stays unresolved and is tried on the next view.
            store_cache(&self.db, &stored).await?;
        }

        let system_ids: Vec<i64> = denied_system
            .iter()
            .filter(|(id, _)| !names.contains_key(id))
            .filter_map(|(id, cached)| {
                cached
                    .or_else(|| known_system.get(id).copied())
                    .map(i64::from)
            })
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let system_names = if system_ids.is_empty() {
            HashMap::new()
        } else {
            self.resolve(&system_ids).await?
        };
        for (id, cached_system) in &denied_system {
            if names.contains_key(id) {
                continue;
            }
            let system_id = cached_system.or_else(|| known_system.get(id).copied());
            let system =
                system_id.and_then(|s| system_names.get(&i64::from(s)).map(|n| n.name.as_str()));
            names.insert(*id, denied_structure_label(system));
        }

        let unresolved: Vec<i64> = asks
            .iter()
            .map(|a| a.structure_id)
            .filter(|id| !names.contains_key(id))
            .collect();
        Ok(StructureNames { names, unresolved })
    }
}

#[derive(sqlx::FromRow)]
struct CachedStructure {
    structure_id: i64,
    name: Option<String>,
    solar_system_id: Option<i32>,
    denied: bool,
}

#[derive(Clone)]
struct CacheRow {
    structure_id: i64,
    character_id: i64,
    name: Option<String>,
    solar_system_id: Option<i32>,
    denied: bool,
}

fn dedupe_asks(asks: &[StructureAsk]) -> Vec<StructureAsk> {
    let mut by_id: HashMap<i64, StructureAsk> = HashMap::new();
    for ask in asks {
        if !is_player_structure(ask.structure_id) {
            continue;
        }
        by_id
            .entry(ask.structure_id)
            .and_modify(|e| {
                if e.solar_system_id.is_none() {
                    e.solar_system_id = ask.solar_system_id;
                }
            })
            .or_insert_with(|| ask.clone());
    }
    by_id.into_values().collect()
}

async fn store_cache(db: &PgPool, rows: &[CacheRow]) -> Result<(), sqlx::Error> {
    if rows.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO structure_name_cache
             (structure_id, character_id, name, solar_system_id, denied, resolved_at)
         SELECT *, NOW() FROM UNNEST($1::bigint[], $2::bigint[], $3::text[], $4::int[], $5::bool[])
         ON CONFLICT (structure_id, character_id) DO UPDATE SET
             name = EXCLUDED.name,
             solar_system_id = COALESCE(EXCLUDED.solar_system_id, structure_name_cache.solar_system_id),
             denied = EXCLUDED.denied,
             resolved_at = NOW()",
    )
    .bind(rows.iter().map(|r| r.structure_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.character_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.name.clone()).collect::<Vec<_>>())
    .bind(
        rows.iter()
            .map(|r| r.solar_system_id)
            .collect::<Vec<_>>(),
    )
    .bind(rows.iter().map(|r| r.denied).collect::<Vec<_>>())
    .execute(db)
    .await?;
    Ok(())
}

async fn get_json<T: serde::de::DeserializeOwned>(
    resolver: &NameResolver,
    url: &str,
    token: Option<&str>,
) -> FetchedPlace<T> {
    let mut req = resolver
        .http
        .get(url)
        .header("X-Compatibility-Date", DEFAULT_COMPATIBILITY_DATE);
    if let Some(token) = token {
        req = req.bearer_auth(token);
    }
    let res = match req.send().await {
        Ok(res) => res,
        Err(e) => {
            tracing::warn!(error = %e, "ESI place lookup failed");
            return FetchedPlace::Unavailable;
        }
    };
    let status = res.status();
    resolver
        .limiter
        .record_headers(status.as_u16(), res.headers())
        .await;
    match place_status(status.as_u16()) {
        PlaceStatus::Ok => match res.json().await {
            Ok(body) => FetchedPlace::Ok(body),
            Err(e) => {
                tracing::warn!(error = %e, "ESI place lookup could not be parsed");
                FetchedPlace::Unavailable
            }
        },
        other => {
            // Drop the body so the connection can be reused. Do not log it.
            let _ = res.bytes().await;
            match other {
                PlaceStatus::Denied => FetchedPlace::Denied,
                PlaceStatus::NotFound => FetchedPlace::NotFound,
                PlaceStatus::Ok | PlaceStatus::Unavailable => {
                    tracing::warn!(status = status.as_u16(), "ESI place lookup failed");
                    FetchedPlace::Unavailable
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_status_decides_whether_to_cache() {
        assert_eq!(place_status(200), PlaceStatus::Ok);
        assert_eq!(place_status(403), PlaceStatus::Denied);
        assert_eq!(place_status(404), PlaceStatus::NotFound);
        assert_eq!(place_status(401), PlaceStatus::Unavailable);
        assert_eq!(place_status(420), PlaceStatus::Unavailable);
        assert_eq!(place_status(500), PlaceStatus::Unavailable);
    }

    #[test]
    fn denied_structure_uses_the_system_name() {
        assert_eq!(
            denied_structure_label(Some("Example System")),
            "Example System structure"
        );
        assert_eq!(denied_structure_label(Some("  ")), "structure");
        assert_eq!(denied_structure_label(None), "structure");
    }

    #[test]
    fn structure_and_station_ranges_stay_apart() {
        assert!(is_player_structure(1_000_000_000_001));
        assert!(!is_station(1_000_000_000_001));
        assert!(is_station(60_003_760));
        assert!(!is_player_structure(60_003_760));
    }

    #[tokio::test]
    async fn cached_structure_names_skip_esi() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            eprintln!("DATABASE_URL not set; skipping");
            return;
        };
        let db = sqlx::PgPool::connect(&url).await.expect("connect");
        sqlx::migrate!("../../migrations")
            .run(&db)
            .await
            .expect("migrate");
        let structure_id = 1_000_000_000_001_i64;
        let denied_id = 1_000_000_000_002_i64;
        let character_id = 9_100_000_099_i64;
        let system_id = 30_999_901_i32;
        sqlx::query(
            "INSERT INTO sde_regions (region_id, name) VALUES (10999901, 'Example Region')
             ON CONFLICT DO NOTHING",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO sde_constellations (constellation_id, region_id, name)
             VALUES (20999901, 10999901, 'Example Constellation') ON CONFLICT DO NOTHING",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO sde_solar_systems (solar_system_id, constellation_id, region_id, name, security)
             VALUES ($1, 20999901, 10999901, 'Example System', 0.5)
             ON CONFLICT (solar_system_id) DO UPDATE SET name = EXCLUDED.name",
        )
        .bind(system_id)
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("DELETE FROM structure_name_cache WHERE structure_id = ANY($1)")
            .bind([structure_id, denied_id])
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO structure_name_cache
                 (structure_id, character_id, name, solar_system_id, denied)
             VALUES ($1, 0, 'Example Keep', NULL, FALSE),
                    ($2, $3, NULL, $4, TRUE)",
        )
        .bind(structure_id)
        .bind(denied_id)
        .bind(character_id)
        .bind(system_id)
        .execute(&db)
        .await
        .unwrap();

        let resolver = NameResolver::new(
            reqwest::Client::new(),
            db.clone(),
            crate::rate_limit::RateLimitTracker::default(),
        );
        // A token that must not be sent: both rows are cached.
        let got = resolver
            .resolve_structures(
                character_id,
                Some("not-a-token"),
                &[
                    StructureAsk {
                        structure_id,
                        solar_system_id: None,
                    },
                    StructureAsk {
                        structure_id: denied_id,
                        solar_system_id: Some(system_id),
                    },
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            got.names.get(&structure_id).map(String::as_str),
            Some("Example Keep")
        );
        assert_eq!(
            got.names.get(&denied_id).map(String::as_str),
            Some("Example System structure")
        );
        assert!(got.unresolved.is_empty());

        // No token: the cache is still used, and an unknown structure stays unresolved
        // instead of being reported as an error.
        let missing = 1_000_000_000_003_i64;
        let cached_only = resolver
            .resolve_structures(
                character_id,
                None,
                &[StructureAsk {
                    structure_id: missing,
                    solar_system_id: None,
                }],
            )
            .await
            .unwrap();
        assert_eq!(cached_only.unresolved, vec![missing]);
        assert!(cached_only.names.is_empty());

        sqlx::query("DELETE FROM structure_name_cache WHERE structure_id = ANY($1)")
            .bind([structure_id, denied_id, missing])
            .execute(&db)
            .await
            .unwrap();
    }
}
