// SPDX-FileCopyrightText: 2026 Thrainkrilleve
// SPDX-License-Identifier: AGPL-3.0-only

use crate::session::CurrentAccount;
use axum::{
    extract::Request,
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};

/// Route-group middleware for Axum 0.8 (not yet mounted; handlers currently use
/// `CurrentAccount::require`):
/// .route_layer(axum::middleware::from_fn(|acc, req, next| rbac::require_perm("hr.audit.view", acc, req, next)))
#[allow(dead_code)]
pub async fn require_perm(
    permission: &'static str,
    account: CurrentAccount,
    req: Request,
    next: Next,
) -> Response {
    if !account.has_permission(permission) {
        return (
            StatusCode::FORBIDDEN,
            format!("Missing required permission: {permission}"),
        )
            .into_response();
    }

    next.run(req).await
}
