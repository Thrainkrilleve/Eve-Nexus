// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Corporation and alliance wallets (migration 0017).
//!
//! - **Connecting:** a leader of a corporation page clicks "Connect corp wallet". That is the
//!   usual EVE sign-in with one more scope (`SCOPE`), for a character of theirs that holds the
//!   Accountant, Junior Accountant or Director role in game. At the callback, `connect` checks
//!   that the signed-in account leads the page, that the character is in that corporation and
//!   that CCP granted the scope, then makes the character the corporation's source (replacing
//!   any earlier one). Regular pilots are never asked for this scope.
//! - **Reading** (`sweep`, queue `esi.corp_wallet.sweep`): hourly per corporation, the balance of
//!   the seven divisions and each division's journal. EVE answers 403 unless the character holds
//!   one of those roles; the reason is kept on the source and shown on the page. A source whose
//!   character left the corporation, or whose login stopped working, is not read.
//! - **Viewing** (`GET /api/v1/leadership/units/{id}/wallet`): leaders of the unit or of a unit
//!   above it, as on Members; everyone else gets 404. A corporation shows its own wallet; an
//!   alliance or coalition (no wallet in EVE) adds up the connected corporations below it.
//! - **Disconnecting** (`DELETE` on the same path): stops reading and deletes the stored wallet.
//!   Connecting and disconnecting are written to the audit log.

use crate::{
    AppState,
    account::{names_for, page_of},
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    org, pilot,
    session::{self, CurrentAccount},
    tokens::{self, RefreshError},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    routing::get,
};
use chrono::{DateTime, NaiveDate, Utc};
use esi_engine::{client::EsiError, worker};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeSet, HashMap},
    net::IpAddr,
};
use uuid::Uuid;

pub const SCOPE: &str = "esi-wallet.read_corporation_wallets.v1";
pub const SWEEP_QUEUE: &str = "esi.corp_wallet.sweep";
/// ESI caches corporation wallets for an hour.
const EVERY_SECS: f64 = 3_600.0;
const PER_SWEEP: i64 = 20;
const DIVISIONS: std::ops::RangeInclusive<i16> = 1..=7;
const PAGE_SIZE: i64 = crate::account::PAGE_SIZE;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/leadership/units/{id}/wallet",
        get(view).delete(disconnect),
    )
}

// ---------------------------------------------------------------------------
// Connecting (called from the SSO callback)
// ---------------------------------------------------------------------------

/// Whether one of the account's characters reads a corporation wallet, so signing in again
/// keeps asking for the scope.
pub async fn account_has_source(db: &sqlx::PgPool, account: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM corp_wallet_sources s
                        JOIN characters c ON c.character_id = s.character_id
                        WHERE c.account_id = $1)",
    )
    .bind(account)
    .fetch_one(db)
    .await
}

/// Makes `character_id` the wallet source of the corporation page `unit`. The error is a short
/// code for the page (`?wallet_error=`).
pub async fn connect(
    state: &AppState,
    account: Uuid,
    unit: Uuid,
    character_id: i64,
    granted: &[String],
    ip: Option<IpAddr>,
) -> Result<(), &'static str> {
    let db = &state.db;
    let fail = |e: sqlx::Error| {
        tracing::error!(error = %e, "Could not connect a corporation wallet");
        "failed"
    };
    let unit_row: Option<(String, Option<i64>)> =
        sqlx::query_as("SELECT kind, eve_id FROM org_units WHERE id = $1")
            .bind(unit)
            .fetch_optional(db)
            .await
            .map_err(fail)?;
    let Some((_, Some(corp))) = unit_row.filter(|(k, _)| k == "corporation") else {
        return Err("not_corp");
    };
    let is_superadmin: bool =
        sqlx::query_scalar("SELECT is_superadmin FROM accounts WHERE id = $1")
            .bind(account)
            .fetch_one(db)
            .await
            .map_err(fail)?;
    if !org::can_lead(db, account, is_superadmin, unit)
        .await
        .map_err(fail)?
    {
        return Err("not_leader");
    }
    let in_corp: Option<i64> =
        sqlx::query_scalar("SELECT corporation_id FROM characters WHERE character_id = $1")
            .bind(character_id)
            .fetch_optional(db)
            .await
            .map_err(fail)?;
    if in_corp != Some(corp) {
        return Err("wrong_corp");
    }
    if !granted.iter().any(|s| s == SCOPE) {
        return Err("not_granted");
    }
    let roles: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT roles FROM character_corp_roles
         WHERE character_id = $1 AND corporation_id = $2
           AND synced_at > NOW() - INTERVAL '26 hours'",
    )
    .bind(character_id)
    .bind(corp)
    .fetch_optional(db)
    .await
    .map_err(fail)?;
    let holds_books = roles
        .iter()
        .flatten()
        .any(|r| r == "Director" || r == "Accountant" || r == "Junior_Accountant");
    let is_ceo: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM eve_corporation_info WHERE corporation_id = $1 AND ceo_id = $2)",
    )
    .bind(corp)
    .bind(character_id)
    .fetch_one(db)
    .await
    .map_err(fail)?;
    if !holds_books && !is_ceo {
        return Err("not_role");
    }

    let mut tx = db.begin().await.map_err(fail)?;
    sqlx::query(
        "INSERT INTO corp_wallet_sources (corporation_id, character_id, connected_by)
         VALUES ($1, $2, $3)
         ON CONFLICT (corporation_id) DO UPDATE SET character_id = EXCLUDED.character_id,
             connected_by = EXCLUDED.connected_by, connected_at = NOW(), fetched_at = NULL,
             last_error = NULL, error_at = NULL",
    )
    .bind(corp)
    .bind(character_id)
    .bind(account)
    .execute(&mut *tx)
    .await
    .map_err(fail)?;
    audit(
        &mut tx,
        account,
        ip,
        "corp_wallet.connected",
        "org_unit",
        unit,
        json!({ "corporation_id": corp, "character_id": character_id }),
    )
    .await
    .map_err(|_| "failed")?;
    tx.commit().await.map_err(fail)?;
    if let Err(e) = worker::enqueue_unless_waiting(db, SWEEP_QUEUE, "standard", 3).await {
        tracing::warn!(error = %e, "Could not queue the corporation wallet read");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct SweepReport {
    pub fetched: usize,
    pub failed: usize,
    pub removed: u64,
}

#[derive(Deserialize)]
struct Balance {
    division: i16,
    balance: f64,
}

#[derive(Deserialize)]
struct JournalEntry {
    id: i64,
    date: DateTime<Utc>,
    ref_type: String,
    amount: Option<f64>,
    balance: Option<f64>,
    first_party_id: Option<i64>,
    second_party_id: Option<i64>,
    #[serde(default)]
    description: String,
    reason: Option<String>,
    context_id: Option<i64>,
    context_id_type: Option<String>,
    tax: Option<f64>,
    tax_receiver_id: Option<i64>,
}

#[derive(sqlx::FromRow)]
struct Due {
    corporation_id: i64,
    character_id: i64,
    character_name: String,
    in_corp: i64,
    has_scope: bool,
}

pub async fn sweep(state: &AppState) -> Result<SweepReport, String> {
    let db = &state.db;
    let removed = sqlx::query(
        "DELETE FROM corp_wallet_journal WHERE date < NOW() - make_interval(days => $1)",
    )
    .bind(pilot::KEEP_DAYS)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?
    .rows_affected();
    let mut report = SweepReport {
        removed,
        ..Default::default()
    };

    let due: Vec<Due> = sqlx::query_as(
        "SELECT s.corporation_id, s.character_id, c.character_name, c.corporation_id AS in_corp,
                COALESCE(t.status IN ('valid', 'missing_scopes') AND $1 = ANY(t.granted_scopes),
                         FALSE) AS has_scope
         FROM corp_wallet_sources s
         JOIN characters c ON c.character_id = s.character_id
         LEFT JOIN esi_tokens t ON t.character_id = s.character_id
         WHERE GREATEST(s.fetched_at, s.error_at) IS NULL
            OR GREATEST(s.fetched_at, s.error_at) < NOW() - make_interval(secs => $2)
         ORDER BY GREATEST(s.fetched_at, s.error_at) NULLS FIRST
         LIMIT $3",
    )
    .bind(SCOPE)
    .bind(EVERY_SECS)
    .bind(PER_SWEEP)
    .fetch_all(db)
    .await
    .map_err(|e| e.to_string())?;

    for d in due {
        if state.esi_limiter.error_budget_low().await {
            return Err("ESI error budget is low".into());
        }
        let result = read_one(state, &d).await;
        match &result {
            Ok(()) => report.fetched += 1,
            Err(e) => {
                report.failed += 1;
                tracing::info!(corporation_id = d.corporation_id, error = %e, "Corporation wallet not read");
            }
        }
        sqlx::query(
            "UPDATE corp_wallet_sources
             SET fetched_at = CASE WHEN $2::text IS NULL THEN NOW() ELSE fetched_at END,
                 last_error = $2, error_at = CASE WHEN $2::text IS NULL THEN NULL ELSE NOW() END
             WHERE corporation_id = $1",
        )
        .bind(d.corporation_id)
        .bind(result.err())
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    }
    Ok(report)
}

/// Reads and stores one corporation's wallet. The error is shown to leaders as is.
async fn read_one(state: &AppState, d: &Due) -> Result<(), String> {
    let who = &d.character_name;
    if d.in_corp != d.corporation_id {
        return Err(format!(
            "{who} is no longer in this corporation. Connect the wallet again with someone who is."
        ));
    }
    if !d.has_scope {
        return Err(format!(
            "{who}'s EVE login no longer allows reading the corporation wallet. Connect it again."
        ));
    }
    let token = match tokens::access_token(state, d.character_id).await {
        Ok(t) => t.token,
        Err(RefreshError::Transient(e)) => return Err(format!("Could not reach EVE: {e}")),
        Err(_) => {
            return Err(format!(
                "{who}'s EVE login stopped working. Connect the wallet again."
            ));
        }
    };
    let explain = |e: EsiError| match e {
        EsiError::TokenInvalid | EsiError::ApiStatus(403, _) => format!(
            "EVE refused: {who} needs the Accountant, Junior Accountant or Director role in game."
        ),
        other => pilot::describe(&other),
    };
    let cid = d.corporation_id;
    let balances: Vec<Balance> =
        pilot::esi_get(state, &format!("/corporations/{cid}/wallets"), Some(&token))
            .await
            .map_err(explain)?;
    let mut journal: Vec<(i16, JournalEntry)> = Vec::new();
    for division in DIVISIONS {
        let rows: Vec<JournalEntry> = pilot::get_pages(
            state,
            &format!("/corporations/{cid}/wallets/{division}/journal"),
            &token,
        )
        .await
        .map_err(explain)?;
        journal.extend(rows.into_iter().map(|r| (division, r)));
    }
    store(&state.db, cid, &balances, &journal)
        .await
        .map_err(|e| format!("Could not save the wallet: {e}"))
}

async fn store(
    db: &sqlx::PgPool,
    corp: i64,
    balances: &[Balance],
    journal: &[(i16, JournalEntry)],
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    sqlx::query(
        "INSERT INTO corp_wallet_balances (corporation_id, division, balance, updated_at)
         SELECT $1, * , NOW() FROM UNNEST($2::int2[], $3::float8[])
         ON CONFLICT (corporation_id, division) DO UPDATE
             SET balance = EXCLUDED.balance, updated_at = NOW()",
    )
    .bind(corp)
    .bind(balances.iter().map(|b| b.division).collect::<Vec<_>>())
    .bind(balances.iter().map(|b| b.balance).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    let j = || journal.iter().map(|(_, e)| e);
    sqlx::query(
        "INSERT INTO corp_wallet_journal (corporation_id, division, ref_id, date, ref_type, amount,
             balance, first_party_id, second_party_id, description, reason, context_id,
             context_id_type, tax, tax_receiver_id)
         SELECT $1, * FROM UNNEST($2::int2[], $3::bigint[], $4::timestamptz[], $5::text[],
             $6::float8[], $7::float8[], $8::bigint[], $9::bigint[], $10::text[], $11::text[],
             $12::bigint[], $13::text[], $14::float8[], $15::bigint[])
         ON CONFLICT DO NOTHING",
    )
    .bind(corp)
    .bind(journal.iter().map(|(d, _)| *d).collect::<Vec<_>>())
    .bind(j().map(|e| e.id).collect::<Vec<_>>())
    .bind(j().map(|e| e.date).collect::<Vec<_>>())
    .bind(j().map(|e| e.ref_type.as_str()).collect::<Vec<_>>())
    .bind(j().map(|e| e.amount).collect::<Vec<_>>())
    .bind(j().map(|e| e.balance).collect::<Vec<_>>())
    .bind(j().map(|e| e.first_party_id).collect::<Vec<_>>())
    .bind(j().map(|e| e.second_party_id).collect::<Vec<_>>())
    .bind(j().map(|e| e.description.as_str()).collect::<Vec<_>>())
    .bind(j().map(|e| e.reason.as_deref()).collect::<Vec<_>>())
    .bind(j().map(|e| e.context_id).collect::<Vec<_>>())
    .bind(
        j().map(|e| e.context_id_type.as_deref())
            .collect::<Vec<_>>(),
    )
    .bind(j().map(|e| e.tax).collect::<Vec<_>>())
    .bind(j().map(|e| e.tax_receiver_id).collect::<Vec<_>>())
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

// ---------------------------------------------------------------------------
// GET /api/v1/leadership/units/{id}/wallet
//     ?corp=&division=&view=breakdown|journal|parties&days=&q=&ref_type=&page=
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct WalletQuery {
    corp: Option<i64>,
    division: Option<i16>,
    view: Option<String>,
    days: Option<i32>,
    q: Option<String>,
    ref_type: Option<String>,
    page: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitInfo {
    id: Uuid,
    kind: String,
    name: String,
    eve_id: Option<i64>,
    parent_id: Option<Uuid>,
}

#[derive(Serialize, sqlx::FromRow)]
struct CorpRow {
    unit_id: Uuid,
    corporation_id: i64,
    name: String,
    character_id: Option<i64>,
    character_name: Option<String>,
    connected_at: Option<DateTime<Utc>>,
    fetched_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    balances: sqlx::types::Json<Vec<(i16, f64)>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct JournalRow {
    corporation_id: i64,
    division: i16,
    ref_id: i64,
    date: DateTime<Utc>,
    ref_type: String,
    amount: Option<f64>,
    balance: Option<f64>,
    first_party_id: Option<i64>,
    second_party_id: Option<i64>,
    description: String,
    reason: Option<String>,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct PartyRow {
    party_id: i64,
    received: f64,
    sent: f64,
    entries: i64,
    last_date: DateTime<Utc>,
    #[serde(skip)]
    total: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct TypeFlow {
    ref_type: String,
    income: f64,
    spent: f64,
    entries: i64,
    top: sqlx::types::Json<Vec<(i64, f64)>>,
}

#[derive(Serialize, sqlx::FromRow)]
struct DayFlow {
    day: NaiveDate,
    income: f64,
    spent: f64,
}

#[derive(Serialize)]
struct WalletView {
    unit: UnitInfo,
    corporations: Vec<CorpRow>,
    /// The corporations shown (one picked, or all of them).
    shown: Vec<i64>,
    division: Option<i16>,
    view: &'static str,
    days: i32,
    by_type: Vec<TypeFlow>,
    daily: Vec<DayFlow>,
    journal: Vec<JournalRow>,
    parties: Vec<PartyRow>,
    ref_types: Vec<String>,
    total: i64,
    page: i64,
    names: HashMap<i64, String>,
    keep_days: i32,
    /// For the connect form (it posts to /sso/start).
    policy_version: String,
}

/// The unit, if the viewer leads it or a unit above it; 404 otherwise.
async fn led_unit(
    state: &AppState,
    viewer: &CurrentAccount,
    id: Uuid,
) -> Result<UnitInfo, AdminError> {
    let unit: Option<UnitInfo> =
        sqlx::query_as("SELECT id, kind, name, eve_id, parent_id FROM org_units WHERE id = $1")
            .bind(id)
            .fetch_optional(&state.db)
            .await
            .map_err(db_error)?;
    match unit {
        Some(u)
            if org::can_lead(&state.db, viewer.account_id, viewer.is_superadmin, id)
                .await
                .map_err(db_error)? =>
        {
            Ok(u)
        }
        _ => Err(not_found("Page")),
    }
}

async fn view(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<Uuid>,
    Query(q): Query<WalletQuery>,
) -> Result<Json<WalletView>, AdminError> {
    let db = &state.db;
    let unit = led_unit(&state, &viewer, id).await?;
    let holdings = org::led_holdings(db, viewer.account_id, viewer.is_superadmin)
        .await
        .map_err(db_error)?;
    let corporations: Vec<CorpRow> = sqlx::query_as(
        "WITH RECURSIVE down AS (
             SELECT id, kind, eve_id, name, 0 AS depth FROM org_units WHERE id = $1
             UNION ALL
             SELECT u.id, u.kind, u.eve_id, u.name, down.depth + 1
             FROM org_units u JOIN down ON u.parent_id = down.id
             WHERE down.depth < 8
               -- Holding corps only from their own corporation's page, for their leaders.
               AND (NOT u.is_holding OR (down.depth = 0 AND u.id = ANY($2)))
         )
         SELECT d.id AS unit_id, d.eve_id AS corporation_id, d.name,
                s.character_id, c.character_name, s.connected_at, s.fetched_at, s.last_error,
                COALESCE((SELECT json_agg(json_build_array(b.division, b.balance) ORDER BY b.division)
                          FROM corp_wallet_balances b WHERE b.corporation_id = d.eve_id), '[]') AS balances
         FROM down d
         LEFT JOIN corp_wallet_sources s ON s.corporation_id = d.eve_id
         LEFT JOIN characters c ON c.character_id = s.character_id
         WHERE d.kind = 'corporation' AND d.eve_id IS NOT NULL
         ORDER BY d.name",
    )
    .bind(id)
    .bind(&holdings)
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    let all: Vec<i64> = corporations.iter().map(|c| c.corporation_id).collect();
    let shown: Vec<i64> = match q.corp {
        Some(c) if all.contains(&c) => vec![c],
        _ => all,
    };
    let division = q.division.filter(|d| DIVISIONS.contains(d));
    let page = page_of(q.page);
    let offset = page * PAGE_SIZE;
    let search =
        q.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| format!("%{}%", crate::audit::like_escape(s)));
    let ref_type = q.ref_type.as_deref().filter(|s| !s.is_empty());

    let mut out = WalletView {
        unit,
        corporations,
        shown: shown.clone(),
        division,
        view: "breakdown",
        days: 0,
        by_type: vec![],
        daily: vec![],
        journal: vec![],
        parties: vec![],
        ref_types: vec![],
        total: 0,
        page,
        names: HashMap::new(),
        keep_days: pilot::KEEP_DAYS,
        policy_version: state.config.consent_policy_version.clone(),
    };
    let mut name_ids: BTreeSet<i64> = BTreeSet::new();
    // The other side of an entry: whichever party isn't the corporation itself. With every
    // division shown, moves between the corporation's own divisions (both parties are the
    // corporation) are left out of the totals, or they'd count as both in and out.
    const PARTY: &str = "CASE WHEN j.first_party_id = j.corporation_id THEN j.second_party_id
                              ELSE j.first_party_id END";

    match q.view.as_deref() {
        Some("journal") => {
            out.view = "journal";
            out.journal = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT j.corporation_id, j.division, j.ref_id, j.date, j.ref_type, j.amount,
                        j.balance, j.first_party_id, j.second_party_id, j.description, j.reason,
                        COUNT(*) OVER () AS total
                 FROM corp_wallet_journal j
                 WHERE j.corporation_id = ANY($1) AND ($2::int2 IS NULL OR j.division = $2)
                   AND ($4::text IS NULL OR j.description ILIKE $4 OR j.reason ILIKE $4)
                   AND ($5::text IS NULL OR j.ref_type = $5)
                 ORDER BY j.date DESC, j.ref_id DESC
                 LIMIT {PAGE_SIZE} OFFSET $3"
            )))
            .bind(&shown)
            .bind(division)
            .bind(offset)
            .bind(&search)
            .bind(ref_type)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            out.total = out.journal.first().map(|r| r.total).unwrap_or(0);
            for r in &out.journal {
                name_ids.extend(r.first_party_id);
                name_ids.extend(r.second_party_id);
            }
        }
        Some("parties") => {
            out.view = "parties";
            out.parties = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "WITH flows AS (
                     SELECT {PARTY} AS party_id, j.amount, j.date
                     FROM corp_wallet_journal j
                     WHERE j.corporation_id = ANY($1) AND ($2::int2 IS NULL OR j.division = $2)
                       AND j.amount IS NOT NULL AND j.amount <> 0
                       AND ($2::int2 IS NOT NULL OR j.first_party_id IS DISTINCT FROM j.corporation_id
                            OR j.second_party_id IS DISTINCT FROM j.corporation_id)
                       AND ($4::text IS NULL OR j.ref_type = $4)
                 )
                 SELECT party_id,
                        COALESCE(SUM(amount) FILTER (WHERE amount > 0), 0)::float8 AS received,
                        COALESCE(-SUM(amount) FILTER (WHERE amount < 0), 0)::float8 AS sent,
                        COUNT(*) AS entries, MAX(date) AS last_date, COUNT(*) OVER () AS total
                 FROM flows WHERE party_id IS NOT NULL
                 GROUP BY party_id
                 ORDER BY SUM(ABS(amount)) DESC, party_id
                 LIMIT {PAGE_SIZE} OFFSET $3"
            )))
            .bind(&shown)
            .bind(division)
            .bind(offset)
            .bind(ref_type)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            out.total = out.parties.first().map(|r| r.total).unwrap_or(0);
            name_ids.extend(out.parties.iter().map(|p| p.party_id));
        }
        _ => {
            out.days = q.days.unwrap_or(30).clamp(0, pilot::KEEP_DAYS);
            let since =
                (out.days > 0).then(|| Utc::now() - chrono::Duration::days(out.days.into()));
            out.by_type = sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "WITH j AS (
                     SELECT j.ref_type, j.amount, {PARTY} AS party_id
                     FROM corp_wallet_journal j
                     WHERE j.corporation_id = ANY($1) AND ($2::int2 IS NULL OR j.division = $2)
                       AND j.amount IS NOT NULL AND j.amount <> 0
                       AND ($2::int2 IS NOT NULL OR j.first_party_id IS DISTINCT FROM j.corporation_id
                            OR j.second_party_id IS DISTINCT FROM j.corporation_id)
                       AND ($3::timestamptz IS NULL OR j.date >= $3)
                 ),
                 p AS (
                     SELECT ref_type, party_id, SUM(amount) AS net,
                            ROW_NUMBER() OVER (PARTITION BY ref_type ORDER BY SUM(ABS(amount)) DESC) AS n
                     FROM j WHERE party_id IS NOT NULL GROUP BY ref_type, party_id
                 )
                 SELECT j.ref_type,
                        COALESCE(SUM(j.amount) FILTER (WHERE j.amount > 0), 0)::float8 AS income,
                        COALESCE(-SUM(j.amount) FILTER (WHERE j.amount < 0), 0)::float8 AS spent,
                        COUNT(*) AS entries,
                        COALESCE((SELECT json_agg(json_build_array(p.party_id, p.net::float8) ORDER BY p.n)
                                  FROM p WHERE p.ref_type = j.ref_type AND p.n <= 5), '[]') AS top
                 FROM j GROUP BY j.ref_type
                 ORDER BY SUM(ABS(j.amount)) DESC"
            )))
            .bind(&shown)
            .bind(division)
            .bind(since)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            out.daily = sqlx::query_as(
                "SELECT (j.date AT TIME ZONE 'UTC')::date AS day,
                        COALESCE(SUM(j.amount) FILTER (WHERE j.amount > 0), 0)::float8 AS income,
                        COALESCE(-SUM(j.amount) FILTER (WHERE j.amount < 0), 0)::float8 AS spent
                 FROM corp_wallet_journal j
                 WHERE j.corporation_id = ANY($1) AND ($2::int2 IS NULL OR j.division = $2)
                   AND ($2::int2 IS NOT NULL OR j.first_party_id IS DISTINCT FROM j.corporation_id
                            OR j.second_party_id IS DISTINCT FROM j.corporation_id)
                   AND ($3::timestamptz IS NULL OR j.date >= $3)
                 GROUP BY 1 ORDER BY 1",
            )
            .bind(&shown)
            .bind(division)
            .bind(since)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
            for t in &out.by_type {
                name_ids.extend(t.top.0.iter().map(|(p, _)| *p));
            }
        }
    }
    out.ref_types = sqlx::query_scalar(
        "SELECT DISTINCT ref_type FROM corp_wallet_journal WHERE corporation_id = ANY($1) ORDER BY 1",
    )
    .bind(&shown)
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    out.names = names_for(&state, name_ids).await?;
    Ok(Json(out))
}

// ---------------------------------------------------------------------------
// DELETE /api/v1/leadership/units/{id}/wallet: stop reading and forget it
// ---------------------------------------------------------------------------

async fn disconnect(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    session::require_same_origin(&headers, &state.config.public_origin())?;
    let unit = led_unit(&state, &viewer, id).await?;
    let Some(corp) = unit.eve_id.filter(|_| unit.kind == "corporation") else {
        return Err(bad("Only a corporation's wallet can be disconnected"));
    };
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let character: Option<i64> = sqlx::query_scalar(
        "DELETE FROM corp_wallet_sources WHERE corporation_id = $1 RETURNING character_id",
    )
    .bind(corp)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let entries = sqlx::query("DELETE FROM corp_wallet_journal WHERE corporation_id = $1")
        .bind(corp)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?
        .rows_affected();
    sqlx::query("DELETE FROM corp_wallet_balances WHERE corporation_id = $1")
        .bind(corp)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "corp_wallet.disconnected",
        "org_unit",
        id,
        json!({ "corporation_id": corp, "character_id": character, "entries_deleted": entries }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}
