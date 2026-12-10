// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Recruitment (docs/design/recruitment.md): a corporation's public recruiting page and its
//! questions, applications to it, and the reviewers who decide them: the corporation's
//! leaders, its recruiter group, global HR and superadmins.

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    AppState,
    admin::{AdminError, audit, bad, conflict, db_error, not_found},
    client_ip::ClientIp,
    org, scopes,
    session::CurrentAccount,
};

const HR_VIEW: &str = "hr.audit.view";
/// Added to `/me` for anyone who reviews applications; not a real permission.
pub const REVIEW_MARKER: &str = "hr.recruit";
const HR_ACT: &str = "hr.applications.act";

pub const MAX_QUESTIONS: usize = 30;
const MAX_CHOICES: usize = 20;
const MAX_ANSWER: usize = 4_000;
const MAX_TEXT: usize = 4_000;
const MAX_HEADLINE: usize = 120;
const MAX_PROMPT: usize = 300;
const MAX_CHOICE: usize = 100;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/recruitment", get(public_list))
        .route("/recruitment/{unit}", get(public_page))
        .route(
            "/recruitment/{unit}/settings",
            get(settings).put(save_settings),
        )
        .route("/applications", get(list).post(submit))
        .route("/applications/mine", get(mine))
        .route("/applications/{id}", get(detail).post(decide))
        .route("/applications/{id}/withdraw", post(withdraw))
}

// ---------------------------------------------------------------------------
// Who reviews
// ---------------------------------------------------------------------------

/// The corporations whose applications the viewer reviews. `None` is every corporation
/// (superadmins and HR).
pub(crate) async fn reviewer_units(
    db: &sqlx::PgPool,
    viewer: &CurrentAccount,
) -> Result<Option<Vec<Uuid>>, sqlx::Error> {
    if viewer.is_superadmin || viewer.has_permission(HR_VIEW) || viewer.has_permission(HR_ACT) {
        return Ok(None);
    }
    let mut units = org::led_units(db, viewer.account_id, false).await?;
    let groups: Vec<Uuid> = sqlx::query_scalar(
        "SELECT p.org_unit_id FROM recruitment_pages p
         JOIN group_memberships m ON m.group_id = p.recruiter_group_id
         WHERE m.account_id = $1",
    )
    .bind(viewer.account_id)
    .fetch_all(db)
    .await?;
    units.extend(groups);
    units.sort();
    units.dedup();
    Ok(Some(units))
}

/// Whether the viewer may decide applications to `unit` (HR viewers without the act
/// permission only read).
async fn may_decide(
    db: &sqlx::PgPool,
    viewer: &CurrentAccount,
    unit: Uuid,
) -> Result<bool, sqlx::Error> {
    if viewer.is_superadmin || viewer.has_permission(HR_ACT) {
        return Ok(true);
    }
    let units = org::led_units(db, viewer.account_id, false).await?;
    if units.contains(&unit) {
        return Ok(true);
    }
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM recruitment_pages p
                        JOIN group_memberships m ON m.group_id = p.recruiter_group_id
                        WHERE p.org_unit_id = $1 AND m.account_id = $2)",
    )
    .bind(unit)
    .bind(viewer.account_id)
    .fetch_one(db)
    .await
}

/// While an application is open, its reviewers may read the applicant's account and report:
/// applying shares everything with the corporation. Returns how, for the audit log.
pub(crate) async fn application_access(
    db: &sqlx::PgPool,
    viewer: &CurrentAccount,
    applicant: Uuid,
) -> Result<Option<String>, sqlx::Error> {
    if applicant == viewer.account_id {
        return Ok(None);
    }
    let units = reviewer_units(db, viewer).await?;
    let corp: Option<String> = sqlx::query_scalar(
        "SELECT u.name FROM hr_applications a JOIN org_units u ON u.id = a.org_unit_id
         WHERE a.account_id = $1 AND a.status IN ('new', 'claimed')
           AND ($2::uuid[] IS NULL OR a.org_unit_id = ANY($2))
         ORDER BY a.submitted_at DESC LIMIT 1",
    )
    .bind(applicant)
    .bind(units)
    .fetch_optional(db)
    .await?;
    Ok(corp.map(|c| format!("Application to {c}")))
}

/// A corporation page that can recruit (a corporation, not a holding corp), or 404.
async fn recruiting_unit(db: &sqlx::PgPool, unit: Uuid) -> Result<(), AdminError> {
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM org_units
                        WHERE id = $1 AND kind = 'corporation' AND NOT is_holding)",
    )
    .bind(unit)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    if ok { Ok(()) } else { Err(not_found("Page")) }
}

// ---------------------------------------------------------------------------
// Public pages
// ---------------------------------------------------------------------------

#[derive(Serialize, sqlx::FromRow)]
struct PublicPage {
    org_unit_id: Uuid,
    corporation_id: Option<i64>,
    name: String,
    alliance: Option<String>,
    headline: String,
    body: String,
    requirements: String,
    questions: i64,
}

const PUBLIC_SELECT: &str = "SELECT u.id AS org_unit_id, u.eve_id AS corporation_id, u.name,
        (SELECT a.name FROM org_units a WHERE a.id = u.parent_id AND a.kind = 'alliance') AS alliance,
        p.headline, p.body, p.requirements,
        (SELECT COUNT(*) FROM recruitment_questions q WHERE q.org_unit_id = p.org_unit_id) AS questions
     FROM recruitment_pages p JOIN org_units u ON u.id = p.org_unit_id
     WHERE p.is_open AND u.kind = 'corporation' AND NOT u.is_holding AND p.headline <> ''";

/// The open recruiting pages, for anyone (shown on the sign-in page).
async fn public_list(State(state): State<AppState>) -> Result<Json<Vec<PublicPage>>, AdminError> {
    let rows: Vec<PublicPage> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{PUBLIC_SELECT} ORDER BY u.name"
    )))
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

#[derive(Serialize, Deserialize, Clone, sqlx::FromRow, Debug, PartialEq)]
pub struct Question {
    pub kind: String,
    pub prompt: String,
    #[serde(default)]
    pub choices: Vec<String>,
    #[serde(default = "yes")]
    pub required: bool,
}

fn yes() -> bool {
    true
}

async fn questions_of(db: &sqlx::PgPool, unit: Uuid) -> Result<Vec<Question>, AdminError> {
    sqlx::query_as(
        "SELECT kind, prompt, choices, required FROM recruitment_questions
         WHERE org_unit_id = $1 ORDER BY position",
    )
    .bind(unit)
    .fetch_all(db)
    .await
    .map_err(db_error)
}

#[derive(Serialize)]
struct PublicPageView {
    #[serde(flatten)]
    page: PublicPage,
    form: Vec<Question>,
}

/// One open recruiting page and its questions, for anyone.
async fn public_page(
    State(state): State<AppState>,
    Path(unit): Path<Uuid>,
) -> Result<Json<PublicPageView>, AdminError> {
    let page: Option<PublicPage> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{PUBLIC_SELECT} AND u.id = $1"
    )))
    .bind(unit)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let page = page.ok_or_else(|| not_found("Recruiting page"))?;
    let form = questions_of(&state.db, unit).await?;
    Ok(Json(PublicPageView { page, form }))
}

// ---------------------------------------------------------------------------
// Settings (the corporation's leaders)
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default, Debug)]
pub struct PageInput {
    #[serde(default)]
    pub is_open: bool,
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub requirements: String,
    pub recruiter_group_id: Option<Uuid>,
    #[serde(default)]
    pub questions: Vec<Question>,
}

#[derive(Serialize, sqlx::FromRow)]
struct GroupOption {
    id: Uuid,
    name: String,
}

#[derive(Serialize)]
struct SettingsView {
    page: PageInput,
    groups: Vec<GroupOption>,
    updated_at: Option<DateTime<Utc>>,
}

async fn require_leader(
    state: &AppState,
    viewer: &CurrentAccount,
    unit: Uuid,
) -> Result<(), AdminError> {
    recruiting_unit(&state.db, unit).await?;
    let lead = org::can_lead(&state.db, viewer.account_id, viewer.is_superadmin, unit)
        .await
        .map_err(db_error)?;
    if lead { Ok(()) } else { Err(not_found("Page")) }
}

/// is_open, headline, body, requirements, recruiter_group_id, updated_at
type PageRow = (bool, String, String, String, Option<Uuid>, DateTime<Utc>);

async fn settings(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(unit): Path<Uuid>,
) -> Result<Json<SettingsView>, AdminError> {
    require_leader(&state, &viewer, unit).await?;
    let row: Option<PageRow> = sqlx::query_as(
        "SELECT is_open, headline, body, requirements, recruiter_group_id, updated_at
             FROM recruitment_pages WHERE org_unit_id = $1",
    )
    .bind(unit)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let questions = questions_of(&state.db, unit).await?;
    let groups: Vec<GroupOption> = sqlx::query_as("SELECT id, name FROM groups ORDER BY name")
        .fetch_all(&state.db)
        .await
        .map_err(db_error)?;
    let (page, updated_at) = match row {
        Some((is_open, headline, body, requirements, recruiter_group_id, at)) => (
            PageInput {
                is_open,
                headline,
                body,
                requirements,
                recruiter_group_id,
                questions,
            },
            Some(at),
        ),
        None => (PageInput::default(), None),
    };
    Ok(Json(SettingsView {
        page,
        groups,
        updated_at,
    }))
}

/// Trims the page and checks its limits.
pub fn validate_page(mut p: PageInput) -> Result<PageInput, String> {
    p.headline = p.headline.trim().to_string();
    p.body = p.body.trim().to_string();
    p.requirements = p.requirements.trim().to_string();
    if p.headline.chars().count() > MAX_HEADLINE {
        return Err(format!("The headline is at most {MAX_HEADLINE} characters"));
    }
    if p.body.chars().count() > MAX_TEXT || p.requirements.chars().count() > MAX_TEXT {
        return Err(format!(
            "The text and the requirements are at most {MAX_TEXT} characters each"
        ));
    }
    if p.is_open && p.headline.is_empty() {
        return Err("An open page needs a headline".into());
    }
    if p.questions.len() > MAX_QUESTIONS {
        return Err(format!("At most {MAX_QUESTIONS} questions"));
    }
    for q in &mut p.questions {
        q.prompt = q.prompt.trim().to_string();
        let n = q.prompt.chars().count();
        if n == 0 || n > MAX_PROMPT {
            return Err(format!(
                "Each question needs a text of at most {MAX_PROMPT} characters"
            ));
        }
        match q.kind.as_str() {
            "short" | "long" => q.choices.clear(),
            "choice" => {
                q.choices = q
                    .choices
                    .iter()
                    .map(|c| c.trim().to_string())
                    .filter(|c| !c.is_empty())
                    .collect();
                q.choices.dedup();
                if q.choices.len() < 2 || q.choices.len() > MAX_CHOICES {
                    return Err(format!(
                        "\"{}\" needs between 2 and {MAX_CHOICES} choices",
                        q.prompt
                    ));
                }
                if q.choices.iter().any(|c| c.chars().count() > MAX_CHOICE) {
                    return Err(format!("A choice is at most {MAX_CHOICE} characters"));
                }
            }
            _ => return Err("A question is short text, long text or a choice".into()),
        }
    }
    Ok(p)
}

async fn save_settings(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(unit): Path<Uuid>,
    Json(input): Json<PageInput>,
) -> Result<StatusCode, AdminError> {
    require_leader(&state, &viewer, unit).await?;
    let p = validate_page(input).map_err(bad)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    if let Some(g) = p.recruiter_group_id {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM groups WHERE id = $1)")
            .bind(g)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !exists {
            return Err(bad("That group doesn't exist"));
        }
    }
    sqlx::query(
        "INSERT INTO recruitment_pages
             (org_unit_id, is_open, headline, body, requirements, recruiter_group_id, updated_at, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, NOW(), $7)
         ON CONFLICT (org_unit_id) DO UPDATE SET is_open = EXCLUDED.is_open,
             headline = EXCLUDED.headline, body = EXCLUDED.body,
             requirements = EXCLUDED.requirements,
             recruiter_group_id = EXCLUDED.recruiter_group_id,
             updated_at = NOW(), updated_by = EXCLUDED.updated_by",
    )
    .bind(unit)
    .bind(p.is_open)
    .bind(&p.headline)
    .bind(&p.body)
    .bind(&p.requirements)
    .bind(p.recruiter_group_id)
    .bind(viewer.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query("DELETE FROM recruitment_questions WHERE org_unit_id = $1")
        .bind(unit)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    for (i, q) in p.questions.iter().enumerate() {
        sqlx::query(
            "INSERT INTO recruitment_questions (org_unit_id, position, kind, prompt, choices, required)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(unit)
        .bind(i as i32)
        .bind(&q.kind)
        .bind(&q.prompt)
        .bind(&q.choices)
        .bind(q.required)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "recruitment.page_saved",
        "org_unit",
        unit,
        json!({
            "is_open": p.is_open,
            "headline": p.headline,
            "recruiter_group_id": p.recruiter_group_id,
            "questions": p.questions.len(),
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Applying (the pilot)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct SubmitInput {
    org_unit_id: Uuid,
    character_id: i64,
    #[serde(default)]
    answers: Vec<String>,
}

/// Matches answers to the questions in order and checks them.
pub fn answer_form(questions: &[Question], answers: &[String]) -> Result<Vec<Value>, String> {
    if answers.len() > questions.len() {
        return Err("More answers than questions; reload the form".into());
    }
    let mut out = Vec::with_capacity(questions.len());
    for (i, q) in questions.iter().enumerate() {
        let a = answers.get(i).map(|a| a.trim()).unwrap_or_default();
        if a.is_empty() && q.required {
            return Err(format!("Answer \"{}\"", q.prompt));
        }
        if a.chars().count() > MAX_ANSWER {
            return Err(format!("An answer is at most {MAX_ANSWER} characters"));
        }
        if q.kind == "short" && a.contains('\n') {
            return Err(format!("\"{}\" takes one line", q.prompt));
        }
        if q.kind == "choice" && !a.is_empty() && !q.choices.iter().any(|c| c == a) {
            return Err(format!("Pick one of the choices for \"{}\"", q.prompt));
        }
        out.push(json!({ "prompt": q.prompt, "kind": q.kind, "answer": a }));
    }
    Ok(out)
}

/// The categories the organisation asks for (not Off) that the character doesn't share.
async fn missing_categories(
    db: &sqlx::PgPool,
    character_id: i64,
) -> Result<Vec<String>, AdminError> {
    let granted: Vec<String> = sqlx::query_scalar(
        "SELECT COALESCE(granted_scopes, '{}') FROM esi_tokens WHERE character_id = $1",
    )
    .bind(character_id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?
    .unwrap_or_default();
    let choice = scopes::scope_choice(db).await.map_err(db_error)?;
    Ok(scopes::CATEGORIES
        .iter()
        .filter(|c| scopes::grantable(&choice, c.key))
        .filter(|c| !c.scopes.iter().all(|s| granted.iter().any(|g| g == s)))
        .map(|c| c.key.to_string())
        .collect())
}

async fn submit(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Json(input): Json<SubmitInput>,
) -> Result<(StatusCode, Json<Value>), AdminError> {
    if viewer.local {
        return Err(bad("Sign in with an EVE character to apply"));
    }
    let open: Option<String> = sqlx::query_scalar(
        "SELECT u.name FROM recruitment_pages p JOIN org_units u ON u.id = p.org_unit_id
         WHERE p.org_unit_id = $1 AND p.is_open AND u.kind = 'corporation' AND NOT u.is_holding",
    )
    .bind(input.org_unit_id)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    let corp = open.ok_or_else(|| not_found("Recruiting page"))?;
    let mine: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM characters WHERE character_id = $1 AND account_id = $2)",
    )
    .bind(input.character_id)
    .bind(viewer.account_id)
    .fetch_one(&state.db)
    .await
    .map_err(db_error)?;
    if !mine {
        return Err(bad("That character isn't on your account"));
    }
    let questions = questions_of(&state.db, input.org_unit_id).await?;
    let answers = answer_form(&questions, &input.answers).map_err(bad)?;
    let missing = missing_categories(&state.db, input.character_id).await?;

    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO hr_applications (account_id, character_id, org_unit_id, answers, missing)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (account_id, org_unit_id) WHERE status IN ('new', 'claimed') DO NOTHING
         RETURNING id",
    )
    .bind(viewer.account_id)
    .bind(input.character_id)
    .bind(input.org_unit_id)
    .bind(Value::Array(answers))
    .bind(&missing)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let Some(id) = id else {
        return Err(conflict(format!(
            "You already have an open application to {corp}"
        )));
    };
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "application.submitted",
        "application",
        id,
        json!({ "org_unit_id": input.org_unit_id, "character_id": input.character_id, "missing": missing }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

#[derive(Serialize, sqlx::FromRow)]
struct MyApplication {
    id: Uuid,
    org_unit_id: Uuid,
    corporation: String,
    corporation_id: Option<i64>,
    character_name: Option<String>,
    status: String,
    answers: Value,
    missing: Vec<String>,
    submitted_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
}

/// The pilot's own applications. The reviewers' note is never shown here.
async fn mine(
    State(state): State<AppState>,
    viewer: CurrentAccount,
) -> Result<Json<Vec<MyApplication>>, AdminError> {
    let rows: Vec<MyApplication> = sqlx::query_as(
        "SELECT a.id, a.org_unit_id, u.name AS corporation, u.eve_id AS corporation_id,
                c.character_name, a.status, a.answers, a.missing, a.submitted_at, a.decided_at
         FROM hr_applications a JOIN org_units u ON u.id = a.org_unit_id
         LEFT JOIN characters c ON c.character_id = a.character_id
         WHERE a.account_id = $1 ORDER BY a.submitted_at DESC",
    )
    .bind(viewer.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(rows))
}

async fn withdraw(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let done = sqlx::query(
        "UPDATE hr_applications SET status = 'withdrawn', updated_at = NOW(), decided_at = NOW()
         WHERE id = $1 AND account_id = $2 AND status IN ('new', 'claimed')",
    )
    .bind(id)
    .bind(viewer.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?
    .rows_affected();
    if done == 0 {
        return Err(not_found("Open application"));
    }
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        "application.withdrawn",
        "application",
        id,
        json!({}),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// Reviewing
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ListQuery {
    status: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct ApplicationRow {
    id: Uuid,
    account_id: Uuid,
    org_unit_id: Uuid,
    corporation: String,
    character_id: i64,
    character_name: Option<String>,
    main_name: Option<String>,
    status: String,
    missing: Vec<String>,
    claimed_by_name: Option<String>,
    submitted_at: DateTime<Utc>,
    decided_at: Option<DateTime<Utc>>,
}

const ROW_SELECT: &str = "SELECT a.id, a.account_id, a.org_unit_id, u.name AS corporation,
        a.character_id, c.character_name,
        (SELECT m.character_name FROM characters m WHERE m.account_id = a.account_id AND m.is_main) AS main_name,
        a.status, a.missing,
        (SELECT k.character_name FROM characters k WHERE k.account_id = a.claimed_by AND k.is_main) AS claimed_by_name,
        a.submitted_at, a.decided_at
     FROM hr_applications a JOIN org_units u ON u.id = a.org_unit_id
     LEFT JOIN characters c ON c.character_id = a.character_id";

#[derive(Serialize)]
struct ListView {
    applications: Vec<ApplicationRow>,
    /// Corporations the viewer recruits for, to open their recruiting page settings.
    units: Vec<UnitOption>,
}

#[derive(Serialize, sqlx::FromRow)]
struct UnitOption {
    id: Uuid,
    name: String,
    is_open: bool,
    can_edit: bool,
}

async fn list(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Query(q): Query<ListQuery>,
) -> Result<Json<ListView>, AdminError> {
    let units = reviewer_units(&state.db, &viewer).await.map_err(db_error)?;
    let status = match q.status.as_deref() {
        None | Some("") | Some("open") => None,
        Some(s @ ("new" | "claimed" | "approved" | "rejected" | "withdrawn" | "all")) => {
            Some(s.to_string())
        }
        Some(_) => return Err(bad("Unknown status")),
    };
    let applications: Vec<ApplicationRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ROW_SELECT}
         WHERE ($1::uuid[] IS NULL OR a.org_unit_id = ANY($1))
           AND CASE WHEN $2::text IS NULL THEN a.status IN ('new', 'claimed')
                    WHEN $2 = 'all' THEN TRUE
                    ELSE a.status = $2 END
         ORDER BY a.submitted_at DESC LIMIT 500"
    )))
    .bind(&units)
    .bind(status)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    // Corporations whose page the viewer may edit: the ones they lead (all for superadmins).
    let led = org::led_units(&state.db, viewer.account_id, viewer.is_superadmin)
        .await
        .map_err(db_error)?;
    let units: Vec<UnitOption> = sqlx::query_as(
        "SELECT u.id, u.name, COALESCE(p.is_open, FALSE) AS is_open, u.id = ANY($1) AS can_edit
         FROM org_units u LEFT JOIN recruitment_pages p ON p.org_unit_id = u.id
         WHERE u.kind = 'corporation' AND NOT u.is_holding
           AND (u.id = ANY($1) OR ($2::uuid[] IS NOT NULL AND u.id = ANY($2)))
         ORDER BY u.name",
    )
    .bind(&led)
    .bind(&units)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(ListView {
        applications,
        units,
    }))
}

#[derive(Serialize, sqlx::FromRow)]
struct CharacterLine {
    character_id: i64,
    character_name: String,
    corporation_id: i64,
    corporation: Option<String>,
    is_main: bool,
}

#[derive(Serialize)]
struct DetailView {
    #[serde(flatten)]
    row: ApplicationRow,
    answers: Value,
    note: String,
    decided_by_name: Option<String>,
    characters: Vec<CharacterLine>,
    can_decide: bool,
}

/// One application for its reviewers, or 404.
async fn reviewable(
    state: &AppState,
    viewer: &CurrentAccount,
    id: Uuid,
) -> Result<ApplicationRow, AdminError> {
    let units = reviewer_units(&state.db, viewer).await.map_err(db_error)?;
    let row: Option<ApplicationRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "{ROW_SELECT} WHERE a.id = $1 AND ($2::uuid[] IS NULL OR a.org_unit_id = ANY($2))"
    )))
    .bind(id)
    .bind(&units)
    .fetch_optional(&state.db)
    .await
    .map_err(db_error)?;
    // Nobody reviews their own application.
    row.filter(|r| r.account_id != viewer.account_id)
        .ok_or_else(|| not_found("Application"))
}

async fn detail(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    Path(id): Path<Uuid>,
) -> Result<Json<DetailView>, AdminError> {
    let row = reviewable(&state, &viewer, id).await?;
    let (answers, note, decided_by): (Value, String, Option<Uuid>) =
        sqlx::query_as("SELECT answers, note, decided_by FROM hr_applications WHERE id = $1")
            .bind(id)
            .fetch_one(&state.db)
            .await
            .map_err(db_error)?;
    let decided_by_name: Option<String> = match decided_by {
        Some(a) => sqlx::query_scalar(
            "SELECT character_name FROM characters WHERE account_id = $1 AND is_main",
        )
        .bind(a)
        .fetch_optional(&state.db)
        .await
        .map_err(db_error)?,
        None => None,
    };
    let characters: Vec<CharacterLine> = sqlx::query_as(
        "SELECT c.character_id, c.character_name, c.corporation_id,
                (SELECT n.name FROM eve_entity_names n WHERE n.id = c.corporation_id) AS corporation,
                c.is_main
         FROM characters c WHERE c.account_id = $1
         ORDER BY c.is_main DESC, c.character_name",
    )
    .bind(row.account_id)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    let can_decide = may_decide(&state.db, &viewer, row.org_unit_id)
        .await
        .map_err(db_error)?;
    Ok(Json(DetailView {
        row,
        answers,
        note,
        decided_by_name,
        characters,
        can_decide,
    }))
}

#[derive(Deserialize)]
struct DecideInput {
    action: String,
    note: Option<String>,
}

/// The status an action moves an application to, from the one it has.
pub fn next_status(action: &str, from: &str) -> Result<&'static str, &'static str> {
    let open = matches!(from, "new" | "claimed");
    match action {
        "claim" if from == "new" => Ok("claimed"),
        "release" if from == "claimed" => Ok("new"),
        "approve" if open => Ok("approved"),
        "reject" if open => Ok("rejected"),
        "claim" | "release" | "approve" | "reject" => {
            Err("The application has moved on; reload it")
        }
        _ => Err("Unknown action"),
    }
}

async fn decide(
    State(state): State<AppState>,
    viewer: CurrentAccount,
    ClientIp(ip): ClientIp,
    Path(id): Path<Uuid>,
    Json(input): Json<DecideInput>,
) -> Result<StatusCode, AdminError> {
    let row = reviewable(&state, &viewer, id).await?;
    if !may_decide(&state.db, &viewer, row.org_unit_id)
        .await
        .map_err(db_error)?
    {
        return Err((
            StatusCode::FORBIDDEN,
            "You can read this application but not decide it".into(),
        ));
    }
    let note = input.note.map(|n| n.trim().to_string());
    if note.as_ref().is_some_and(|n| n.chars().count() > MAX_TEXT) {
        return Err(bad(format!("The note is at most {MAX_TEXT} characters")));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let status: String =
        sqlx::query_scalar("SELECT status FROM hr_applications WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
    let action = input.action.as_str();
    if action == "note" {
        let note = note.ok_or_else(|| bad("Write a note"))?;
        sqlx::query("UPDATE hr_applications SET note = $2, updated_at = NOW() WHERE id = $1")
            .bind(id)
            .bind(&note)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    } else {
        let to = next_status(action, &status).map_err(conflict)?;
        let decided = matches!(to, "approved" | "rejected");
        sqlx::query(
            "UPDATE hr_applications SET status = $2,
                 claimed_by = CASE WHEN $2 = 'claimed' THEN $3 WHEN $2 = 'new' THEN NULL ELSE claimed_by END,
                 decided_by = CASE WHEN $4 THEN $3 ELSE decided_by END,
                 decided_at = CASE WHEN $4 THEN NOW() ELSE decided_at END,
                 note = COALESCE($5, note), updated_at = NOW()
             WHERE id = $1",
        )
        .bind(id)
        .bind(to)
        .bind(viewer.account_id)
        .bind(decided)
        .bind(&note)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    }
    let event = match action {
        "claim" => "application.claimed",
        "release" => "application.released",
        "approve" => "application.approved",
        "reject" => "application.rejected",
        _ => "application.noted",
    };
    audit(
        &mut tx,
        viewer.account_id,
        ip,
        event,
        "application",
        id,
        json!({ "org_unit_id": row.org_unit_id, "applicant": row.account_id, "from": status }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(kind: &str, prompt: &str, choices: &[&str], required: bool) -> Question {
        Question {
            kind: kind.into(),
            prompt: prompt.into(),
            choices: choices.iter().map(|c| c.to_string()).collect(),
            required,
        }
    }

    #[test]
    fn statuses_move_one_way() {
        assert_eq!(next_status("claim", "new"), Ok("claimed"));
        assert_eq!(next_status("release", "claimed"), Ok("new"));
        assert_eq!(next_status("approve", "new"), Ok("approved"));
        assert_eq!(next_status("reject", "claimed"), Ok("rejected"));
        assert!(next_status("claim", "claimed").is_err());
        assert!(next_status("approve", "rejected").is_err());
        assert!(next_status("reject", "withdrawn").is_err());
        assert!(next_status("release", "new").is_err());
        assert_eq!(next_status("delete", "new"), Err("Unknown action"));
    }

    #[test]
    fn answers_follow_the_form() {
        let form = vec![
            q("short", "Timezone?", &[], true),
            q("choice", "Main role?", &["DPS", "Logi"], true),
            q("long", "Anything else?", &[], false),
        ];
        let ok = answer_form(&form, &["EU".into(), "Logi".into()]).unwrap();
        assert_eq!(ok.len(), 3);
        assert_eq!(ok[1]["answer"], "Logi");
        assert_eq!(ok[2]["answer"], "");
        assert!(
            answer_form(&form, &["".into(), "Logi".into()]).is_err(),
            "required"
        );
        assert!(
            answer_form(&form, &["EU".into(), "Tackle".into()]).is_err(),
            "not a choice"
        );
        assert!(
            answer_form(&form, &["E\nU".into(), "DPS".into()]).is_err(),
            "one line"
        );
        assert!(
            answer_form(&form, &["a".into(), "DPS".into(), "b".into(), "c".into()]).is_err(),
            "extra answers"
        );
    }

    #[test]
    fn pages_are_checked() {
        let open_without_headline = PageInput {
            is_open: true,
            ..Default::default()
        };
        assert!(validate_page(open_without_headline).is_err());
        let p = validate_page(PageInput {
            is_open: true,
            headline: "  We fly at night  ".into(),
            questions: vec![
                q("choice", "Role", &[" DPS ", "", "Logi"], true),
                q("short", "Name", &["ignored"], false),
            ],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(p.headline, "We fly at night");
        assert_eq!(p.questions[0].choices, vec!["DPS", "Logi"]);
        assert!(p.questions[1].choices.is_empty());
        assert!(
            validate_page(PageInput {
                questions: vec![q("choice", "Role", &["DPS"], true)],
                ..Default::default()
            })
            .is_err(),
            "a choice needs two options"
        );
        assert!(
            validate_page(PageInput {
                questions: vec![q("date", "When", &[], true)],
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            validate_page(PageInput {
                questions: (0..=MAX_QUESTIONS)
                    .map(|_| q("short", "x", &[], true))
                    .collect(),
                ..Default::default()
            })
            .is_err()
        );
    }
}
