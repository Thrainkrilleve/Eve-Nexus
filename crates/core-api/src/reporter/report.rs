// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! An account's report, built from its stored findings (Reporter's `engine/report.py` and
//! `engine/patterns.py`).
//!
//! Nothing here calls ESI. Whether a character is on Sovrel, and whose it is, is decided when the
//! report is built, not when the finding was written.
//!
//! - **Patterns** are data (`reporter_patterns`): `requires` and `boosted_by` name checks,
//!   optionally `@medium` / `@high` (minimum severity), `@hostile` (the party was hostile) or
//!   `@blacklist` (hostile because it's on a blacklist). Each booster counts once per group.
//! - **Score** → band: 80+ high "very likely", 60+ high "likely", 40+ medium "possibly".

use super::{
    Config, HIGH, LOW, MEDIUM,
    blacklist::{ENTRY_COLS, Entry, is_blacklist_source},
    checks::parse_time,
    describe::{self, Parts, Vars, hostile_entity, hostile_source},
};
use chrono::{DateTime, Duration, Utc};
use regex::Regex;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::LazyLock,
};
use uuid::Uuid;

/// Checks whose subject is a counterparty (by definition not this account). If it is added to
/// the account later, the finding means nothing and is hidden (not deleted).
pub const COUNTERPARTY_CHECKS: &[&str] = &[
    "isk_with_unregistered",
    "contract_with_unregistered",
    "shared_watched_contact",
    "watched_contact_single",
    "fresh_character",
    "shared_corp_history",
    "awox_kill",
    "hostile_standings",
    "hostile_mail",
];

const COUNTERPARTY: &[&str] = &[
    "isk_with_unregistered",
    "contract_with_unregistered",
    "shared_watched_contact",
    "watched_contact_single",
    "fresh_character",
    "shared_corp_history",
];
const SUBJECT: &[&str] = &["hostile_standings", "hostile_mail"];
const OWN_GROUP_CHECKS: &[&str] = &[
    "hostile_mail",
    "hostile_standings",
    "isk_with_unregistered",
    "contract_with_unregistered",
    "hostile_fleet",
];
/// Findings that describe the present, not a past event: their age never matters.
const CURRENT_STATE: &[&str] = &[
    "shared_watched_contact",
    "watched_contact_single",
    "hostile_standings",
    "hostile_membership",
    "audit_health",
    "fresh_character",
    "shared_corp_history",
    "counterparty_corp_cluster",
];

/// A stored finding, with its character's name.
#[derive(sqlx::FromRow, Serialize, Clone, Debug)]
pub struct Stored {
    pub id: i64,
    pub check_name: String,
    pub character_id: Option<i64>,
    pub character_name: Option<String>,
    pub subject_id: Option<i64>,
    pub severity: i16,
    pub evidence: Value,
    pub first_seen: DateTime<Utc>,
    pub last_seen: DateTime<Utc>,
    pub status: String,
    pub status_note: String,
    pub status_changed_at: Option<DateTime<Utc>>,
}

pub const STORED_SELECT: &str = "SELECT f.id, f.check_name, f.character_id, c.character_name,
        f.subject_id, f.severity, f.evidence, f.first_seen, f.last_seen, f.status,
        f.status_note, f.status_changed_at
     FROM reporter_findings f LEFT JOIN characters c ON c.character_id = f.character_id";

/// When the activity behind a finding last happened (None for current state).
pub fn activity_time(f: &Stored) -> Option<DateTime<Utc>> {
    if CURRENT_STATE.contains(&f.check_name.as_str()) {
        return None;
    }
    let w = &f.evidence["window"];
    parse_time(w["end"].as_str().or(w["start"].as_str())).or(Some(f.first_seen))
}

#[derive(sqlx::FromRow, Serialize, Clone, Debug)]
pub struct Pattern {
    pub key: String,
    pub enabled: bool,
    pub requires: Value,
    pub boosted_by: Value,
    pub group_by: String,
    pub relation: String,
    pub base_score: i16,
    pub templates: Value,
    pub ask: String,
    pub clears_if: String,
    pub position: i16,
}

impl Pattern {
    pub fn requires(&self) -> Vec<String> {
        serde_json::from_value(self.requires.clone()).unwrap_or_default()
    }
    pub fn boosters(&self) -> Vec<(String, i64)> {
        self.boosted_by
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.clone(), v.as_i64().unwrap_or(0)))
            .collect()
    }
    fn templates(&self) -> Vec<String> {
        serde_json::from_value(self.templates.clone()).unwrap_or_default()
    }
    fn requires_check(&self, check: &str) -> bool {
        self.requires().iter().any(|s| spec_check(s) == check)
    }
}

pub async fn patterns(db: &PgPool, enabled_only: bool) -> Result<Vec<Pattern>, sqlx::Error> {
    sqlx::query_as(
        "SELECT key, enabled, requires, boosted_by, group_by, relation, base_score, templates,
                ask, clears_if, position
         FROM reporter_patterns WHERE enabled OR NOT $1 ORDER BY position, key",
    )
    .bind(enabled_only)
    .fetch_all(db)
    .await
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Band {
    pub severity: &'static str,
    pub confidence: &'static str,
}

const BANDS: [(i64, Band); 3] = [
    (
        80,
        Band {
            severity: "high",
            confidence: "very likely",
        },
    ),
    (
        60,
        Band {
            severity: "high",
            confidence: "likely",
        },
    ),
    (
        40,
        Band {
            severity: "medium",
            confidence: "possibly",
        },
    ),
];

pub fn band(score: i64) -> Option<Band> {
    BANDS.iter().find(|(f, _)| score >= *f).map(|(_, b)| *b)
}

fn spec_check(spec: &str) -> &str {
    spec.split('@').next().unwrap_or(spec)
}

pub fn matches(spec: &str, f: &Stored) -> bool {
    let (check, level) = spec.split_once('@').unwrap_or((spec, ""));
    if f.check_name != check {
        return false;
    }
    match level.to_lowercase().as_str() {
        "hostile" => hostile_source(f).is_some(),
        "blacklist" => hostile_source(f).is_some_and(|s| is_blacklist_source(&s)),
        "high" => f.severity >= HIGH,
        "medium" => f.severity >= MEDIUM,
        _ => f.severity >= LOW,
    }
}

/// Base score plus each booster present once; None if a requirement is missing.
pub fn score(p: &Pattern, group: &[&Stored]) -> Option<i64> {
    let requires = p.requires();
    if !requires
        .iter()
        .all(|spec| group.iter().any(|f| matches(spec, f)))
    {
        return None;
    }
    Some(boosted(p, group))
}

fn boosted(p: &Pattern, group: &[&Stored]) -> i64 {
    let extra: i64 = p
        .boosters()
        .iter()
        .filter(|(spec, _)| group.iter().any(|f| matches(spec, f)))
        .map(|(_, n)| n)
        .sum();
    (p.base_score as i64 + extra).min(100)
}

/// Who a character is relative to the account, now.
#[derive(Clone, Debug)]
pub struct Relation {
    pub kind: &'static str,
    pub other_account: Option<Uuid>,
    pub other_name: String,
}

pub async fn relations(
    db: &PgPool,
    ids: &BTreeSet<i64>,
    account: Uuid,
) -> Result<HashMap<i64, Relation>, sqlx::Error> {
    let ids: Vec<i64> = ids.iter().copied().filter(|i| *i > 0).collect();
    let rows: Vec<(i64, Uuid, Option<String>)> = sqlx::query_as(
        "SELECT c.character_id, c.account_id,
                (SELECT m.character_name FROM characters m
                 WHERE m.account_id = c.account_id AND m.is_main LIMIT 1)
         FROM characters c WHERE c.character_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?;
    let owners: HashMap<i64, (Uuid, Option<String>)> =
        rows.into_iter().map(|(c, a, m)| (c, (a, m))).collect();
    Ok(ids
        .into_iter()
        .map(|i| {
            let r = match owners.get(&i) {
                None => Relation {
                    kind: "none",
                    other_account: None,
                    other_name: String::new(),
                },
                Some((a, _)) if *a == account => Relation {
                    kind: "same",
                    other_account: None,
                    other_name: String::new(),
                },
                Some((a, m)) => Relation {
                    kind: "other",
                    other_account: Some(*a),
                    other_name: m.clone().unwrap_or_else(|| "another account".into()),
                },
            };
            (i, r)
        })
        .collect())
}

#[derive(Serialize, Clone, Debug)]
pub struct EntityRef {
    pub kind: String,
    pub id: i64,
    /// Set when it's a character on another Sovrel account (the page links to it).
    pub account_id: Option<Uuid>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Item {
    pub pattern: String,
    pub severity: &'static str,
    pub confidence: &'static str,
    pub score: i64,
    pub names: Vec<String>,
    pub text: String,
    pub ask: String,
    pub clears: String,
    pub finding_ids: Vec<i64>,
    pub latest: Option<DateTime<Utc>>,
    /// Blacklist entries behind the item (redacted for the viewer by the API).
    pub blacklist: Vec<Entry>,
    /// Names in the text → what they are, for links.
    pub entities: BTreeMap<String, EntityRef>,
    #[serde(skip)]
    band: Band,
    #[serde(skip)]
    vars: Vars,
    #[serde(skip)]
    parts: Parts,
    #[serde(skip)]
    signature: Option<String>,
    #[serde(skip)]
    findings: Vec<Stored>,
    #[serde(skip)]
    p: Pattern,
}

impl Item {
    fn new(p: &Pattern, b: Band, score: i64, names: Vec<String>, group: &[&Stored]) -> Item {
        Item {
            pattern: p.key.clone(),
            severity: b.severity,
            confidence: b.confidence,
            score,
            names,
            text: String::new(),
            ask: String::new(),
            clears: String::new(),
            finding_ids: Vec::new(),
            latest: None,
            blacklist: Vec::new(),
            entities: BTreeMap::new(),
            band: b,
            vars: Vars::new(),
            parts: Vec::new(),
            signature: None,
            findings: group.iter().map(|f| (*f).clone()).collect(),
            p: p.clone(),
        }
    }
    fn finalize(&mut self) {
        let mut ids: Vec<i64> = self.findings.iter().map(|f| f.id).collect();
        ids.sort();
        ids.dedup();
        self.finding_ids = ids;
        self.latest = self.findings.iter().filter_map(activity_time).max();
    }
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Report {
    pub items: Vec<Item>,
    pub background: Vec<Item>,
    pub coverage: Vec<String>,
    /// Findings that didn't reach the report.
    pub raw_only: usize,
    pub applicant: bool,
    /// Members: only this much history counts.
    pub window_days: Option<f64>,
    pub background_days: Option<f64>,
    /// Findings left out for being older than the window.
    pub older: usize,
    pub verdict: String,
}

static FIELD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(\w+)\}").unwrap());

/// `{name}` substitution only (templates are admin-editable). Unknown fields stay as they are.
pub fn safe_format(template: &str, values: &Vars) -> String {
    FIELD
        .replace_all(template, |c: &regex::Captures| {
            values
                .get(&c[1])
                .cloned()
                .unwrap_or_else(|| c[0].to_string())
        })
        .into_owned()
}

/// Same findings, same wording.
fn pick(options: &[String], findings: &[Stored]) -> String {
    if options.is_empty() {
        return String::new();
    }
    let mut ids: Vec<i64> = findings.iter().map(|f| f.id).collect();
    ids.sort();
    let joined = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
    let digest = Sha256::digest(joined.as_bytes());
    options[digest[0] as usize % options.len()].clone()
}

fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let out: String = first.to_uppercase().chain(chars).collect();
    if out.ends_with(['.', '!', '?']) {
        out
    } else {
        out + "."
    }
}

fn render(item: &mut Item) {
    let plural = item.names.len() > 1;
    let mut values = item.vars.clone();
    let pick_word = |a: &str, b: &str| if plural { a.to_string() } else { b.to_string() };
    values.insert("names".into(), describe::join(&item.names));
    values.insert("is".into(), pick_word("are", "is"));
    values.insert("isnt".into(), pick_word("aren't", "isn't"));
    values.insert("obj".into(), pick_word("them", "it"));
    values.insert("it_is".into(), pick_word("they're", "it's"));
    values.insert("obj_is".into(), pick_word("they're", "it's"));
    values.insert("confidence".into(), item.band.confidence.into());
    if plural && let Some(kind) = values.get_mut("kind") {
        *kind = match kind.as_str() {
            "an alt" => "alts".into(),
            "an alt or close associate" => "alts or close associates".into(),
            k => k.into(),
        };
    }
    let header = sentence(&safe_format(
        &pick(&item.p.templates(), &item.findings),
        &values,
    ));
    let obj = values["obj"].clone();
    let subj = if plural { "each" } else { "it" };
    let mut parts = Vec::new();
    let mut previous: Option<&str> = None;
    for (actor, phrase) in &item.parts {
        let mut phrase = phrase.replace("{obj}", &obj).replace("{subj}", subj);
        if !actor.is_empty() && previous != Some(actor.as_str()) {
            phrase = format!("{actor} {phrase}");
        }
        previous = Some(actor.as_str());
        parts.push(phrase);
    }
    let evidence = match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        n => format!("{}, and {}", parts[..n - 1].join(", "), parts[n - 1]),
    };
    item.text = [header, sentence(&evidence)]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    item.ask = sentence(&safe_format(&item.p.ask, &values));
    item.clears = sentence(&safe_format(&item.p.clears_if, &values));
}

fn coverage(findings: &[Stored]) -> Vec<String> {
    let mut notes = Vec::new();
    for f in findings.iter().filter(|f| f.check_name == "audit_health") {
        let name = describe::subject_name(f);
        let ev = &f.evidence;
        if ev["missing"].as_bool().unwrap_or(false) {
            notes.push(format!(
                "{name} has no working ESI token, so recent private data was not checked."
            ));
            continue;
        }
        let mut problems: Vec<String> = ev["stale"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, h)| match h.as_f64() {
                None => format!("{k} never updated"),
                Some(h) => format!("{k} last updated {} ago", describe::duration(h * 3600.0)),
            })
            .collect();
        let off: Vec<String> = ev["off"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_string))
            .collect();
        if !off.is_empty() {
            problems.push(format!("{} not shared by the pilot", describe::join(&off)));
        }
        if !problems.is_empty() {
            notes.push(format!("{name}: {}.", describe::join(&problems)));
        }
    }
    notes
}

/// The account's findings that count: status "new", minus counterparty findings whose subject
/// is now one of its own characters.
pub async fn visible_findings(db: &PgPool, account: Uuid) -> Result<Vec<Stored>, sqlx::Error> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{STORED_SELECT}
         WHERE f.account_id = $1 AND f.status = 'new'
           AND NOT (f.check_name = ANY($2) AND EXISTS (
               SELECT 1 FROM characters o WHERE o.account_id = $1
                   AND o.character_id = f.subject_id))
         ORDER BY f.id"
    )))
    .bind(account)
    .bind(COUNTERPARTY_CHECKS)
    .fetch_all(db)
    .await
}

pub async fn build(
    db: &PgPool,
    config: &Config,
    account: Uuid,
    window_days: Option<f64>,
) -> Result<Report, sqlx::Error> {
    let all = visible_findings(db, account).await?;
    let applicant = super::is_applicant(db, account).await?;
    // Applicants are vetted on everything; members on recent activity.
    let window =
        (!applicant).then(|| window_days.unwrap_or(config.threshold("member_report_days")));
    let cutoff = window.map(|d| Utc::now() - Duration::seconds((d * 86_400.0) as i64));
    let (findings, older): (Vec<Stored>, usize) = match cutoff {
        None => (all, 0),
        Some(c) => {
            let total = all.len();
            let recent: Vec<Stored> = all
                .into_iter()
                .filter(|f| activity_time(f).unwrap_or(c) >= c)
                .collect();
            let older = total - recent.len();
            (recent, older)
        }
    };
    let own_names: HashMap<i64, String> = sqlx::query_as::<_, (i64, String)>(
        "SELECT character_id, character_name FROM characters WHERE account_id = $1",
    )
    .bind(account)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();

    // Who every character mentioned is, as of now.
    let mut char_ids: BTreeSet<i64> = BTreeSet::new();
    for f in &findings {
        if COUNTERPARTY.contains(&f.check_name.as_str()) {
            char_ids.extend(f.subject_id);
        }
        let key = match f.check_name.as_str() {
            "donor_burst" => "payers",
            "liquidation_then_outflow" => "outflows",
            "counterparty_corp_cluster" => "members",
            _ => continue,
        };
        char_ids.extend(
            f.evidence[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["id"].as_i64()),
        );
    }
    let rels = relations(db, &char_ids, account).await?;
    let kind_of: HashMap<i64, &'static str> = rels.iter().map(|(i, r)| (*i, r.kind)).collect();

    // In a hostile group, mail and trades with its members are expected: those findings go to
    // the membership item, not hostile-contact or alt items.
    let own_hostile: HashSet<i64> = findings
        .iter()
        .filter(|f| f.check_name == "hostile_membership")
        .filter_map(|f| f.evidence["hostile_entity_id"].as_i64())
        .collect();
    let own_group: HashSet<i64> = findings
        .iter()
        .filter(|f| {
            OWN_GROUP_CHECKS.contains(&f.check_name.as_str())
                && hostile_entity(f).is_some_and(|e| own_hostile.contains(&e))
        })
        .map(|f| f.id)
        .collect();
    let mut taken: HashSet<i64> = HashSet::new();

    let mut by_counterparty: BTreeMap<i64, Vec<&Stored>> = BTreeMap::new();
    let mut by_subject: BTreeMap<i64, Vec<&Stored>> = BTreeMap::new();
    for f in &findings {
        let check = f.check_name.as_str();
        if COUNTERPARTY.contains(&check) {
            if let Some(s) = f.subject_id
                && kind_of.get(&s).copied() != Some("same")
            {
                by_counterparty.entry(s).or_default().push(f);
            }
        } else if check == "donor_burst" {
            // A burst counts toward each payer who isn't this account.
            for p in f.evidence["payers"].as_array().into_iter().flatten() {
                if let Some(id) = p["id"].as_i64()
                    && matches!(kind_of.get(&id).copied(), Some("none" | "other"))
                {
                    by_counterparty.entry(id).or_default().push(f);
                }
            }
        } else if SUBJECT.contains(&check)
            && let Some(s) = f.subject_id
        {
            by_subject.entry(s).or_default().push(f);
        }
    }

    let cluster_min = config.threshold("corp_cluster_min_characters") as usize;
    let mut items: Vec<Item> = Vec::new();
    let mut used: HashSet<(char, i64)> = HashSet::new();
    for p in patterns(db, true).await? {
        match p.group_by.as_str() {
            "counterparty" => {
                for (sid, group) in &by_counterparty {
                    let group: Vec<&Stored> = group
                        .iter()
                        .copied()
                        .filter(|f| !taken.contains(&f.id) && !own_group.contains(&f.id))
                        .collect();
                    if used.contains(&('c', *sid)) || group.is_empty() {
                        continue;
                    }
                    let rel_kind = rels.get(sid).map(|r| r.kind).unwrap_or("none");
                    if !p.relation.is_empty() && rel_kind != p.relation {
                        continue;
                    }
                    if let Some(item) =
                        counterparty_item(&p, *sid, &group, rels.get(sid), &own_names)
                    {
                        used.insert(('c', *sid));
                        // A burst is shared evidence: every outside payer in it may use it.
                        taken.extend(
                            item.findings
                                .iter()
                                .filter(|f| f.check_name != "donor_burst")
                                .map(|f| f.id),
                        );
                        items.push(item);
                    }
                }
            }
            "subject" => {
                for (sid, group) in &by_subject {
                    let group: Vec<&Stored> = group
                        .iter()
                        .copied()
                        .filter(|f| !taken.contains(&f.id) && !own_group.contains(&f.id))
                        .collect();
                    if used.contains(&('s', *sid)) || group.is_empty() {
                        continue;
                    }
                    if let Some(b) = score(&p, &group).and_then(|s| band(s).map(|b| (s, b))) {
                        let first = group
                            .iter()
                            .find(|f| f.check_name == "hostile_standings")
                            .copied()
                            .unwrap_or(group[0]);
                        let mut item =
                            Item::new(&p, b.1, b.0, vec![describe::subject_name(first)], &group);
                        item.vars
                            .insert("why".into(), describe::hostile_why(&first.evidence));
                        item.parts = describe::hostile_parts(&group);
                        used.insert(('s', *sid));
                        taken.extend(group.iter().map(|f| f.id));
                        items.push(item);
                    }
                }
            }
            "user" => {
                let requires = p.requires();
                let membership = p.requires_check("hostile_membership");
                let mut group: Vec<&Stored> = findings
                    .iter()
                    .filter(|f| {
                        !taken.contains(&f.id)
                            && !own_group.contains(&f.id)
                            && requires.iter().any(|s| matches(s, f))
                    })
                    .collect();
                if membership {
                    // Contact with fellow members of these groups is folded in.
                    let groups: HashSet<i64> = group
                        .iter()
                        .filter(|f| f.check_name == "hostile_membership")
                        .filter_map(|f| f.evidence["hostile_entity_id"].as_i64())
                        .collect();
                    if groups.is_empty() {
                        group.clear();
                    } else {
                        group.extend(findings.iter().filter(|f| {
                            own_group.contains(&f.id)
                                && !taken.contains(&f.id)
                                && hostile_entity(f).is_some_and(|e| groups.contains(&e))
                        }));
                    }
                }
                if group.is_empty() {
                    continue;
                }
                if let Some(item) = user_item(&p, &group) {
                    taken.extend(item.findings.iter().map(|f| f.id));
                    items.push(item);
                }
            }
            _ => {
                for f in &findings {
                    if used.contains(&('f', f.id)) || taken.contains(&f.id) {
                        continue;
                    }
                    if let Some(item) = finding_item(&p, f, &kind_of, cluster_min) {
                        used.insert(('f', f.id));
                        taken.insert(f.id);
                        items.push(item);
                    }
                }
            }
        }
    }

    let mut items = merge(items);
    let who = if applicant {
        "this applicant"
    } else {
        "this member"
    };
    for item in &mut items {
        item.vars.entry("who".into()).or_insert(who.into());
        item.vars
            .entry("Who".into())
            .or_insert_with(|| sentence(who).trim_end_matches('.').to_string());
        item.finalize();
        render(item);
    }
    attach_blacklist(db, &mut items).await?;
    attach_entities(db, &mut items, &own_names, account).await?;
    let order = |s: &str| if s == "high" { 0 } else { 1 };
    items.sort_by(|a, b| {
        order(a.severity)
            .cmp(&order(b.severity))
            .then(b.score.cmp(&a.score))
            .then(match (a.latest, b.latest) {
                (Some(x), Some(y)) => y.cmp(&x),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                _ => std::cmp::Ordering::Equal,
            })
            .then(a.names.cmp(&b.names))
    });
    // Applicants: anything older than applicant_background_days is background.
    let (mut background, mut background_days) = (Vec::new(), None);
    if applicant {
        let d = config.threshold("applicant_background_days");
        background_days = Some(d);
        let old = Utc::now() - Duration::seconds((d * 86_400.0) as i64);
        let (bg, current): (Vec<Item>, Vec<Item>) = items
            .into_iter()
            .partition(|i| i.latest.is_some_and(|l| l < old));
        background = bg;
        items = current;
    }
    let reported: HashSet<i64> = items
        .iter()
        .chain(background.iter())
        .flat_map(|i| i.finding_ids.iter().copied())
        .collect();
    let counts = [
        (
            items.iter().filter(|i| i.severity == "high").count(),
            "high",
        ),
        (
            items.iter().filter(|i| i.severity == "medium").count(),
            "medium",
        ),
    ];
    let parts: Vec<String> = counts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, s)| format!("{n} {s}"))
        .collect();
    Ok(Report {
        verdict: if parts.is_empty() {
            "Nothing stood out.".into()
        } else {
            format!("{}.", parts.join(", "))
        },
        coverage: coverage(&findings),
        raw_only: findings
            .iter()
            .filter(|f| !reported.contains(&f.id) && f.check_name != "audit_health")
            .count()
            + older,
        applicant,
        window_days: window,
        background_days,
        older,
        items,
        background,
    })
}

fn counterparty_item(
    p: &Pattern,
    sid: i64,
    group: &[&Stored],
    rel: Option<&Relation>,
    own_names: &HashMap<i64, String>,
) -> Option<Item> {
    let total = score(p, group)?;
    let b = band(total)?;
    let ev = describe::counterparty(sid, group, own_names);
    let name = group
        .iter()
        .find(|f| COUNTERPARTY.contains(&f.check_name.as_str()))
        .map(|f| describe::subject_name(f))
        .unwrap_or_else(|| sid.to_string());
    let other = rel
        .filter(|r| r.kind == "other")
        .map(|r| r.other_name.clone())
        .unwrap_or_default();
    let kind = if ev.both_ways {
        "an alt or close associate"
    } else {
        "an alt"
    };
    let mut item = Item::new(p, b, total, vec![name], group);
    item.vars.insert("kind".into(), kind.into());
    item.vars.insert("other".into(), other.clone());
    item.signature = Some(format!(
        "{}|{}|{}|{kind}|{other}|{:?}",
        p.key, b.severity, b.confidence, ev.parts
    ));
    item.parts = ev.parts;
    Some(item)
}

fn user_item(p: &Pattern, group: &[&Stored]) -> Option<Item> {
    let total = boosted(p, group);
    let b = band(total)?;
    let requires = p.requires();
    let all = |pred: &dyn Fn(&str) -> bool| requires.iter().all(|s| pred(s));
    let mut names = vec![String::new()];
    let (vars, parts) = if p.requires_check("hostile_membership") {
        let (v, parts, groups) = describe::hostile_membership(group);
        names = groups;
        (v, parts)
    } else if all(&|s| s.ends_with("@blacklist")) {
        describe::blacklist_contact(group)
    } else if all(&|s| s.ends_with("@hostile")) {
        describe::hostile_dealings(group)
    } else if all(&|s| spec_check(s) == "awox_kill") {
        describe::awox_summary(group)
    } else if all(&|s| spec_check(s) == "hostile_fleet") {
        describe::fleet_summary(group)
    } else if all(&|s| spec_check(s) == "hostile_mail") {
        describe::hostile_mail_summary(group)
    } else {
        (
            Vars::from([("people".into(), format!("{} findings", group.len()))]),
            Vec::new(),
        )
    };
    let mut item = Item::new(p, b, total, names, group);
    item.vars = vars;
    item.parts = parts;
    Some(item)
}

fn finding_item(
    p: &Pattern,
    f: &Stored,
    kind_of: &HashMap<i64, &'static str>,
    cluster_min: usize,
) -> Option<Item> {
    let total = score(p, &[f])?;
    let b = band(total)?;
    let (vars, names) = match f.check_name.as_str() {
        "liquidation_then_outflow" => {
            let v = describe::liquidation_vars(f, kind_of)?;
            let n = vec![v["char"].clone()];
            (v, n)
        }
        "corp_hopping" | "hostile_corp_history" => {
            (describe::corp_stay_vars(f), vec![describe::subject_name(f)])
        }
        "counterparty_corp_cluster" => (
            describe::cluster_vars(f, kind_of, cluster_min)?,
            vec![describe::subject_name(f)],
        ),
        _ => (Vars::new(), vec![describe::subject_name(f)]),
    };
    let mut item = Item::new(p, b, total, names, &[f]);
    item.vars = vars;
    Some(item)
}

/// Counterparties with the same pattern, wording and evidence become one item.
fn merge(items: Vec<Item>) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for item in items {
        let Some(sig) = item.signature.clone() else {
            out.push(item);
            continue;
        };
        if let Some(&i) = at.get(&sig) {
            let target = &mut out[i];
            target.names.extend(item.names);
            target.names.sort_by_key(|n| n.to_lowercase());
            for f in item.findings {
                if !target.findings.iter().any(|x| x.id == f.id) {
                    target.findings.push(f);
                }
            }
            continue;
        }
        at.insert(sig, out.len());
        out.push(item);
    }
    out
}

async fn attach_blacklist(db: &PgPool, items: &mut [Item]) -> Result<(), sqlx::Error> {
    let wanted: Vec<BTreeSet<i64>> = items
        .iter()
        .map(|i| {
            i.findings
                .iter()
                .filter(|f| hostile_source(f).is_some_and(|s| is_blacklist_source(&s)))
                .filter_map(hostile_entity)
                .collect()
        })
        .collect();
    let ids: Vec<i64> = wanted.iter().flatten().copied().collect();
    if ids.is_empty() {
        return Ok(());
    }
    let entries: Vec<Entry> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {ENTRY_COLS} FROM blacklist_entries WHERE entity_id = ANY($1)
         ORDER BY source, name"
    )))
    .bind(&ids)
    .fetch_all(db)
    .await?;
    for (item, want) in items.iter_mut().zip(wanted) {
        item.blacklist = entries
            .iter()
            .filter(|e| e.entity_id.is_some_and(|id| want.contains(&id)))
            .cloned()
            .collect();
    }
    Ok(())
}

/// Every character, corporation and alliance an item's findings name, keyed by the name.
async fn attach_entities(
    db: &PgPool,
    items: &mut [Item],
    own_names: &HashMap<i64, String>,
    account: Uuid,
) -> Result<(), sqlx::Error> {
    let by_name: HashMap<&str, i64> = own_names.iter().map(|(i, n)| (n.as_str(), *i)).collect();
    let mut per_item: Vec<BTreeMap<String, (Option<String>, i64)>> = Vec::new();
    for item in items.iter() {
        let mut found: BTreeMap<String, (Option<String>, i64)> = BTreeMap::new();
        let mut add = |name: Option<&str>, id: Option<i64>, kind: Option<&str>| {
            if let (Some(n), Some(i)) = (name.filter(|n| !n.is_empty()), id.filter(|i| *i > 0)) {
                found
                    .entry(n.to_string())
                    .or_insert((kind.map(str::to_string), i));
            }
        };
        for f in &item.findings {
            let ev = &f.evidence;
            add(
                f.character_name.as_deref(),
                f.character_id,
                Some("character"),
            );
            let mut kind = ev["contact_type"].as_str().or(ev["entity_type"].as_str());
            if matches!(
                f.check_name.as_str(),
                "corp_hopping" | "hostile_corp_history" | "counterparty_corp_cluster"
            ) {
                kind = Some("corporation");
            }
            add(
                ev["subject"]["name"].as_str(),
                ev["subject"]["id"].as_i64(),
                kind,
            );
            for key in ["payers", "outflows", "members", "pilots"] {
                for p in ev[key].as_array().into_iter().flatten() {
                    add(p["name"].as_str(), p["id"].as_i64(), Some("character"));
                }
            }
            for s in ev["shared"].as_array().into_iter().flatten() {
                add(
                    s["corporation"].as_str(),
                    s["corporation_id"].as_i64(),
                    Some("corporation"),
                );
            }
            for key in ["characters", "set_by", "watched_on"] {
                for n in ev[key].as_array().into_iter().flatten() {
                    let n = n.as_str();
                    add(
                        n,
                        n.and_then(|n| by_name.get(n).copied()),
                        Some("character"),
                    );
                }
            }
        }
        for e in &item.blacklist {
            add(Some(&e.name), e.entity_id, Some(&e.entity_type));
        }
        per_item.push(found);
    }
    let ids: Vec<i64> = per_item
        .iter()
        .flat_map(|f| f.values().map(|v| v.1))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let categories: HashMap<i64, String> = sqlx::query_as::<_, (i64, String)>(
        "SELECT id, category FROM eve_entity_names WHERE id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect();
    let chars: BTreeSet<i64> = ids.iter().copied().collect();
    let rels = relations(db, &chars, account).await?;
    for (item, found) in items.iter_mut().zip(per_item) {
        item.entities = found
            .into_iter()
            .map(|(name, (kind, id))| {
                let kind = kind
                    .or_else(|| categories.get(&id).cloned())
                    .unwrap_or_else(|| "character".into());
                let account_id = rels
                    .get(&id)
                    .filter(|r| r.kind == "other" && kind == "character")
                    .and_then(|r| r.other_account);
                (
                    name,
                    EntityRef {
                        kind,
                        id,
                        account_id,
                    },
                )
            })
            .collect();
    }
    Ok(())
}

/// Stores the report in brief, for Members and the overview.
pub async fn save_summary(db: &PgPool, account: Uuid, report: &Report) -> Result<(), sqlx::Error> {
    let mut top = report
        .items
        .first()
        .map(|i| i.text.clone())
        .unwrap_or_default();
    if top.chars().count() > 300 {
        let cut: String = top.chars().take(297).collect();
        top = format!("{}…", cut.rsplit_once(' ').map(|(a, _)| a).unwrap_or(&cut));
    }
    let latest = report
        .items
        .iter()
        .chain(report.background.iter())
        .filter_map(|i| i.latest)
        .max();
    let raw: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM reporter_findings WHERE account_id = $1 AND status = 'new'",
    )
    .bind(account)
    .fetch_one(db)
    .await?;
    sqlx::query(
        "INSERT INTO reporter_summaries (account_id, high, medium, background, raw, applicant,
                                         top, latest, built_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NOW())
         ON CONFLICT (account_id) DO UPDATE SET high = EXCLUDED.high, medium = EXCLUDED.medium,
             background = EXCLUDED.background, raw = EXCLUDED.raw,
             applicant = EXCLUDED.applicant, top = EXCLUDED.top, latest = EXCLUDED.latest,
             built_at = NOW()",
    )
    .bind(account)
    .bind(report.items.iter().filter(|i| i.severity == "high").count() as i32)
    .bind(
        report
            .items
            .iter()
            .filter(|i| i.severity == "medium")
            .count() as i32,
    )
    .bind(report.background.len() as i32)
    .bind(raw as i32)
    .bind(report.applicant)
    .bind(top)
    .bind(latest)
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(id: i64, check: &str, severity: i16, evidence: Value) -> Stored {
        Stored {
            id,
            check_name: check.into(),
            character_id: None,
            character_name: Some("Amber".into()),
            subject_id: Some(5),
            severity,
            evidence,
            first_seen: Utc::now(),
            last_seen: Utc::now(),
            status: "new".into(),
            status_note: String::new(),
            status_changed_at: None,
        }
    }

    #[test]
    fn wording_pick_uses_the_sha256_first_byte() {
        // SHA-256("1,2") starts with 0x17, and 0x17 % 3 selects the third option.
        let chosen = pick(
            &["alpha".into(), "beta".into(), "gamma".into()],
            &[f(2, "x", LOW, json!({})), f(1, "x", LOW, json!({}))],
        );
        assert_eq!(chosen, "gamma");
    }

    #[test]
    fn specs_match() {
        let low = f(1, "isk_with_unregistered", LOW, json!({}));
        let med = f(2, "isk_with_unregistered", MEDIUM, json!({}));
        let hostile = f(
            3,
            "isk_with_unregistered",
            LOW,
            json!({"hostile": {"source": "Sovrel blacklist", "via": "direct", "entity_id": 5}}),
        );
        assert!(matches("isk_with_unregistered", &low));
        assert!(!matches("isk_with_unregistered@medium", &low));
        assert!(matches("isk_with_unregistered@medium", &med));
        assert!(!matches("isk_with_unregistered@hostile", &low));
        assert!(matches("isk_with_unregistered@hostile", &hostile));
        assert!(matches("isk_with_unregistered@blacklist", &hostile));
        assert!(!matches("contract_with_unregistered", &low));
    }

    #[test]
    fn bands_and_format() {
        assert_eq!(band(85).unwrap().confidence, "very likely");
        assert_eq!(band(60).unwrap().severity, "high");
        assert_eq!(band(45).unwrap().severity, "medium");
        assert!(band(39).is_none());
        let v = Vars::from([("a".into(), "x".into())]);
        assert_eq!(
            safe_format("{a} {b} {a.__class__}", &v),
            "x {b} {a.__class__}"
        );
        assert_eq!(sentence("hello"), "Hello.");
        assert_eq!(sentence(""), "");
    }
}
