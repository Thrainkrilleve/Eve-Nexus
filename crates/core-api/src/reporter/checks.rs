// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! The detection checks. **Not included in this repository.**
//!
//! The rules that turn wallet, contract, contact, mail, kill and history rows into findings are
//! kept private, so the people they look for can't read how to avoid them. This file keeps the
//! shared types and helpers the rest of the background-check engine uses, and the three entry
//! points return no findings. Everything else (lists, blacklist, report building, alerts, HR)
//! works as normal; reports simply stay empty until checks are added.
//!
//! To add your own checks, implement [`character_checks`] and [`account_checks`]: each finding
//! needs a stable `dedup_key` so repeated runs are idempotent, and a matching rule in
//! `reporter_patterns` to reach the report.

// Helpers and constants below are used by the private checks.
#![allow(dead_code, unused_imports)]

use super::{
    Config, HIGH, LOW, MEDIUM, is_npc, is_player_character,
    lists::{EntityLists, HostileHit},
};
use chrono::{DateTime, Duration, Utc};
use esi_engine::names::NameResolver;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use uuid::Uuid;

pub const JOURNAL_TABLE: &str = "wallet_journal";
pub const CONTRACT_TABLE: &str = "character_contracts";
pub const CONTACT_TABLE: &str = "character_contacts";
pub const MAIL_TABLE: &str = "character_mail";
pub const HISTORY_TABLE: &str = "corp_history";
pub const HEALTH_TABLE: &str = "character_snapshots";
pub const MEMBER_TABLE: &str = "characters";
pub const LOOKUP_TABLE: &str = "reporter_lookups";
pub const KILL_TABLE: &str = "killmails";

const TRANSFER_REF_TYPES: [&str; 2] = ["player_donation", "player_trading"];
/// Contracts change status in place, so recent ones are re-read every run.
const CONTRACT_RESCAN_DAYS: i64 = 30;
const OPEN_STATUSES: [&str; 2] = ["outstanding", "in_progress"];
/// Kills and pilots listed per finding.
const KEEP: usize = 10;

pub const SHARED: &str = "shared_watched_contact";
pub const SINGLE: &str = "watched_contact_single";

/// Account checks whose findings describe the present: rebuilt every run.
pub const CURRENT_ONLY: &[&str] = &[
    "hostile_standings",
    "hostile_membership",
    "audit_health",
    "fresh_character",
    "shared_corp_history",
    "counterparty_corp_cluster",
    "awox_kill",
    "hostile_fleet",
];

/// What a check returns; the runner stores it.
#[derive(Debug, Clone)]
pub struct Finding {
    pub check_name: &'static str,
    pub account_id: Uuid,
    pub character_id: Option<i64>,
    pub subject_id: Option<i64>,
    pub severity: i16,
    pub evidence: Value,
    pub dedup_key: String,
}

// ---------------------------------------------------------------------------
// Evidence and keys
// ---------------------------------------------------------------------------

pub fn iso(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn parse_time(s: Option<&str>) -> Option<DateTime<Utc>> {
    s.and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
}

/// The one evidence shape every finding uses. `extra` holds check-specific detail and must not
/// reuse the core keys. Whether the subject is on Sovrel is deliberately not stored.
#[allow(clippy::too_many_arguments)]
pub fn make_evidence(
    subject_id: Option<i64>,
    subject_name: &str,
    source_table: &str,
    source_ids: &[i64],
    amount: Option<f64>,
    count: Option<usize>,
    window: (Option<DateTime<Utc>>, Option<DateTime<Utc>>),
    extra: Value,
) -> Value {
    let ids: BTreeSet<i64> = source_ids.iter().copied().collect();
    let mut ev = json!({
        "v": 1,
        "subject": { "id": subject_id, "name": subject_name },
        "amount": amount,
        "count": count.unwrap_or(ids.len()),
        "window": { "start": window.0.map(iso), "end": window.1.map(iso) },
        "source": { "table": source_table, "ids": ids.into_iter().collect::<Vec<_>>() },
    });
    if let (Some(base), Value::Object(extra)) = (ev.as_object_mut(), extra) {
        for (k, v) in extra {
            debug_assert!(!base.contains_key(&k), "extra evidence reuses core key {k}");
            base.insert(k, v);
        }
    }
    ev
}

/// Stable key for a finding: check + character + sorted source row IDs.
pub fn dedup_key(check: &str, character: Option<i64>, table: &str, ids: &[i64]) -> String {
    let ids: BTreeSet<i64> = ids.iter().copied().collect();
    let ids: Vec<String> = ids.iter().map(i64::to_string).collect();
    let raw = format!(
        "{check}|{}|{table}|{}",
        character.unwrap_or(0),
        ids.join(",")
    );
    hex::encode(Sha256::digest(raw.as_bytes()))
}

/// Key for a finding about an account's relationship with one subject; ignores source rows,
/// so it stays the same finding as characters add or drop the contact.
pub fn subject_key(check: &str, account: Uuid, subject: i64) -> String {
    hex::encode(Sha256::digest(
        format!("{check}|account:{account}|subject:{subject}").as_bytes(),
    ))
}

/// Medium for a large *donation*. A large contract payment or trade is usually a sale. A hostile
/// party is recorded (and badged) but doesn't raise this finding: the report collects dealings
/// with hostile groups into one item instead.
pub fn isk_severity(ref_type: &str, amount: f64, medium_at: f64) -> i16 {
    if ref_type == "player_donation" && amount.abs() >= medium_at {
        MEDIUM
    } else {
        LOW
    }
}

/// Groups date-ordered rows into clusters: every window [t, t + window] starting at a row is
/// tested with `qualifies`; qualifying windows that overlap are merged.
pub fn windows<T: Clone + PartialEq>(
    rows: &[T],
    date: impl Fn(&T) -> DateTime<Utc>,
    window: Duration,
    qualifies: impl Fn(&[T]) -> bool,
) -> Vec<Vec<T>> {
    let mut clusters = Vec::new();
    let mut current: Vec<T> = Vec::new();
    let mut current_end: Option<DateTime<Utc>> = None;
    for (i, start) in rows.iter().enumerate() {
        let in_window: Vec<T> = rows[i..]
            .iter()
            .filter(|r| date(r) - date(start) <= window)
            .cloned()
            .collect();
        if !qualifies(&in_window) {
            continue;
        }
        if !current.is_empty() && current_end.is_some_and(|end| date(start) <= end) {
            for r in in_window {
                if !current.contains(&r) {
                    current.push(r);
                }
            }
        } else {
            if !current.is_empty() {
                clusters.push(std::mem::take(&mut current));
            }
            current = in_window;
        }
        current_end = current.iter().map(&date).max();
    }
    if !current.is_empty() {
        clusters.push(current);
    }
    clusters
}

fn hostile_flag(hit: &Option<HostileHit>) -> Value {
    hit.as_ref().map(HostileHit::flag).unwrap_or(Value::Null)
}

fn flat_hostile(hit: &HostileHit) -> Value {
    json!({
        "hostile_via": hit.via.as_str(),
        "hostile_source": hit.hit.source,
        "hostile_entity_id": hit.entity_id,
    })
}

fn merge(mut a: Value, b: Value) -> Value {
    if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
        a.extend(b);
    }
    a
}

// ---------------------------------------------------------------------------
// Context
// ---------------------------------------------------------------------------

/// Everything the checks need for one account, with caches for owners and names.
pub struct Ctx<'a> {
    pub db: &'a PgPool,
    pub resolver: &'a NameResolver,
    pub config: &'a Config,
    pub lists: &'a EntityLists,
    pub account: Uuid,
    pub applicant: bool,
    pub now: DateTime<Utc>,
    /// The account's characters: id → name.
    pub own: BTreeMap<i64, String>,
    owners: HashMap<i64, Option<Uuid>>,
    names: HashMap<i64, (String, Option<String>)>,
}

impl<'a> Ctx<'a> {
    pub async fn new(
        db: &'a PgPool,
        resolver: &'a NameResolver,
        config: &'a Config,
        lists: &'a EntityLists,
        account: Uuid,
    ) -> Result<Ctx<'a>, sqlx::Error> {
        let own: Vec<(i64, String)> = sqlx::query_as(
            "SELECT character_id, character_name FROM characters WHERE account_id = $1
             ORDER BY character_name",
        )
        .bind(account)
        .fetch_all(db)
        .await?;
        Ok(Ctx {
            db,
            resolver,
            config,
            lists,
            account,
            applicant: super::is_applicant(db, account).await?,
            now: Utc::now(),
            owners: own.iter().map(|(i, _)| (*i, Some(account))).collect(),
            own: own.into_iter().collect(),
            names: HashMap::new(),
        })
    }

    fn db(&self) -> &PgPool {
        self.db
    }

    /// EVE character ID → the account that owns it, for those on Sovrel.
    pub async fn owners(
        &mut self,
        ids: impl IntoIterator<Item = i64>,
    ) -> Result<HashMap<i64, Uuid>, sqlx::Error> {
        let ids: BTreeSet<i64> = ids.into_iter().collect();
        let wanted: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|i| !self.owners.contains_key(i))
            .collect();
        if !wanted.is_empty() {
            let rows: Vec<(i64, Uuid)> = sqlx::query_as(
                "SELECT character_id, account_id FROM characters WHERE character_id = ANY($1)",
            )
            .bind(&wanted)
            .fetch_all(self.db())
            .await?;
            for w in &wanted {
                self.owners.insert(*w, None);
            }
            for (c, a) in rows {
                self.owners.insert(c, Some(a));
            }
        }
        Ok(ids
            .into_iter()
            .filter_map(|i| self.owners.get(&i).copied().flatten().map(|a| (i, a)))
            .collect())
    }

    /// Names and categories for EVE IDs: Sovrel's characters, cached names, then ESI.
    pub async fn names(
        &mut self,
        ids: impl IntoIterator<Item = i64>,
    ) -> HashMap<i64, (String, Option<String>)> {
        let ids: BTreeSet<i64> = ids.into_iter().filter(|i| *i > 0).collect();
        let wanted: Vec<i64> = ids
            .iter()
            .copied()
            .filter(|i| !self.names.contains_key(i))
            .collect();
        if !wanted.is_empty() {
            let known: Vec<(i64, String, String)> = sqlx::query_as(
                "SELECT character_id, character_name, 'character' FROM characters
                 WHERE character_id = ANY($1)
                 UNION ALL
                 SELECT id, name, category FROM eve_entity_names
                 WHERE id = ANY($1) AND name IS NOT NULL",
            )
            .bind(&wanted)
            .fetch_all(self.db())
            .await
            .unwrap_or_default();
            for (i, n, c) in known {
                self.names.entry(i).or_insert((n, Some(c)));
            }
            let missing: Vec<i64> = wanted
                .iter()
                .copied()
                .filter(|i| !self.names.contains_key(i))
                .collect();
            if !missing.is_empty()
                && let Ok(found) = self.resolver.resolve(&missing).await
            {
                for (i, e) in found {
                    self.names.insert(i, (e.name, Some(e.category)));
                }
            }
        }
        ids.into_iter()
            .filter_map(|i| self.names.get(&i).cloned().map(|n| (i, n)))
            .collect()
    }

    pub fn name_of(&self, id: i64) -> String {
        self.names
            .get(&id)
            .map(|n| n.0.clone())
            .unwrap_or_else(|| id.to_string())
    }

    fn category(&self, id: i64) -> Option<&str> {
        self.names.get(&id).and_then(|n| n.1.as_deref())
    }

    fn finding(
        &self,
        check: &'static str,
        character: Option<i64>,
        subject: Option<i64>,
        severity: i16,
        evidence: Value,
        key: String,
    ) -> Finding {
        Finding {
            check_name: check,
            account_id: self.account,
            character_id: character,
            subject_id: subject,
            severity,
            evidence,
            dedup_key: key,
        }
    }
}

/// How far one character has been checked, and how far its data goes now.
#[derive(Debug, Clone, Default)]
pub struct Checkpoint {
    pub character_id: i64,
    pub since_ref: i64,
    pub ref_high: i64,
    pub since_mail: i64,
    pub mail_high: i64,
    pub last_run: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// Entry points (no checks in the public build)
// ---------------------------------------------------------------------------

/// Checks for one character, reading rows newer than its checkpoint.
pub async fn character_checks(
    _ctx: &mut Ctx<'_>,
    _cp: &Checkpoint,
) -> Result<Vec<Finding>, sqlx::Error> {
    Ok(Vec::new())
}

/// Checks that compare an account's characters with each other.
pub async fn account_checks(_ctx: &mut Ctx<'_>) -> Result<Vec<Finding>, sqlx::Error> {
    Ok(Vec::new())
}

/// Findings that a newer finding of this run replaces: (check name, subject).
pub fn superseded(_findings: &[Finding]) -> Vec<(&'static str, i64)> {
    Vec::new()
}

/// One corporation stay from a character's public history.
#[derive(Clone, Debug, PartialEq)]
pub struct Stay {
    pub corporation_id: i64,
    pub start: DateTime<Utc>,
}

/// A character's corporation history, oldest first (from its daily public read).
pub async fn corp_history(db: &PgPool, character: i64) -> Result<Vec<Stay>, sqlx::Error> {
    let rows: Vec<(i64, DateTime<Utc>)> = sqlx::query_as(
        "SELECT (h->>'corporation_id')::bigint, (h->>'start_date')::timestamptz
         FROM character_snapshots s, jsonb_array_elements(COALESCE(s.data->'history', '[]')) h
         WHERE s.character_id = $1 AND s.section = 'public'
         ORDER BY 2, 1",
    )
    .bind(character)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(c, s)| Stay {
            corporation_id: c,
            start: s,
        })
        .collect())
}
