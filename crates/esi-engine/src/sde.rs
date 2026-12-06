// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Importer for CCP's JSON Lines Static Data Export.
//!
//! CCP retired the old S3 `sde.zip` + `checksum` layout in favour of per-table JSONL files
//! (see https://developers.eveonline.com/docs/services/static-data/). The index at
//! `SDE_INDEX_URL` names the current `release` and the URL of each table's `.jsonl` file.
//! Records are keyed by named fields (`typeID`, `groupID`, `solarSystemID`) and names are
//! localized objects (`{"en": "Rifter", "de": ...}`).

use reqwest::Client;
use serde::{Deserialize, de::DeserializeOwned};
use sqlx::{PgPool, Postgres, Transaction};
use std::collections::HashMap;
use thiserror::Error;

pub const SDE_INDEX_URL: &str = "https://sde.evetech.net/tranquility/latest/";

/// Rows per multi-row INSERT.
const BATCH_SIZE: usize = 5_000;

#[derive(Debug, Error)]
pub enum SdeError {
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Database error: {0}")]
    Db(#[from] sqlx::Error),
    #[error("SDE index is missing table '{0}'")]
    MissingTable(&'static str),
    #[error("Bad record in {table} line {line}: {source}")]
    BadRecord {
        table: &'static str,
        line: usize,
        source: serde_json::Error,
    },
    #[error("SDE table '{0}' was empty; refusing to replace existing data")]
    EmptyTable(&'static str),
}

#[derive(Debug, Deserialize)]
struct SdeIndex {
    release: String,
    #[serde(rename = "buildNumber")]
    build_number: Option<i64>,
    tables: HashMap<String, SdeTable>,
}

#[derive(Debug, Deserialize)]
struct SdeTable {
    jsonl: Option<SdeFile>,
}

#[derive(Debug, Deserialize)]
struct SdeFile {
    url: String,
}

impl SdeIndex {
    fn jsonl_url(&self, table: &'static str) -> Result<&str, SdeError> {
        self.tables
            .get(table)
            .and_then(|t| t.jsonl.as_ref())
            .map(|f| f.url.as_str())
            .ok_or(SdeError::MissingTable(table))
    }
}

type Localized = HashMap<String, String>;

fn english(name: &Localized) -> String {
    name.get("en")
        .or_else(|| name.values().next())
        .cloned()
        .unwrap_or_default()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TypeRow {
    #[serde(rename = "typeID")]
    type_id: i32,
    #[serde(rename = "groupID")]
    group_id: i32,
    #[serde(default)]
    name: Localized,
    volume: Option<f64>,
    #[serde(default)]
    published: bool,
}

#[derive(Debug, Deserialize)]
struct GroupRow {
    #[serde(rename = "groupID")]
    group_id: i32,
    #[serde(rename = "categoryID")]
    category_id: i32,
    #[serde(default)]
    name: Localized,
    #[serde(default)]
    published: bool,
}

#[derive(Debug, Deserialize)]
struct SolarSystemRow {
    #[serde(rename = "solarSystemID")]
    solar_system_id: i32,
    #[serde(rename = "constellationID")]
    constellation_id: i32,
    #[serde(rename = "regionID")]
    region_id: i32,
    #[serde(default)]
    name: Localized,
    #[serde(rename = "securityStatus")]
    security_status: f64,
}

#[derive(Debug, Deserialize)]
struct CategoryRow {
    #[serde(rename = "categoryID")]
    category_id: i32,
    #[serde(default)]
    name: Localized,
    #[serde(default)]
    published: bool,
}

#[derive(Debug, Deserialize)]
struct RegionRow {
    #[serde(rename = "regionID")]
    region_id: i32,
    #[serde(default)]
    name: Localized,
}

#[derive(Debug, Deserialize)]
struct ConstellationRow {
    #[serde(rename = "constellationID")]
    constellation_id: i32,
    #[serde(rename = "regionID")]
    region_id: i32,
    #[serde(default)]
    name: Localized,
}

#[derive(Debug, Deserialize)]
struct FactionRow {
    #[serde(rename = "factionID")]
    faction_id: i32,
    #[serde(default)]
    name: Localized,
}

#[derive(Debug, Deserialize)]
struct TypeDogmaRow {
    #[serde(rename = "typeID")]
    type_id: i32,
    #[serde(rename = "dogmaAttributes", default)]
    attributes: Vec<DogmaAttribute>,
}

#[derive(Debug, Deserialize)]
struct DogmaAttribute {
    #[serde(rename = "attributeID")]
    attribute_id: i32,
    value: f64,
}

/// Dogma attribute pairs (required skill, its level): requiredSkill1..6.
const REQUIRED_SKILLS: [(i32, i32); 6] = [
    (182, 277),
    (183, 278),
    (184, 279),
    (1285, 1286),
    (1289, 1287),
    (1290, 1288),
];

impl TypeDogmaRow {
    /// The skills this type needs, as (skill, level), one entry per skill.
    fn required_skills(&self) -> Vec<(i32, i16)> {
        let attr = |id: i32| {
            self.attributes
                .iter()
                .find(|a| a.attribute_id == id)
                .map(|a| a.value)
        };
        let mut out: Vec<(i32, i16)> = Vec::new();
        for (skill_attr, level_attr) in REQUIRED_SKILLS {
            let Some(skill) = attr(skill_attr).map(|v| v as i32).filter(|v| *v > 0) else {
                continue;
            };
            let level = attr(level_attr).unwrap_or(1.0).clamp(0.0, 5.0) as i16;
            match out.iter_mut().find(|(s, _)| *s == skill) {
                Some(existing) => existing.1 = existing.1.max(level),
                None => out.push((skill, level)),
            }
        }
        out
    }
}

pub struct SdeUpdater {
    http: Client,
    db: PgPool,
}

impl SdeUpdater {
    pub fn new(http: Client, db: PgPool) -> Self {
        Self { http, db }
    }

    /// Imports the SDE when CCP has published a new release.
    ///
    /// All tables are replaced inside one transaction, and `sde_meta.release` is only advanced
    /// in that same transaction. If any download or parse fails, nothing changes and the next
    /// run retries the same release.
    pub async fn sync_if_outdated(&self) -> Result<bool, SdeError> {
        let index: SdeIndex = self
            .http
            .get(SDE_INDEX_URL)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;

        let local_release: Option<String> =
            sqlx::query_scalar("SELECT release FROM sde_meta WHERE id = 1")
                .fetch_optional(&self.db)
                .await?;

        if local_release.as_deref() == Some(index.release.as_str()) {
            tracing::info!(release = %index.release, "SDE is already up to date");
            return Ok(false);
        }

        tracing::info!(
            old = ?local_release,
            new = %index.release,
            build = ?index.build_number,
            "New CCP SDE release detected; importing"
        );

        let mut tx = self.db.begin().await?;

        let categories = self
            .import_table::<CategoryRow>(
                &mut tx,
                &index,
                "categories",
                "DELETE FROM sde_categories",
                insert_categories,
            )
            .await?;
        let groups = self
            .import_table::<GroupRow>(
                &mut tx,
                &index,
                "groups",
                "DELETE FROM sde_groups",
                insert_groups,
            )
            .await?;
        let types = self
            .import_table::<TypeRow>(
                &mut tx,
                &index,
                "types",
                "DELETE FROM sde_types",
                insert_types,
            )
            .await?;
        let systems = self
            .import_table::<SolarSystemRow>(
                &mut tx,
                &index,
                "mapSolarSystems",
                "DELETE FROM sde_solar_systems",
                insert_systems,
            )
            .await?;
        let constellations = self
            .import_table::<ConstellationRow>(
                &mut tx,
                &index,
                "mapConstellations",
                "DELETE FROM sde_constellations",
                insert_constellations,
            )
            .await?;
        let regions = self
            .import_table::<RegionRow>(
                &mut tx,
                &index,
                "mapRegions",
                "DELETE FROM sde_regions",
                insert_regions,
            )
            .await?;
        let type_dogma = self
            .import_table::<TypeDogmaRow>(
                &mut tx,
                &index,
                "typeDogma",
                "DELETE FROM sde_type_skills",
                insert_type_skills,
            )
            .await?;
        let factions = self
            .import_table::<FactionRow>(
                &mut tx,
                &index,
                "factions",
                "DELETE FROM sde_factions",
                insert_factions,
            )
            .await?;

        sqlx::query(
            "INSERT INTO sde_meta (id, release, build_number, source_url, updated_at)
             VALUES (1, $1, $2, $3, NOW())
             ON CONFLICT (id) DO UPDATE SET
                 release = EXCLUDED.release,
                 build_number = EXCLUDED.build_number,
                 source_url = EXCLUDED.source_url,
                 updated_at = NOW()",
        )
        .bind(&index.release)
        .bind(index.build_number)
        .bind(SDE_INDEX_URL)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        tracing::info!(
            release = %index.release,
            categories, groups, types, type_dogma, systems, constellations, regions, factions,
            "SDE import committed"
        );
        Ok(true)
    }

    /// Streams one JSONL table, clears the target table, and batch-inserts every record.
    async fn import_table<R: DeserializeOwned>(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        index: &SdeIndex,
        table: &'static str,
        clear_sql: &'static str,
        insert: for<'a> fn(
            &'a [R],
        )
            -> sqlx::query::Query<'a, Postgres, sqlx::postgres::PgArguments>,
    ) -> Result<usize, SdeError> {
        let url = index.jsonl_url(table)?;
        let mut res = self.http.get(url).send().await?.error_for_status()?;

        sqlx::query(clear_sql).execute(&mut **tx).await?;

        let mut pending = Vec::with_capacity(BATCH_SIZE);
        let mut buf: Vec<u8> = Vec::new();
        let mut line_no = 0usize;
        let mut total = 0usize;

        // Stream the body chunk by chunk so large tables never sit fully in memory.
        loop {
            let chunk = res.chunk().await?;
            let done = chunk.is_none();
            if let Some(bytes) = chunk {
                buf.extend_from_slice(&bytes);
            }

            let mut start = 0;
            while let Some(pos) = buf[start..].iter().position(|&b| b == b'\n') {
                let line = &buf[start..start + pos];
                start += pos + 1;
                line_no += 1;
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let row: R =
                    serde_json::from_slice(line).map_err(|source| SdeError::BadRecord {
                        table,
                        line: line_no,
                        source,
                    })?;
                pending.push(row);
                if pending.len() >= BATCH_SIZE {
                    insert(&pending).execute(&mut **tx).await?;
                    total += pending.len();
                    pending.clear();
                }
            }
            buf.drain(..start);

            if done {
                // Final line without a trailing newline.
                if !buf.iter().all(u8::is_ascii_whitespace) {
                    line_no += 1;
                    let row: R =
                        serde_json::from_slice(&buf).map_err(|source| SdeError::BadRecord {
                            table,
                            line: line_no,
                            source,
                        })?;
                    pending.push(row);
                }
                break;
            }
        }

        if !pending.is_empty() {
            insert(&pending).execute(&mut **tx).await?;
            total += pending.len();
        }

        if total == 0 {
            return Err(SdeError::EmptyTable(table));
        }
        Ok(total)
    }
}

fn insert_groups(
    rows: &[GroupRow],
) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    sqlx::query(
        "INSERT INTO sde_groups (group_id, category_id, name, published)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::text[], $4::bool[])",
    )
    .bind(rows.iter().map(|r| r.group_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.category_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| english(&r.name)).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.published).collect::<Vec<_>>())
}

fn insert_types(rows: &[TypeRow]) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    sqlx::query(
        "INSERT INTO sde_types (type_id, group_id, name, volume, published)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::text[], $4::float8[], $5::bool[])",
    )
    .bind(rows.iter().map(|r| r.type_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.group_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| english(&r.name)).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.volume).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.published).collect::<Vec<_>>())
}

fn insert_type_skills(
    rows: &[TypeDogmaRow],
) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    let (mut types, mut skills, mut levels) = (Vec::new(), Vec::new(), Vec::new());
    for row in rows {
        for (skill, level) in row.required_skills() {
            types.push(row.type_id);
            skills.push(skill);
            levels.push(level);
        }
    }
    sqlx::query(
        "INSERT INTO sde_type_skills (type_id, skill_id, level)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::int2[])
         ON CONFLICT DO NOTHING",
    )
    .bind(types)
    .bind(skills)
    .bind(levels)
}

fn insert_systems(
    rows: &[SolarSystemRow],
) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    sqlx::query(
        "INSERT INTO sde_solar_systems (solar_system_id, constellation_id, region_id, name, security)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::int[], $4::text[], $5::real[])",
    )
    .bind(rows.iter().map(|r| r.solar_system_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.constellation_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.region_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| english(&r.name)).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.security_status as f32).collect::<Vec<_>>())
}

fn insert_categories(
    rows: &[CategoryRow],
) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    sqlx::query(
        "INSERT INTO sde_categories (category_id, name, published)
         SELECT * FROM UNNEST($1::int[], $2::text[], $3::bool[])",
    )
    .bind(rows.iter().map(|r| r.category_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| english(&r.name)).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.published).collect::<Vec<_>>())
}

fn insert_regions(
    rows: &[RegionRow],
) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    sqlx::query(
        "INSERT INTO sde_regions (region_id, name) SELECT * FROM UNNEST($1::int[], $2::text[])",
    )
    .bind(rows.iter().map(|r| r.region_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| english(&r.name)).collect::<Vec<_>>())
}

fn insert_constellations(
    rows: &[ConstellationRow],
) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    sqlx::query(
        "INSERT INTO sde_constellations (constellation_id, region_id, name)
         SELECT * FROM UNNEST($1::int[], $2::int[], $3::text[])",
    )
    .bind(rows.iter().map(|r| r.constellation_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| r.region_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| english(&r.name)).collect::<Vec<_>>())
}

fn insert_factions(
    rows: &[FactionRow],
) -> sqlx::query::Query<'_, Postgres, sqlx::postgres::PgArguments> {
    sqlx::query(
        "INSERT INTO sde_factions (faction_id, name) SELECT * FROM UNNEST($1::int[], $2::text[])",
    )
    .bind(rows.iter().map(|r| r.faction_id).collect::<Vec<_>>())
    .bind(rows.iter().map(|r| english(&r.name)).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_documented_record_shapes() {
        let t: TypeRow = serde_json::from_str(
            r#"{"typeID":587,"groupID":25,"marketGroupID":64,"published":true,"volume":27289,
                "name":{"de":"Rifter","en":"Rifter"},"description":{"en":"x"}}"#,
        )
        .unwrap();
        assert_eq!(
            (t.type_id, t.group_id, english(&t.name)),
            (587, 25, "Rifter".into())
        );
        assert!(t.published);

        let g: GroupRow = serde_json::from_str(
            r##"{"groupID":0,"anchorable":false,"categoryID":0,"name":{"en":"#System"},"published":false}"##,
        )
        .unwrap();
        assert_eq!((g.group_id, g.category_id, g.published), (0, 0, false));

        let s: SolarSystemRow = serde_json::from_str(
            r#"{"solarSystemID":30000001,"constellationID":20000001,"regionID":10000001,
                "name":{"en":"Tanoo"},"securityStatus":0.858324,"planetIDs":[1]}"#,
        )
        .unwrap();
        assert_eq!(english(&s.name), "Tanoo");
        assert_eq!(s.region_id, 10000001);

        let c: ConstellationRow = serde_json::from_str(
            r#"{"constellationID":20000020,"factionID":500001,"name":{"en":"Kimotoro","ja":"x"},
                "regionID":10000002,"solarSystemIDs":[30000142]}"#,
        )
        .unwrap();
        assert_eq!(
            (c.constellation_id, c.region_id, english(&c.name)),
            (20000020, 10000002, "Kimotoro".into())
        );

        let r: RegionRow = serde_json::from_str(
            r#"{"regionID":10000002,"constellationIDs":[1],"name":{"en":"The Forge"}}"#,
        )
        .unwrap();
        assert_eq!(english(&r.name), "The Forge");

        let f: FactionRow = serde_json::from_str(
            r#"{"factionID":500001,"corporationID":1000035,"name":{"en":"Caldari State"}}"#,
        )
        .unwrap();
        assert_eq!(
            (f.faction_id, english(&f.name)),
            (500001, "Caldari State".into())
        );

        let d: TypeDogmaRow = serde_json::from_str(
            r#"{"typeID":587,"dogmaAttributes":[{"attributeID":182,"value":3329},
                {"attributeID":277,"value":1},{"attributeID":183,"value":3300},
                {"attributeID":278,"value":2},{"attributeID":9,"value":350}],
                "dogmaEffects":[{"effectID":1,"isDefault":false}]}"#,
        )
        .unwrap();
        assert_eq!(d.required_skills(), vec![(3329, 1), (3300, 2)]);
        let none: TypeDogmaRow = serde_json::from_str(r#"{"typeID":34}"#).unwrap();
        assert!(none.required_skills().is_empty());

        let cat: CategoryRow = serde_json::from_str(
            r#"{"categoryID":6,"iconID":1,"name":{"en":"Ship"},"published":true}"#,
        )
        .unwrap();
        assert_eq!(
            (cat.category_id, english(&cat.name), cat.published),
            (6, "Ship".into(), true)
        );
    }
}
