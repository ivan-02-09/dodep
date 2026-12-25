use axum::{
    extract::State,
    http::{header, HeaderMap, Request, StatusCode},
    middleware::Next,
    response::Response,
};
use jwt_simple::{
    algorithms::EdDSAPublicKeyLike,
    common::VerificationOptions,
};
use serde::Deserialize;

use crate::state::AppState;

#[derive(Clone, Debug)]
pub struct AuthUser {
    pub id: i64,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct CustomClaims {
    #[serde(default)]
    token_type: String,
    #[serde(default)]
    roles: String,
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let v = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = v.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("bearer") {
        Some(token.trim())
    } else {
        None
    }
}

fn parse_roles(raw: Option<&str>) -> Vec<String> {
    raw.unwrap_or("")
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .collect()
}

pub async fn require_auth(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut req: Request<axum::body::Body>,
    next: Next,
) -> Result<Response, StatusCode> {
    // Use the key decoded once at startup — no per-request decode/alloc.
    let key = state
        .auth_public_key()
        .ok_or(StatusCode::SERVICE_UNAVAILABLE)?;

    let token = bearer_token(&headers).ok_or(StatusCode::UNAUTHORIZED)?;

    // Enforce issuer to match the Go auth service.
    let options = VerificationOptions {
        allowed_issuers: Some(["opus-casino-auth".to_string()].into_iter().collect()),
        ..Default::default()
    };

    let claims = key
        .verify_token::<CustomClaims>(token, Some(options))
        .map_err(|_| StatusCode::UNAUTHORIZED)?;

    // Go auth service sets subject = user_id (string-encoded bigint).
    let user_id: i64 = claims
        .subject
        .as_deref()
        .ok_or(StatusCode::UNAUTHORIZED)?
        .parse()
        .map_err(|_| StatusCode::UNAUTHORIZED)?;

    // Roles are optional in MVP: read from "roles" (comma-separated) if present.
    if !claims.custom.token_type.is_empty() && claims.custom.token_type != "access" {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let roles = parse_roles(Some(claims.custom.roles.as_str()));

    req.extensions_mut().insert(AuthUser { id: user_id, roles });
    Ok(next.run(req).await)
}

pub fn require_admin(user: &AuthUser) -> Result<(), StatusCode> {
    if user
        .roles
        .iter()
        .any(|r| r == "admin" || r == "super_admin")
    {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}
