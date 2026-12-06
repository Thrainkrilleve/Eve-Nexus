// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

//! Home pages: the "about" text and the updates feed of each org unit (migration 0010).
//!
//! - Anyone who can see a unit (`org::can_see`) reads its feed. Units they can't see answer 404.
//! - Leaders of the unit or of any unit above it (`org::can_lead`) post, edit, pin and delete
//!   updates and edit the about text. Every change needs a same-origin request and is written to
//!   the audit log.
//! - Bodies are Markdown. The web app renders a small, fixed subset and never raw HTML.

use crate::{
    AppState,
    admin::{AdminError, audit, bad, db_error, not_found},
    client_ip::ClientIp,
    org,
    session::{self, CurrentAccount},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, put},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Updates returned per feed: pinned ones plus the newest.
const FEED_LIMIT: i64 = 50;
const TITLE_MAX: usize = 120;
const BODY_MAX: usize = 20_000;
const ABOUT_MAX: usize = 4_000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/org/units/{id}/posts", get(feed).post(create_post))
        .route("/org/units/{id}/about", put(update_about))
        .route("/org/posts/{id}", put(update_post).delete(delete_post))
}

#[derive(Serialize, sqlx::FromRow)]
struct PostView {
    id: Uuid,
    title: String,
    body: String,
    pinned: bool,
    author_character_id: Option<i64>,
    author_name: Option<String>,
    edited_by_name: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct Feed {
    can_edit: bool,
    posts: Vec<PostView>,
}

async fn require_see(
    state: &AppState,
    account: &CurrentAccount,
    unit: Uuid,
) -> Result<(), AdminError> {
    if org::can_see(&state.db, account.account_id, account.is_superadmin, unit)
        .await
        .map_err(db_error)?
    {
        Ok(())
    } else {
        Err(not_found("Page"))
    }
}

/// Leaders only. Someone who can see the page but not lead it gets 403; anyone else 404.
async fn require_lead(
    state: &AppState,
    account: &CurrentAccount,
    headers: &HeaderMap,
    unit: Uuid,
) -> Result<(), AdminError> {
    session::require_same_origin(headers, &state.config.public_origin())?;
    require_see(state, account, unit).await?;
    if org::can_lead(&state.db, account.account_id, account.is_superadmin, unit)
        .await
        .map_err(db_error)?
    {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "Only this page's leaders can change it".into(),
        ))
    }
}

/// Trimmed title and body, checked against the limits.
fn clean_post(title: &str, body: &str) -> Result<(String, String), AdminError> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > TITLE_MAX {
        return Err(bad(format!("Title must be 1-{TITLE_MAX} characters")));
    }
    let body = body.trim_end();
    if body.chars().count() > BODY_MAX {
        return Err(bad(format!(
            "The text can be at most {BODY_MAX} characters"
        )));
    }
    Ok((title.to_string(), body.to_string()))
}

async fn feed(
    State(state): State<AppState>,
    account: CurrentAccount,
    Path(unit): Path<Uuid>,
) -> Result<Json<Feed>, AdminError> {
    require_see(&state, &account, unit).await?;
    let can_edit = org::can_lead(&state.db, account.account_id, account.is_superadmin, unit)
        .await
        .map_err(db_error)?;
    let posts: Vec<PostView> = sqlx::query_as(
        "SELECT p.id, p.title, p.body, p.pinned, p.author_character_id,
                a.character_name AS author_name, e.character_name AS edited_by_name,
                p.created_at, p.updated_at
         FROM home_posts p
         LEFT JOIN characters a ON a.character_id = p.author_character_id
         LEFT JOIN characters e ON e.account_id = p.edited_by AND e.is_main
         WHERE p.org_unit_id = $1
         ORDER BY p.pinned DESC, p.created_at DESC
         LIMIT $2",
    )
    .bind(unit)
    .bind(FEED_LIMIT)
    .fetch_all(&state.db)
    .await
    .map_err(db_error)?;
    Ok(Json(Feed { can_edit, posts }))
}

#[derive(Deserialize)]
struct PostInput {
    title: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    pinned: bool,
}

#[derive(Serialize)]
struct Created {
    id: Uuid,
}

async fn create_post(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(unit): Path<Uuid>,
    Json(input): Json<PostInput>,
) -> Result<(StatusCode, Json<Created>), AdminError> {
    require_lead(&state, &account, &headers, unit).await?;
    let (title, body) = clean_post(&input.title, &input.body)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO home_posts (org_unit_id, author_account_id, author_character_id, title, body, pinned)
         VALUES ($1, $2,
                 (SELECT character_id FROM characters WHERE account_id = $2 AND is_main),
                 $3, $4, $5)
         RETURNING id",
    )
    .bind(unit)
    .bind(account.account_id)
    .bind(&title)
    .bind(&body)
    .bind(input.pinned)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "home.post_created",
        "home_post",
        id,
        serde_json::json!({ "org_unit_id": unit, "title": title, "pinned": input.pinned }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

async fn post_unit(state: &AppState, post: Uuid) -> Result<Uuid, AdminError> {
    sqlx::query_scalar("SELECT org_unit_id FROM home_posts WHERE id = $1")
        .bind(post)
        .fetch_optional(&state.db)
        .await
        .map_err(db_error)?
        .ok_or_else(|| not_found("Update"))
}

async fn update_post(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(input): Json<PostInput>,
) -> Result<StatusCode, AdminError> {
    let unit = post_unit(&state, id).await?;
    require_lead(&state, &account, &headers, unit).await?;
    let (title, body) = clean_post(&input.title, &input.body)?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let before: Option<(String, bool)> =
        sqlx::query_as("SELECT title, pinned FROM home_posts WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let Some((old_title, old_pinned)) = before else {
        return Err(not_found("Update"));
    };
    sqlx::query(
        "UPDATE home_posts SET title = $2, body = $3, pinned = $4, edited_by = $5, updated_at = NOW()
         WHERE id = $1",
    )
    .bind(id)
    .bind(&title)
    .bind(&body)
    .bind(input.pinned)
    .bind(account.account_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "home.post_updated",
        "home_post",
        id,
        serde_json::json!({
            "org_unit_id": unit,
            "title": { "from": old_title, "to": title },
            "pinned": { "from": old_pinned, "to": input.pinned },
        }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_post(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, AdminError> {
    let unit = post_unit(&state, id).await?;
    require_lead(&state, &account, &headers, unit).await?;
    let mut tx = state.db.begin().await.map_err(db_error)?;
    let title: Option<String> =
        sqlx::query_scalar("DELETE FROM home_posts WHERE id = $1 RETURNING title")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let Some(title) = title else {
        return Err(not_found("Update"));
    };
    audit(
        &mut tx,
        account.account_id,
        ip,
        "home.post_deleted",
        "home_post",
        id,
        serde_json::json!({ "org_unit_id": unit, "title": title }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct AboutInput {
    about: String,
}

async fn update_about(
    State(state): State<AppState>,
    account: CurrentAccount,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Path(unit): Path<Uuid>,
    Json(input): Json<AboutInput>,
) -> Result<StatusCode, AdminError> {
    require_lead(&state, &account, &headers, unit).await?;
    let about = input.about.trim();
    if about.chars().count() > ABOUT_MAX {
        return Err(bad(format!(
            "The about text can be at most {ABOUT_MAX} characters"
        )));
    }
    let mut tx = state.db.begin().await.map_err(db_error)?;
    sqlx::query("UPDATE org_units SET about = $2, updated_at = NOW() WHERE id = $1")
        .bind(unit)
        .bind(about)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    audit(
        &mut tx,
        account.account_id,
        ip,
        "home.about_updated",
        "org_unit",
        unit,
        serde_json::json!({ "length": about.chars().count() }),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posts_are_trimmed_and_limited() {
        assert_eq!(
            clean_post("  Fleet tonight ", "Form up at 19:00\n\n").unwrap(),
            ("Fleet tonight".to_string(), "Form up at 19:00".to_string())
        );
        assert!(clean_post("   ", "x").is_err());
        assert!(clean_post(&"t".repeat(121), "x").is_err());
        assert!(clean_post("ok", &"b".repeat(20_001)).is_err());
        assert!(clean_post("ok", "").is_ok());
    }
}
