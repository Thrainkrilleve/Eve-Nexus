// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Smart groups: group membership that follows rules (`docs/design/smart-groups.md`).
//!
//! A group's rule tree lives in `groups.auto_rule`. Each leaf turns into a fixed SQL predicate
//! over one account (alias `a`), so a group is checked for every account in one query. The
//! values in the predicate are typed numbers and UUIDs, and scope names from the static
//! category table, never text an admin typed.
//!
//! - **Automatic** groups (kind `auto`): Sovrel adds everyone who passes and whose State may
//!   join, and removes automatic members who stop passing.
//! - **Checked** groups (open, requestable or hidden with rules): joining and approval need the
//!   rules to pass; automatic members who stop passing are removed.
//! - A member who stops passing gets `groups.grace_days` of grace (`group_rule_grace`) first.
//! - Manual members (added by hand) stay whatever the rules say; the member list flags them.

use crate::{
    AppState,
    admin::{self, AdminError, Tx, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    session::CurrentAccount,
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::net::IpAddr;
use uuid::Uuid;

/// The longest grace a group can give.
pub const MAX_GRACE_DAYS: i16 = 30;
const MAX_DEPTH: usize = 6;
const MAX_NODES: usize = 60;
const MAX_IDS: usize = 200;
/// How long a group's last check stays good before the sweep checks it again.
const RECHECK_AFTER: &str = "55 minutes";
pub const SWEEP_QUEUE: &str = "groups.rules_sweep";

// ---------------------------------------------------------------------------
// Rule tree
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Rule {
    All { all: Vec<Rule> },
    Any { any: Vec<Rule> },
    Not { not: Box<Rule> },
    Leaf(Leaf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Which {
    Main,
    #[default]
    Any,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Leaf {
    /// The main (or any character) is in one of the corporations, alliances or factions.
    Affiliation {
        #[serde(default)]
        characters: Which,
        #[serde(default)]
        corporations: Vec<i64>,
        #[serde(default)]
        alliances: Vec<i64>,
        #[serde(default)]
        factions: Vec<i64>,
    },
    /// Every character shares every Requested category.
    FullyShared,
    InGroup {
        group: Uuid,
    },
    InState {
        states: Vec<Uuid>,
    },
    /// At least `count` PAPs on the account's characters in the last `days` days.
    Paps {
        count: i32,
        days: i32,
    },
    Discord,
}

impl Rule {
    pub fn validate(&self) -> Result<(), String> {
        let mut nodes = 0;
        self.check(0, &mut nodes)
    }

    fn check(&self, depth: usize, nodes: &mut usize) -> Result<(), String> {
        *nodes += 1;
        if depth >= MAX_DEPTH {
            return Err(format!("Rules can nest at most {MAX_DEPTH} deep"));
        }
        if *nodes > MAX_NODES {
            return Err(format!("A group can have at most {MAX_NODES} rules"));
        }
        match self {
            Rule::All { all: list } | Rule::Any { any: list } => {
                if list.is_empty() {
                    return Err("An \"all of\" or \"any of\" needs at least one rule".into());
                }
                list.iter().try_for_each(|r| r.check(depth + 1, nodes))
            }
            Rule::Not { not } => not.check(depth + 1, nodes),
            Rule::Leaf(leaf) => leaf.validate(),
        }
    }

    /// Groups this rule tree points at with `in_group`.
    pub fn groups(&self, out: &mut BTreeSet<Uuid>) {
        match self {
            Rule::All { all: l } | Rule::Any { any: l } => l.iter().for_each(|r| r.groups(out)),
            Rule::Not { not } => not.groups(out),
            Rule::Leaf(Leaf::InGroup { group }) => {
                out.insert(*group);
            }
            Rule::Leaf(_) => {}
        }
    }

    fn ids(&self, entities: &mut BTreeSet<i64>, states: &mut BTreeSet<Uuid>) {
        match self {
            Rule::All { all: l } | Rule::Any { any: l } => {
                l.iter().for_each(|r| r.ids(entities, states))
            }
            Rule::Not { not } => not.ids(entities, states),
            Rule::Leaf(Leaf::Affiliation {
                corporations,
                alliances,
                factions,
                ..
            }) => {
                entities.extend(corporations.iter().chain(alliances).chain(factions));
            }
            Rule::Leaf(Leaf::InState { states: s }) => states.extend(s),
            Rule::Leaf(_) => {}
        }
    }

    /// One SQL boolean expression over the account `a`.
    pub fn to_sql(&self, ctx: &Ctx) -> String {
        match self {
            Rule::All { all } => join(all, " AND ", ctx),
            Rule::Any { any } => join(any, " OR ", ctx),
            Rule::Not { not } => format!("NOT ({})", not.to_sql(ctx)),
            Rule::Leaf(l) => l.to_sql(ctx),
        }
    }

    /// The rule in plain words.
    pub fn describe(&self, names: &Names) -> String {
        match self {
            Rule::All { all } if all.len() == 1 => all[0].describe(names),
            Rule::Any { any } if any.len() == 1 => any[0].describe(names),
            Rule::All { all } => words(all, " and ", names),
            Rule::Any { any } => words(any, " or ", names),
            Rule::Not { not } => format!("not: {}", not.describe(names)),
            Rule::Leaf(l) => l.describe(names),
        }
    }

    /// The top-level parts a pilot must pass, for "why can't I join".
    fn parts(&self) -> Vec<&Rule> {
        match self {
            Rule::All { all } => all.iter().collect(),
            r => vec![r],
        }
    }
}

fn join(list: &[Rule], op: &str, ctx: &Ctx) -> String {
    let parts: Vec<String> = list
        .iter()
        .map(|r| format!("({})", r.to_sql(ctx)))
        .collect();
    parts.join(op)
}

fn words(list: &[Rule], op: &str, names: &Names) -> String {
    let parts: Vec<String> = list
        .iter()
        .map(|r| match r {
            Rule::All { all } | Rule::Any { any: all } if all.len() > 1 => {
                format!("({})", r.describe(names))
            }
            _ => r.describe(names),
        })
        .collect();
    parts.join(op)
}

impl Leaf {
    fn validate(&self) -> Result<(), String> {
        match self {
            Leaf::Affiliation {
                corporations,
                alliances,
                factions,
                ..
            } => {
                let n = corporations.len() + alliances.len() + factions.len();
                if n == 0 {
                    return Err("Pick at least one corporation, alliance or faction".into());
                }
                if n > MAX_IDS {
                    return Err(format!(
                        "At most {MAX_IDS} corporations, alliances and factions"
                    ));
                }
                if corporations
                    .iter()
                    .chain(alliances)
                    .chain(factions)
                    .any(|&id| id <= 0)
                {
                    return Err("That isn't an EVE ID".into());
                }
                Ok(())
            }
            Leaf::InState { states } if states.is_empty() => Err("Pick at least one State".into()),
            Leaf::InState { states } if states.len() > MAX_IDS => {
                Err(format!("At most {MAX_IDS} States"))
            }
            Leaf::Paps { count, days } => {
                if !(1..=1000).contains(count) {
                    return Err("PAPs must be between 1 and 1000".into());
                }
                if !(1..=365).contains(days) {
                    return Err("Days must be between 1 and 365".into());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn to_sql(&self, ctx: &Ctx) -> String {
        match self {
            Leaf::Affiliation {
                characters,
                corporations,
                alliances,
                factions,
            } => {
                let mut any = Vec::new();
                for (col, ids) in [
                    ("corporation_id", corporations),
                    ("alliance_id", alliances),
                    ("faction_id", factions),
                ] {
                    if !ids.is_empty() {
                        any.push(format!("c.{col} = ANY('{}'::bigint[])", int_array(ids)));
                    }
                }
                let main = if *characters == Which::Main {
                    " AND c.is_main"
                } else {
                    ""
                };
                format!(
                    "EXISTS (SELECT 1 FROM characters c WHERE c.account_id = a.id{main} AND ({}))",
                    any.join(" OR ")
                )
            }
            Leaf::FullyShared => format!(
                "EXISTS (SELECT 1 FROM characters c WHERE c.account_id = a.id)
                 AND NOT EXISTS (
                    SELECT 1 FROM characters c LEFT JOIN esi_tokens t USING (character_id)
                    WHERE c.account_id = a.id
                      AND (t.status IS NULL OR t.status::text NOT IN ('valid', 'missing_scopes')
                           OR NOT (COALESCE(t.granted_scopes, '{{}}') @> '{}'::text[])
                           OR EXISTS (SELECT 1 FROM scope_restrictions r
                                      WHERE r.character_id = c.character_id
                                        AND r.category = ANY('{}'::text[]))))",
                text_array(&ctx.requested_scopes),
                text_array(&ctx.requested_keys),
            ),
            Leaf::InGroup { group } => format!(
                "EXISTS (SELECT 1 FROM group_memberships gm
                         WHERE gm.group_id = '{group}'::uuid AND gm.account_id = a.id)"
            ),
            Leaf::InState { states } => {
                let list: Vec<String> = states.iter().map(Uuid::to_string).collect();
                format!("a.state_id = ANY('{{{}}}'::uuid[])", list.join(","))
            }
            Leaf::Paps { count, days } => format!(
                "(SELECT COUNT(*) FROM fleet_paps p JOIN characters c ON c.character_id = p.character_id
                  WHERE c.account_id = a.id AND p.recorded_at > NOW() - make_interval(days => {days})) >= {count}"
            ),
            Leaf::Discord => "a.discord_id IS NOT NULL".into(),
        }
    }

    fn describe(&self, names: &Names) -> String {
        match self {
            Leaf::Affiliation {
                characters,
                corporations,
                alliances,
                factions,
            } => {
                let list: Vec<String> = corporations
                    .iter()
                    .chain(alliances)
                    .chain(factions)
                    .map(|id| names.entity(*id))
                    .collect();
                let who = match characters {
                    Which::Main => "Main",
                    Which::Any => "Any character",
                };
                format!("{who} in {}", either(&list))
            }
            Leaf::FullyShared => "Every character shares all requested categories".into(),
            Leaf::InGroup { group } => format!("Member of {}", names.group(*group)),
            Leaf::InState { states } => {
                let list: Vec<String> = states.iter().map(|s| names.state(*s)).collect();
                format!("State is {}", either(&list))
            }
            Leaf::Paps { count, days } => {
                format!(
                    "At least {count} PAP{} in the last {days} days",
                    plural(*count)
                )
            }
            Leaf::Discord => "Discord linked".into(),
        }
    }
}

fn plural(n: i32) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn either(list: &[String]) -> String {
    match list {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

fn int_array(ids: &[i64]) -> String {
    let mut s = String::from("{");
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let _ = write!(s, "{id}");
    }
    s.push('}');
    s
}

/// A Postgres text-array literal of static scope and category names. Those are plain ASCII
/// words (letters, digits, `.`, `_`, `-`); anything else is dropped, never quoted through.
fn text_array(items: &[&'static str]) -> String {
    let safe: Vec<&str> = items
        .iter()
        .copied()
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        })
        .collect();
    format!("{{{}}}", safe.join(","))
}

/// What a check needs besides the rule: the Requested categories right now.
pub struct Ctx {
    requested_keys: Vec<&'static str>,
    requested_scopes: Vec<&'static str>,
}

impl Ctx {
    pub async fn load(tx: &mut Tx<'_>) -> Result<Ctx, sqlx::Error> {
        let stored: Option<serde_json::Value> =
            sqlx::query_scalar("SELECT value FROM system_config WHERE key = $1")
                .bind(crate::scopes::CONFIG_KEY)
                .fetch_optional(&mut **tx)
                .await?;
        let choice = crate::scopes::parse_scope_choice(stored.as_ref());
        Ok(Ctx::from_choice(&choice))
    }

    fn from_choice(choice: &crate::scopes::ScopeChoice) -> Ctx {
        let cats: Vec<&crate::scopes::Category> = crate::scopes::CATEGORIES
            .iter()
            .filter(|c| crate::scopes::level_of(choice, c.key) == crate::scopes::Level::Requested)
            .collect();
        let mut scopes: Vec<&'static str> =
            cats.iter().flat_map(|c| c.scopes.iter().copied()).collect();
        scopes.sort_unstable();
        scopes.dedup();
        Ctx {
            requested_keys: cats.iter().map(|c| c.key).collect(),
            requested_scopes: scopes,
        }
    }
}

/// Names for the IDs in rule trees.
#[derive(Default)]
pub struct Names {
    entities: HashMap<i64, String>,
    groups: HashMap<Uuid, String>,
    states: HashMap<Uuid, String>,
}

impl Names {
    pub fn new(
        entities: HashMap<i64, String>,
        groups: HashMap<Uuid, String>,
        states: HashMap<Uuid, String>,
    ) -> Names {
        Names {
            entities,
            groups,
            states,
        }
    }

    fn entity(&self, id: i64) -> String {
        self.entities
            .get(&id)
            .cloned()
            .unwrap_or_else(|| id.to_string())
    }
    fn group(&self, id: Uuid) -> String {
        self.groups
            .get(&id)
            .cloned()
            .unwrap_or_else(|| "a removed group".into())
    }
    fn state(&self, id: Uuid) -> String {
        self.states
            .get(&id)
            .cloned()
            .unwrap_or_else(|| "a removed State".into())
    }

    pub async fn load(db: &mut sqlx::PgConnection, rules: &[&Rule]) -> Result<Names, sqlx::Error> {
        let mut entities = BTreeSet::new();
        let mut states = BTreeSet::new();
        let mut groups = BTreeSet::new();
        for r in rules {
            r.ids(&mut entities, &mut states);
            r.groups(&mut groups);
        }
        let entities: Vec<i64> = entities.into_iter().collect();
        let states: Vec<Uuid> = states.into_iter().collect();
        let groups: Vec<Uuid> = groups.into_iter().collect();
        let mut names = Names::default();
        if !entities.is_empty() {
            let rows: Vec<(i64, String)> = sqlx::query_as(
                "SELECT id, name FROM eve_entity_names WHERE id = ANY($1) AND name IS NOT NULL
                 UNION ALL
                 SELECT faction_id::bigint, name FROM sde_factions WHERE faction_id::bigint = ANY($1)",
            )
            .bind(&entities)
            .fetch_all(&mut *db)
            .await?;
            names.entities = rows.into_iter().collect();
        }
        if !states.is_empty() {
            let rows: Vec<(Uuid, String)> =
                sqlx::query_as("SELECT id, name FROM states WHERE id = ANY($1)")
                    .bind(&states)
                    .fetch_all(&mut *db)
                    .await?;
            names.states = rows.into_iter().collect();
        }
        if !groups.is_empty() {
            let rows: Vec<(Uuid, String)> =
                sqlx::query_as("SELECT id, name FROM groups WHERE id = ANY($1)")
                    .bind(&groups)
                    .fetch_all(&mut *db)
                    .await?;
            names.groups = rows.into_iter().collect();
        }
        Ok(names)
    }
}

pub fn parse(value: Option<&serde_json::Value>) -> Option<Rule> {
    value.and_then(|v| serde_json::from_value(v.clone()).ok())
}

// ---------------------------------------------------------------------------
// Checking
// ---------------------------------------------------------------------------

/// Accounts (of `only`, or all) that pass `rule` and whose State may join `group`.
async fn passing(
    tx: &mut Tx<'_>,
    group: Uuid,
    rule: &Rule,
    ctx: &Ctx,
    only: Option<Uuid>,
) -> Result<HashSet<Uuid>, sqlx::Error> {
    let sql = format!(
        "SELECT a.id FROM accounts a
         WHERE a.is_active AND a.blacklisted_at IS NULL
           AND ($2::uuid IS NULL OR a.id = $2)
           AND EXISTS (SELECT 1 FROM group_eligible_states e WHERE e.group_id = $1 AND e.state_id = a.state_id)
           AND ({})",
        rule.to_sql(ctx)
    );
    // Built only from fixed fragments and typed IDs; see the module docs.
    let rows: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(group)
        .bind(only)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.into_iter().collect())
}

/// Everyone who passes the group's rules now, or None when it has none.
pub async fn passing_set(
    tx: &mut Tx<'_>,
    group: Uuid,
) -> Result<Option<HashSet<Uuid>>, sqlx::Error> {
    let raw: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT auto_rule FROM groups WHERE id = $1")
            .bind(group)
            .fetch_one(&mut **tx)
            .await?;
    let Some(rule) = parse(raw.as_ref()) else {
        return Ok(None);
    };
    let ctx = Ctx::load(tx).await?;
    passing(tx, group, &rule, &ctx, None).await.map(Some)
}

/// The group's rules in plain words, or None when it has none.
pub async fn description(tx: &mut Tx<'_>, group: Uuid) -> Result<Option<String>, sqlx::Error> {
    let raw: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT auto_rule FROM groups WHERE id = $1")
            .bind(group)
            .fetch_one(&mut **tx)
            .await?;
    let Some(rule) = parse(raw.as_ref()) else {
        return Ok(None);
    };
    let names = Names::load(tx, &[&rule]).await?;
    Ok(Some(rule.describe(&names)))
}

/// Whether `account` passes the group's rules (true when the group has none).
pub async fn account_passes(
    tx: &mut Tx<'_>,
    group: Uuid,
    account: Uuid,
) -> Result<bool, sqlx::Error> {
    let raw: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT auto_rule FROM groups WHERE id = $1")
            .bind(group)
            .fetch_one(&mut **tx)
            .await?;
    let Some(rule) = parse(raw.as_ref()) else {
        return Ok(true);
    };
    let ctx = Ctx::load(tx).await?;
    Ok(passing(tx, group, &rule, &ctx, Some(account))
        .await?
        .contains(&account))
}

/// The parts of the group's rules `account` doesn't pass, in plain words.
pub async fn failing_parts(
    tx: &mut Tx<'_>,
    group: Uuid,
    account: Uuid,
) -> Result<Vec<String>, sqlx::Error> {
    let raw: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT auto_rule FROM groups WHERE id = $1")
            .bind(group)
            .fetch_one(&mut **tx)
            .await?;
    let Some(rule) = parse(raw.as_ref()) else {
        return Ok(vec![]);
    };
    let ctx = Ctx::load(tx).await?;
    let names = Names::load(tx, &[&rule]).await;
    let names = names.unwrap_or_default();
    let mut out = Vec::new();
    for part in rule.parts() {
        let sql = format!(
            "SELECT {} FROM accounts a WHERE a.id = $1",
            part.to_sql(&ctx)
        );
        let ok: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(account)
            .fetch_one(&mut **tx)
            .await?;
        if !ok {
            out.push(part.describe(&names));
        }
    }
    Ok(out)
}

#[derive(Debug, Default, Serialize, Clone)]
pub struct CheckReport {
    pub added: Vec<Uuid>,
    pub removed: Vec<Uuid>,
    pub grace_started: Vec<Uuid>,
    pub grace_cleared: Vec<Uuid>,
    /// Manual members who don't pass. They stay.
    pub manual_not_matching: Vec<Uuid>,
}

impl CheckReport {
    fn changed(&self) -> bool {
        !(self.added.is_empty() && self.removed.is_empty())
    }
}

#[derive(sqlx::FromRow)]
struct GroupRules {
    name: String,
    kind: String,
    auto_rule: Option<serde_json::Value>,
    grace_days: i16,
}

/// Checks one group's rules for every account (or one), and applies the result unless
/// `dry_run`. Changes are audited with reason `rules` and Discord sync is queued.
pub async fn check_group(
    tx: &mut Tx<'_>,
    group: Uuid,
    only: Option<Uuid>,
    rule_override: Option<&Rule>,
    dry_run: bool,
    ip: Option<IpAddr>,
) -> Result<CheckReport, sqlx::Error> {
    let g: Option<GroupRules> = sqlx::query_as(
        "SELECT name, kind::text AS kind, auto_rule, grace_days FROM groups WHERE id = $1",
    )
    .bind(group)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(g) = g else {
        return Ok(CheckReport::default());
    };
    let rule = match rule_override {
        Some(r) => Some(r.clone()),
        None => parse(g.auto_rule.as_ref()),
    };
    let mut report = CheckReport::default();
    let Some(rule) = rule else {
        if !dry_run {
            sqlx::query("DELETE FROM group_rule_grace WHERE group_id = $1")
                .bind(group)
                .execute(&mut **tx)
                .await?;
        }
        return Ok(report);
    };
    let ctx = Ctx::load(tx).await?;
    let pass = passing(tx, group, &rule, &ctx, only).await?;

    let members: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT account_id, source FROM group_memberships
         WHERE group_id = $1 AND ($2::uuid IS NULL OR account_id = $2)",
    )
    .bind(group)
    .bind(only)
    .fetch_all(&mut **tx)
    .await?;
    let graced: HashMap<Uuid, bool> = sqlx::query_as::<_, (Uuid, bool)>(
        "SELECT account_id, expires_at <= NOW() FROM group_rule_grace
         WHERE group_id = $1 AND ($2::uuid IS NULL OR account_id = $2)",
    )
    .bind(group)
    .bind(only)
    .fetch_all(&mut **tx)
    .await?
    .into_iter()
    .collect();
    let member_set: HashSet<Uuid> = members.iter().map(|(a, _)| *a).collect();

    if g.kind == "auto" {
        let blocked: HashSet<Uuid> = sqlx::query_scalar(
            "SELECT account_id FROM group_membership_blocks WHERE group_id = $1",
        )
        .bind(group)
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .collect();
        let mut add: Vec<Uuid> = pass
            .iter()
            .filter(|a| !member_set.contains(a) && !blocked.contains(a))
            .copied()
            .collect();
        add.sort();
        report.added = add;
    }
    for (account, source) in &members {
        let passes = pass.contains(account);
        match (passes, source.as_str(), graced.get(account)) {
            (true, _, Some(_)) => report.grace_cleared.push(*account),
            (true, _, None) => {}
            (false, "manual", _) => report.manual_not_matching.push(*account),
            (false, _, Some(true)) => report.removed.push(*account),
            (false, _, Some(false)) => {}
            (false, _, None) if g.grace_days == 0 => report.removed.push(*account),
            (false, _, None) => report.grace_started.push(*account),
        }
    }
    if dry_run {
        return Ok(report);
    }

    for account in &report.added {
        sqlx::query(
            "INSERT INTO group_memberships (group_id, account_id, source) VALUES ($1, $2, 'automatic')
             ON CONFLICT DO NOTHING",
        )
        .bind(group)
        .bind(account)
        .execute(&mut **tx)
        .await?;
        member_log(tx, "group.member_added", group, &g.name, *account, ip).await?;
    }
    for account in &report.removed {
        sqlx::query("DELETE FROM group_memberships WHERE group_id = $1 AND account_id = $2")
            .bind(group)
            .bind(account)
            .execute(&mut **tx)
            .await?;
        member_log(tx, "group.member_removed", group, &g.name, *account, ip).await?;
    }
    for account in &report.grace_started {
        sqlx::query(
            "INSERT INTO group_rule_grace (group_id, account_id, expires_at)
             VALUES ($1, $2, NOW() + make_interval(days => $3::int))
             ON CONFLICT DO NOTHING",
        )
        .bind(group)
        .bind(account)
        .bind(i32::from(g.grace_days))
        .execute(&mut **tx)
        .await?;
        member_log(
            tx,
            "group.rules_grace_started",
            group,
            &g.name,
            *account,
            ip,
        )
        .await?;
    }
    // Grace ends when the pilot passes again, leaves, or is removed.
    sqlx::query(
        "DELETE FROM group_rule_grace r WHERE r.group_id = $1 AND ($2::uuid IS NULL OR r.account_id = $2)
           AND (r.account_id = ANY($3)
                OR NOT EXISTS (SELECT 1 FROM group_memberships m
                               WHERE m.group_id = r.group_id AND m.account_id = r.account_id))",
    )
    .bind(group)
    .bind(only)
    .bind(&report.grace_cleared)
    .execute(&mut **tx)
    .await?;
    for account in report.added.iter().chain(&report.removed) {
        crate::discord::queue_sync(tx, *account).await?;
    }
    if only.is_none() {
        sqlx::query("UPDATE groups SET rules_checked_at = NOW() WHERE id = $1")
            .bind(group)
            .execute(&mut **tx)
            .await?;
    }
    Ok(report)
}

async fn member_log(
    tx: &mut Tx<'_>,
    action: &str,
    group: Uuid,
    name: &str,
    account: Uuid,
    ip: Option<IpAddr>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_logs (action, target_type, target_id, metadata, client_ip)
         VALUES ($1, 'group', $2, $3, $4::inet)",
    )
    .bind(action)
    .bind(group.to_string())
    .bind(serde_json::json!({ "group": name, "account_id": account, "reason": "rules" }))
    .bind(ip.map(|i| i.to_string()))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Checks every smart group for one account, e.g. after its State was re-evaluated.
pub async fn check_account(
    tx: &mut Tx<'_>,
    account: Uuid,
    ip: Option<IpAddr>,
) -> Result<bool, sqlx::Error> {
    let groups: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM groups WHERE auto_rule IS NOT NULL ORDER BY name")
            .fetch_all(&mut **tx)
            .await?;
    let mut changed = false;
    for g in groups {
        changed |= check_group(tx, g, Some(account), None, false, ip)
            .await?
            .changed();
    }
    Ok(changed)
}

#[derive(Debug, Default)]
pub struct SweepReport {
    pub groups: usize,
    pub added: usize,
    pub removed: usize,
}

/// Checks every smart group not checked in the last hour, one transaction per group.
pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let groups: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM groups WHERE auto_rule IS NOT NULL
           AND (rules_checked_at IS NULL OR rules_checked_at < NOW() - INTERVAL '{RECHECK_AFTER}')
         ORDER BY name"
    )))
    .fetch_all(&state.db)
    .await
    .map_err(|e| e.to_string())?;
    let mut out = SweepReport::default();
    for g in groups {
        let mut tx = state.db.begin().await.map_err(|e| e.to_string())?;
        let r = check_group(&mut tx, g, None, None, false, None)
            .await
            .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())?;
        out.groups += 1;
        out.added += r.added.len();
        out.removed += r.removed.len();
    }
    Ok(out)
}

/// Whether saving `rule` on `group` would make an `in_group` loop.
async fn makes_loop(tx: &mut Tx<'_>, group: Uuid, rule: &Rule) -> Result<bool, sqlx::Error> {
    let all: Vec<(Uuid, Option<serde_json::Value>)> =
        sqlx::query_as("SELECT id, auto_rule FROM groups WHERE auto_rule IS NOT NULL")
            .fetch_all(&mut **tx)
            .await?;
    let mut edges: BTreeMap<Uuid, BTreeSet<Uuid>> = BTreeMap::new();
    for (id, raw) in all {
        if let Some(r) = parse(raw.as_ref()) {
            r.groups(edges.entry(id).or_default());
        }
    }
    let mut mine = BTreeSet::new();
    rule.groups(&mut mine);
    edges.insert(group, mine);
    Ok(reaches(&edges, group))
}

fn reaches(edges: &BTreeMap<Uuid, BTreeSet<Uuid>>, start: Uuid) -> bool {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<Uuid> = edges.get(&start).into_iter().flatten().copied().collect();
    while let Some(g) = stack.pop() {
        if g == start {
            return true;
        }
        if seen.insert(g) {
            stack.extend(edges.get(&g).into_iter().flatten().copied());
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Admin API
// ---------------------------------------------------------------------------

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/groups/{id}/rules", get(get_rules).put(put_rules))
        .route("/admin/groups/{id}/rules/preview", post(preview))
}

type RulesRow = (
    String,
    Option<serde_json::Value>,
    i16,
    Option<chrono::DateTime<chrono::Utc>>,
);

#[derive(Serialize)]
pub struct RulesView {
    rule: Option<Rule>,
    description: Option<String>,
    grace_days: i16,
    kind: String,
    checked_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub async fn get_rules(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<RulesView>, AdminError> {
    admin::require_read(&account)?;
    let row: Option<RulesRow> = sqlx::query_as(
        "SELECT kind::text, auto_rule, grace_days, rules_checked_at FROM groups WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let Some((kind, raw, grace_days, checked_at)) = row else {
        return Err(not_found("Group"));
    };
    let rule = parse(raw.as_ref());
    let description = match &rule {
        Some(r) => {
            let mut conn = state.db.acquire().await.map_err(db_error)?;
            Some(r.describe(&Names::load(&mut conn, &[r]).await.map_err(db_error)?))
        }
        None => None,
    };
    Ok(Json(RulesView {
        rule,
        description,
        grace_days,
        kind,
        checked_at,
    }))
}

#[derive(Deserialize)]
pub struct RulesInput {
    rule: Option<Rule>,
    #[serde(default)]
    grace_days: i16,
}

#[derive(Serialize)]
pub struct PreviewPilot {
    account_id: Uuid,
    name: String,
}

#[derive(Serialize)]
pub struct Preview {
    description: Option<String>,
    passing: usize,
    added: Vec<PreviewPilot>,
    removed: Vec<PreviewPilot>,
    grace: Vec<PreviewPilot>,
    manual_not_matching: Vec<PreviewPilot>,
}

async fn clean(tx: &mut Tx<'_>, id: Uuid, input: &RulesInput) -> Result<(), AdminError> {
    if !(0..=MAX_GRACE_DAYS).contains(&input.grace_days) {
        return Err(bad("Grace must be 0 to 30 days"));
    }
    let Some(rule) = &input.rule else {
        return Ok(());
    };
    rule.validate().map_err(bad)?;
    let mut groups = BTreeSet::new();
    rule.groups(&mut groups);
    let groups: Vec<Uuid> = groups.into_iter().collect();
    let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM groups WHERE id = ANY($1)")
        .bind(&groups)
        .fetch_one(&mut **tx)
        .await
        .map_err(db_error)?;
    if known as usize != groups.len() {
        return Err(bad(
            "One of the groups in the rules no longer exists; reload the page",
        ));
    }
    if makes_loop(tx, id, rule).await.map_err(db_error)? {
        return Err(bad(
            "A group's rules can't depend on itself, directly or through other groups",
        ));
    }
    Ok(())
}

async fn pilots(tx: &mut Tx<'_>, ids: &[Uuid]) -> Result<Vec<PreviewPilot>, AdminError> {
    let rows: Vec<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT a.id, (SELECT c.character_name FROM characters c WHERE c.account_id = a.id AND c.is_main)
         FROM accounts a WHERE a.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;
    let mut out: Vec<PreviewPilot> = rows
        .into_iter()
        .map(|(account_id, name)| PreviewPilot {
            account_id,
            name: name.unwrap_or_else(|| "(no main)".into()),
        })
        .collect();
    out.sort_by_key(|p| p.name.to_lowercase());
    Ok(out)
}

/// What saving these rules would do now. Writes nothing.
pub async fn preview(
    State(state): State<AppState>,
    account: CurrentAccount,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<RulesInput>,
) -> Result<Json<Preview>, AdminError> {
    admin::require_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    clean(&mut tx, id, &input).await?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM groups WHERE id = $1)")
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
    if !exists {
        return Err(not_found("Group"));
    }
    let Some(rule) = &input.rule else {
        return Ok(Json(Preview {
            description: None,
            passing: 0,
            added: vec![],
            removed: vec![],
            grace: vec![],
            manual_not_matching: vec![],
        }));
    };
    sqlx::query("UPDATE groups SET grace_days = $2 WHERE id = $1")
        .bind(id)
        .bind(input.grace_days)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    let ctx = Ctx::load(&mut tx).await.map_err(db_error)?;
    let passing_count = passing(&mut tx, id, rule, &ctx, None)
        .await
        .map_err(db_error)?
        .len();
    let r = check_group(&mut tx, id, None, Some(rule), true, None)
        .await
        .map_err(db_error)?;
    let names = Names::load(&mut tx, &[rule]).await.map_err(db_error)?;
    let out = Preview {
        description: Some(rule.describe(&names)),
        passing: passing_count,
        added: pilots(&mut tx, &r.added).await?,
        removed: pilots(&mut tx, &r.removed).await?,
        grace: pilots(&mut tx, &r.grace_started).await?,
        manual_not_matching: pilots(&mut tx, &r.manual_not_matching).await?,
    };
    tx.rollback().await.map_err(db_error)?;
    Ok(Json(out))
}

pub async fn put_rules(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<RulesInput>,
) -> Result<Json<CheckReport>, AdminError> {
    admin::require_write(&state, &account, &headers)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let before: Option<(String, Option<serde_json::Value>, i16)> =
        sqlx::query_as("SELECT name, auto_rule, grace_days FROM groups WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let Some((name, before_rule, before_grace)) = before else {
        return Err(not_found("Group"));
    };
    clean(&mut tx, id, &input).await?;
    let stored = input
        .rule
        .as_ref()
        .map(|r| serde_json::to_value(r).unwrap_or(serde_json::Value::Null));
    sqlx::query(
        "UPDATE groups SET auto_rule = $2, grace_days = $3, updated_at = NOW() WHERE id = $1",
    )
    .bind(id)
    .bind(&stored)
    .bind(input.grace_days)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "group.rules_updated",
        "group",
        id,
        serde_json::json!({
            "group": name,
            "before": { "rule": before_rule, "grace_days": before_grace },
            "after": { "rule": stored, "grace_days": input.grace_days },
        }),
    )
    .await?;
    let report = check_group(&mut tx, id, None, None, false, ip)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(report))
}

/// For the groups directory: a group's rules in plain words, by group.
pub async fn descriptions(db: &sqlx::PgPool) -> Result<HashMap<Uuid, String>, sqlx::Error> {
    let rows: Vec<(Uuid, Option<serde_json::Value>)> =
        sqlx::query_as("SELECT id, auto_rule FROM groups WHERE auto_rule IS NOT NULL")
            .fetch_all(db)
            .await?;
    let rules: Vec<(Uuid, Rule)> = rows
        .into_iter()
        .filter_map(|(id, raw)| parse(raw.as_ref()).map(|r| (id, r)))
        .collect();
    let refs: Vec<&Rule> = rules.iter().map(|(_, r)| r).collect();
    let mut conn = db.acquire().await?;
    let names = Names::load(&mut conn, &refs).await?;
    Ok(rules
        .iter()
        .map(|(id, r)| (*id, r.describe(&names)))
        .collect())
}

/// Status code for "you don't pass this group's rules".
pub fn refused(parts: &[String]) -> AdminError {
    let why = if parts.is_empty() {
        "You don't meet this group's rules".to_string()
    } else {
        format!("You don't meet this group's rules: {}", parts.join("; "))
    };
    (StatusCode::FORBIDDEN, why)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(v: serde_json::Value) -> Rule {
        serde_json::from_value(v).expect("rule parses")
    }

    #[test]
    fn rules_parse_and_round_trip() {
        let r = rule(serde_json::json!({ "all": [
            { "kind": "affiliation", "corporations": [786], "characters": "any" },
            { "kind": "fully_shared" },
            { "not": { "kind": "discord" } },
            { "any": [ { "kind": "paps", "count": 2, "days": 30 },
                       { "kind": "in_state", "states": [Uuid::nil()] } ] }
        ] }));
        assert!(r.validate().is_ok());
        let back: Rule = serde_json::from_value(serde_json::to_value(&r).unwrap()).unwrap();
        assert_eq!(back, r);
    }

    #[test]
    fn bad_rules_are_refused() {
        assert!(serde_json::from_value::<Rule>(serde_json::json!({ "kind": "nope" })).is_err());
        assert!(rule(serde_json::json!({ "all": [] })).validate().is_err());
        assert!(
            rule(serde_json::json!({ "kind": "affiliation" }))
                .validate()
                .is_err()
        );
        assert!(
            rule(serde_json::json!({ "kind": "affiliation", "corporations": [-1] }))
                .validate()
                .is_err()
        );
        assert!(
            rule(serde_json::json!({ "kind": "paps", "count": 0, "days": 30 }))
                .validate()
                .is_err()
        );
        assert!(
            rule(serde_json::json!({ "kind": "paps", "count": 1, "days": 999 }))
                .validate()
                .is_err()
        );
        let mut deep = serde_json::json!({ "kind": "discord" });
        for _ in 0..MAX_DEPTH {
            deep = serde_json::json!({ "not": deep });
        }
        assert!(rule(deep).validate().is_err());
    }

    #[test]
    fn sql_uses_only_typed_values() {
        let ctx = Ctx {
            requested_keys: vec!["core", "wallet'; DROP"],
            requested_scopes: vec!["publicData", "esi-wallet.read_character_wallet.v1"],
        };
        let sql = rule(serde_json::json!({ "all": [
            { "kind": "affiliation", "corporations": [1, 2], "alliances": [3], "characters": "main" },
            { "kind": "fully_shared" },
            { "kind": "in_group", "group": Uuid::nil() }
        ] }))
        .to_sql(&ctx);
        assert!(sql.contains("'{1,2}'::bigint[]"));
        assert!(sql.contains("c.is_main"));
        assert!(
            sql.contains("'{core}'::text[]"),
            "unsafe names are dropped: {sql}"
        );
        assert!(!sql.contains("DROP"));
    }

    #[test]
    fn descriptions_read_well() {
        let mut names = Names::default();
        names.entities.insert(786, "Oblivion".into());
        let r = rule(serde_json::json!({ "all": [
            { "kind": "affiliation", "corporations": [786] },
            { "kind": "fully_shared" }
        ] }));
        assert_eq!(
            r.describe(&names),
            "Any character in Oblivion and Every character shares all requested categories"
        );
        let p = rule(serde_json::json!({ "kind": "paps", "count": 1, "days": 30 }));
        assert_eq!(p.describe(&names), "At least 1 PAP in the last 30 days");
    }

    #[test]
    fn loops_are_found() {
        let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
        let mut edges = BTreeMap::new();
        edges.insert(a, BTreeSet::from([b]));
        edges.insert(b, BTreeSet::from([c]));
        assert!(!reaches(&edges, a));
        edges.insert(c, BTreeSet::from([a]));
        assert!(reaches(&edges, a));
    }
}
