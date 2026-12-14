//! Auth routes — OWNED BY AGENT R3.
//! Port of src/pages/api/auth/** — JWT sign/verify + bcrypt. PARITY: same
//! token claims + secret (see config.rs jwt_secret note) so existing
//! localStorage sessions keep working; same response bodies.
//!
//! Secret parity: Node signs with `AUTH_SECRET_KEY` (login.ts, via
//! clientConfig.ts) and verifies with `SECRET_KEY` (me.ts/register.ts); both
//! resolve to `process.env.JWT_SECRET || 'your-secret-key'`, so a single
//! `state.cfg.jwt_secret` covers sign + verify.
//! Claims parity: `jwt.sign(payload, secret)` (default HS256, no `exp`) where
//! payload = { id, userName, role, firstName, lastName, isActive }. jsonwebtoken
//! adds `iat` to the SIGNED token by default, but the response `user` object is
//! the pre-sign payload WITHOUT `iat`. `me` echoes the DECODED token verbatim
//! (so its `user` DOES include `iat`) — matches Node returning `jwt.verify(...)`.

use std::collections::HashSet;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::{Json, Router};
use jsonwebtoken::{
    decode, encode, get_current_timestamp, Algorithm, DecodingKey, EncodingKey, Header, Validation,
};
use serde_json::{json, Value};
use std::collections::HashMap;

use crate::error::ApiError;
use crate::models::{Role, User};
use crate::state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/login", any(login))
        .route("/logout", any(logout))
        .route("/me", any(me))
        .route("/register", any(register))
        .route("/users", any(users_collection))
        .route("/users/update", any(update_user_body))
        .route("/users/delete", any(delete_user_body))
        .route("/users/{id}", any(user_by_id))
}

/// PARITY: `res.setHeader('Allow',[allow]); res.status(405).end(`Method ${m} Not Allowed`)`
/// — plain-text body, single Allow header.
fn method_not_allowed(method: &Method, allow: &str) -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        [(header::ALLOW, allow)],
        format!("Method {} Not Allowed", method.as_str()),
    )
        .into_response()
}

fn normalize_role_str(raw: &str) -> Option<&'static str> {
    match raw.trim().to_uppercase().replace([' ', '-'], "_").as_str() {
        "SUPER_ADMIN" | "SUPERADMIN" => Some("SUPER_ADMIN"),
        "ADMIN" => Some("ADMIN"),
        "OPERATOR" => Some("OPERATOR"),
        "COLLECTOR" => Some("COLLECTOR"),
        _ => None,
    }
}

fn role_to_str(role: Role) -> &'static str {
    match role {
        Role::SuperAdmin => "SUPER_ADMIN",
        Role::Admin => "ADMIN",
        Role::Operator => "OPERATOR",
        Role::Collector => "COLLECTOR",
    }
}

/// The `payload` object Node builds for the token + response body.
/// NOTE: no password (never leaks), no dates — matches Node exactly.
fn user_payload(u: &User) -> Value {
    json!({
        "id": u.id.clone(),
        "userName": u.username.clone(),
        "role": u.role,
        "firstName": u.first_name.clone(),
        "lastName": u.last_name.clone(),
        "isActive": u.is_active,
    })
}

/// `jwt.sign(payload, secret)` — HS256, no expiry. jsonwebtoken (like the Node
/// lib) stamps `iat`; we add it to the signed claims but NOT to the returned
/// `user` object (parity with Node returning the raw `payload`).
fn sign_token(state: &AppState, payload: &Value) -> Result<String, ApiError> {
    let mut claims = payload.clone();
    if let Value::Object(map) = &mut claims {
        map.insert("iat".to_string(), json!(get_current_timestamp()));
    }
    encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(state.cfg.jwt_secret.as_bytes()),
    )
    .map_err(ApiError::internal)
}

fn bad_request_missing() -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({ "error": "Missing username or password" })),
    )
        .into_response()
}

/// PARITY: Node handlers' own catch → `res.status(500).json({ error: 'Internal
/// server error' })` (no `details`, unlike the generic error.rs envelope).
fn internal_error() -> Response {
    ApiError::msg(500, "Internal server error").into_response()
}

// ---- /api/auth/login (GET; query userName + password) ----------------------
async fn login(
    method: Method,
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if method != Method::GET {
        // PARITY: login only handles GET but advertises Allow: POST.
        return method_not_allowed(&method, "POST");
    }
    let user_name = q.get("userName").map(String::as_str).unwrap_or("");
    let password = q.get("password").map(String::as_str).unwrap_or("");
    if user_name.is_empty() || password.is_empty() {
        return bad_request_missing();
    }

    let found = sqlx::query_as::<_, User>(r#"SELECT * FROM "User" WHERE "username" = $1"#)
        .bind(user_name)
        .fetch_optional(&state.db)
        .await;
    let user = match found {
        Ok(Some(u)) => u,
        Ok(None) => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "Invalid credentials" })),
            )
                .into_response()
        }
        Err(_) => return internal_error(),
    };

    // bcryptjs $2a$/$2b$ hashes verify with the rust bcrypt crate.
    // Offload CPU-intensive bcrypt verification to blocking threadpool to prevent Tokio worker starvation.
    let pwd_owned = password.to_string();
    let hash_owned = user.password.clone();
    let is_match = tokio::task::spawn_blocking(move || bcrypt::verify(&pwd_owned, &hash_owned).unwrap_or(false))
        .await
        .unwrap_or(false);
    if !is_match {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid credentials" })),
        )
            .into_response();
    }

    let label = {
        let full = format!("{} {}", user.first_name.trim(), user.last_name.trim()).trim().to_string();
        if !full.is_empty() {
            full
        } else {
            user.username.clone()
        }
    };
    *state.active_user_label.write().await = Some(label);

    let payload = user_payload(&user);
    match sign_token(&state, &payload) {
        Ok(token) => (
            StatusCode::OK,
            Json(json!({ "token": token, "user": payload })),
        )
            .into_response(),
        Err(e) => e.into_response(),
    }
}

// ---- /api/auth/logout (any method) -----------------------------------------
async fn logout() -> Response {
    // PARITY: no method check, no session — always 200 { success: true }.
    (StatusCode::OK, Json(json!({ "success": true }))).into_response()
}

// ---- /api/auth/me (any method; Bearer header or ?token=) -------------------
async fn me(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    // PARITY: `if (authorization && startsWith('Bearer ')) token = split(' ')[1]
    //          else if (query.token) token = query.token`.
    let mut token: Option<String> = None;
    if let Some(auth) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        && auth.starts_with("Bearer ")
    {
        token = Some(auth.split(' ').nth(1).unwrap_or("").to_string());
    }
    if token.is_none()
        && let Some(t) = q.get("token")
    {
        token = Some(t.clone());
    }
    // `if (!token)` — an empty string is falsy too.
    let token = token.unwrap_or_default();
    if token.is_empty() {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "No token provided" })),
        )
            .into_response();
    }

    // Loosest validation: verify HS256 signature only. Node tokens carry no
    // `exp`/`aud`/`nbf`, so requiring them (the jsonwebtoken default) would
    // reject valid sessions.
    let mut validation = Validation::new(Algorithm::HS256);
    validation.required_spec_claims = HashSet::new();
    validation.validate_exp = false;
    validation.validate_nbf = false;
    validation.validate_aud = false;

    match decode::<Value>(
        &token,
        &DecodingKey::from_secret(state.cfg.jwt_secret.as_bytes()),
        &validation,
    ) {
        // Echo decoded claims verbatim (includes `iat`) — parity with
        // `return res.status(200).json({ user })`.
        Ok(data) => {
            if let Some(obj) = data.claims.as_object() {
                let first = obj.get("firstName").and_then(Value::as_str).unwrap_or("").trim();
                let last = obj.get("lastName").and_then(Value::as_str).unwrap_or("").trim();
                let uname = obj
                    .get("userName")
                    .or_else(|| obj.get("username"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let full = format!("{first} {last}").trim().to_string();
                let label = if !full.is_empty() { full } else { uname.to_string() };
                if !label.is_empty() {
                    *state.active_user_label.write().await = Some(label);
                }
            }
            (StatusCode::OK, Json(json!({ "user": data.claims }))).into_response()
        }
        Err(_) => (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Invalid token" })),
        )
            .into_response(),
    }
}

// ---- /api/auth/register (POST; JSON body) ----------------------------------
async fn register(method: Method, State(state): State<AppState>, body: Bytes) -> Response {
    if method != Method::POST {
        return method_not_allowed(&method, "POST");
    }
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let user_name = body
        .get("userName")
        .or_else(|| body.get("username"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    // PARITY: `firstName || ''` / `lastName || ''`.
    let first_name = body.get("firstName").and_then(Value::as_str).unwrap_or("");
    let last_name = body.get("lastName").and_then(Value::as_str).unwrap_or("");
    let role = body
        .get("role")
        .and_then(Value::as_str)
        .and_then(normalize_role_str)
        .unwrap_or("COLLECTOR");
    let is_active = body.get("isActive").and_then(Value::as_bool).unwrap_or(true);

    if user_name.is_empty() || password.is_empty() {
        return bad_request_missing();
    }

    // Existence check first (matches Node's findUnique → 409).
    let existing = sqlx::query_scalar::<_, String>(r#"SELECT "id" FROM "User" WHERE "username" = $1"#)
        .bind(user_name)
        .fetch_optional(&state.db)
        .await;
    match existing {
        Ok(Some(_)) => {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": "Username already exists" })),
            )
                .into_response()
        }
        Ok(None) => {}
        Err(_) => return internal_error(),
    }

    // PARITY: `bcrypt.hash(password, 10)` — cost 10 (NOT the crate DEFAULT_COST 12).
    let pwd_owned = password.to_string();
    let hashed = match tokio::task::spawn_blocking(move || bcrypt::hash(&pwd_owned, 10)).await {
        Ok(Ok(h)) => h,
        _ => return internal_error(),
    };
    // id: Prisma @default(uuid()) is app-side; role GUEST/specified; isActive default true;
    // createdAt = new Date(); updatedAt (@updatedAt) = now() on create.
    let id = uuid::Uuid::new_v4().to_string();
    let now = crate::services::now_naive();
    let inserted = sqlx::query_as::<_, User>(
        r#"INSERT INTO "User"
             ("id","username","password","firstName","lastName","isActive","role","dirty","createdAt","updatedAt")
           VALUES ($1,$2,$3,$4,$5,$6,$7,true,$8,$8)
           RETURNING *"#,
    )
    .bind(&id)
    .bind(user_name)
    .bind(&hashed)
    .bind(first_name)
    .bind(last_name)
    .bind(is_active)
    .bind(role)
    .bind(now)
    .fetch_one(&state.db)
    .await;
    let user = match inserted {
        Ok(u) => u,
        Err(_) => return internal_error(),
    };

    // Asynchronously push new user to upstream Car/ATC
    let state_push = state.clone();
    let user_push = user.clone();
    tokio::spawn(async move {
        if crate::services::push_user_to_upstream(&state_push, &user_push).await {
            let _ = sqlx::query(r#"UPDATE "User" SET "dirty" = false WHERE "id" = $1"#)
                .bind(&user_push.id)
                .execute(&state_push.db)
                .await;
        }
    });

    let label = {
        let full = format!("{} {}", user.first_name.trim(), user.last_name.trim()).trim().to_string();
        if !full.is_empty() {
            full
        } else {
            user.username.clone()
        }
    };
    *state.active_user_label.write().await = Some(label);

    let payload = user_payload(&user);
    match sign_token(&state, &payload) {
        Ok(token) => (
            StatusCode::CREATED,
            Json(json!({ "token": token, "user": payload })),
        )
            .into_response(),
        Err(e) => e.into_response(),
    }
}

// ---- /api/auth/users (GET: list, POST: create) -----------------------------
async fn users_collection(
    method: Method,
    State(state): State<AppState>,
    body: Bytes,
) -> Response {
    match method {
        Method::GET => list_users(State(state)).await,
        Method::POST => register(Method::POST, State(state), body).await,
        _ => method_not_allowed(&method, "GET, POST"),
    }
}

async fn list_users(State(state): State<AppState>) -> Response {
    let rows = sqlx::query_as::<_, User>(r#"SELECT * FROM "User" ORDER BY "createdAt" DESC"#)
        .fetch_all(&state.db)
        .await;
    match rows {
        Ok(users) => {
            let list: Vec<Value> = users
                .iter()
                .map(|u| {
                    json!({
                        "id": u.id,
                        "userName": u.username,
                        "username": u.username,
                        "role": u.role,
                        "firstName": u.first_name,
                        "lastName": u.last_name,
                        "isActive": u.is_active,
                        "createdAt": u.created_at.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
                        "updatedAt": u.updated_at.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
                    })
                })
                .collect();
            (StatusCode::OK, Json(json!({ "users": list }))).into_response()
        }
        Err(e) => {
            eprintln!("Failed to fetch users: {e}");
            internal_error()
        }
    }
}

// ---- /api/auth/users/update (POST) -----------------------------------------
async fn update_user_body(State(state): State<AppState>, body: Bytes) -> Response {
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Missing user id" })),
        )
            .into_response();
    }

    let existing = sqlx::query_as::<_, User>(r#"SELECT * FROM "User" WHERE "id" = $1"#)
        .bind(id)
        .fetch_optional(&state.db)
        .await;
    let user = match existing {
        Ok(Some(u)) => u,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "User not found" })),
            )
                .into_response()
        }
        Err(_) => return internal_error(),
    };

    let user_name = body
        .get("userName")
        .or_else(|| body.get("username"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&user.username);
    if user_name.chars().any(char::is_whitespace) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Username cannot contain spaces" })),
        )
            .into_response();
    }
    let first_name = body
        .get("firstName")
        .and_then(Value::as_str)
        .unwrap_or(&user.first_name);
    let last_name = body
        .get("lastName")
        .and_then(Value::as_str)
        .unwrap_or(&user.last_name);
    let is_active = body
        .get("isActive")
        .and_then(Value::as_bool)
        .unwrap_or(user.is_active);
    let role = body
        .get("role")
        .and_then(Value::as_str)
        .and_then(normalize_role_str)
        .unwrap_or_else(|| role_to_str(user.role));

    let password_hash = if let Some(new_pwd) = body
        .get("password")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
    {
        let pwd_owned = new_pwd.to_string();
        match tokio::task::spawn_blocking(move || bcrypt::hash(&pwd_owned, 10)).await {
            Ok(Ok(h)) => h,
            _ => return internal_error(),
        }
    } else {
        user.password.clone()
    };

    let now = crate::services::now_naive();
    let updated = sqlx::query_as::<_, User>(
        r#"UPDATE "User"
           SET "username" = $1, "firstName" = $2, "lastName" = $3, "isActive" = $4, "role" = $5, "password" = $6, "dirty" = true, "updatedAt" = $8
           WHERE "id" = $7
           RETURNING *"#,
    )
    .bind(user_name)
    .bind(first_name)
    .bind(last_name)
    .bind(is_active)
    .bind(role)
    .bind(password_hash)
    .bind(id)
    .bind(now)
    .fetch_one(&state.db)
    .await;

    match updated {
        Ok(u) => {
            let state_push = state.clone();
            let user_push = u.clone();
            tokio::spawn(async move {
                if crate::services::push_user_to_upstream(&state_push, &user_push).await {
                    let _ = sqlx::query(r#"UPDATE "User" SET "dirty" = false WHERE "id" = $1"#)
                        .bind(&user_push.id)
                        .execute(&state_push.db)
                        .await;
                }
            });

            (
                StatusCode::OK,
                Json(json!({ "success": true, "user": user_payload(&u) })),
            )
                .into_response()
        }
        Err(e) => {
            eprintln!("Failed to update user: {e}");
            internal_error()
        }
    }
}

// ---- /api/auth/users/delete (POST) -----------------------------------------
async fn delete_user_body(State(state): State<AppState>, body: Bytes) -> Response {
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    if id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Missing user id" })),
        )
            .into_response();
    }

    let user = match sqlx::query_as::<_, User>(r#"SELECT * FROM "User" WHERE "id" = $1"#)
        .bind(id)
        .fetch_optional(&state.db)
        .await
    {
        Ok(Some(u)) => u,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({ "error": "User not found" })),
            )
                .into_response();
        }
        Err(e) => {
            eprintln!("Failed to find user: {e}");
            return internal_error();
        }
    };

    if matches!(user.role, Role::SuperAdmin | Role::Admin) {
        let admin_count: Option<i64> = sqlx::query_scalar(
            r#"SELECT COUNT(*) FROM "User" WHERE "role" IN ('SUPER_ADMIN', 'ADMIN')"#,
        )
        .fetch_one(&state.db)
        .await
        .unwrap_or(None);

        if admin_count.unwrap_or(0) <= 1 {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "Cannot delete the only remaining admin" })),
            )
                .into_response();
        }
    }

    let res = sqlx::query(r#"DELETE FROM "User" WHERE "id" = $1"#)
        .bind(id)
        .execute(&state.db)
        .await;

    match res {
        Ok(_) => {
            let state_del = state.clone();
            let username = user.username.clone();
            tokio::spawn(async move {
                crate::services::delete_user_from_upstream(&state_del, &username).await;
            });

            (StatusCode::OK, Json(json!({ "success": true }))).into_response()
        }
        Err(e) => {
            eprintln!("Failed to delete user: {e}");
            internal_error()
        }
    }
}

// ---- /api/auth/users/{id} (GET, PUT, PATCH, DELETE) ------------------------
async fn user_by_id(
    method: Method,
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    match method {
        Method::GET => {
            let found = sqlx::query_as::<_, User>(r#"SELECT * FROM "User" WHERE "id" = $1"#)
                .bind(&id)
                .fetch_optional(&state.db)
                .await;
            match found {
                Ok(Some(u)) => (StatusCode::OK, Json(json!({ "user": user_payload(&u) }))).into_response(),
                Ok(None) => (
                    StatusCode::NOT_FOUND,
                    Json(json!({ "error": "User not found" })),
                )
                    .into_response(),
                Err(_) => internal_error(),
            }
        }
        Method::PUT | Method::PATCH => {
            let mut val: Value = serde_json::from_slice(&body).unwrap_or(json!({}));
            if let Value::Object(ref mut map) = val {
                map.insert("id".to_string(), json!(id));
            }
            let modified = Bytes::from(serde_json::to_vec(&val).unwrap_or_default());
            update_user_body(State(state), modified).await
        }
        Method::DELETE => {
            let val = json!({ "id": id });
            let modified = Bytes::from(serde_json::to_vec(&val).unwrap_or_default());
            delete_user_body(State(state), modified).await
        }
        _ => method_not_allowed(&method, "GET, PUT, PATCH, DELETE"),
    }
}
