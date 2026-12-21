//! Per-user UI preferences: `GET/PUT /api/users/me/preferences`.
//!
//! The document is validated field by field and stored as JSON, so the
//! frontend can sync the dashboard layout, the default time window and a
//! list of favourite corridors across devices. Requires a JWT
//! (`auth_middleware`); a user can only ever read or write their own row.

use axum::{extract::State, routing::get, Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::ToSchema;

use crate::auth_middleware::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::services::corridor_series::validate_corridor_key;

const MAX_WIDGETS: usize = 50;
const MAX_WIDGET_ID_LEN: usize = 64;
const MAX_WIDGET_ORDER: i64 = 1_000;
const MAX_FAVORITE_CORRIDORS: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DashboardWidget {
    /// Widget identifier: 1-64 chars of `[A-Za-z0-9_-]`.
    pub id: String,
    pub visible: bool,
    /// Display order, 0-1000.
    pub order: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UserPreferences {
    /// Dashboard widgets with visibility and order (max 50, unique ids).
    #[serde(default)]
    pub dashboard_layout: Vec<DashboardWidget>,
    /// Default chart window: `24h`, `7d`, `30d` or `90d`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_window: Option<String>,
    /// Pinned corridor keys (max 50).
    #[serde(default)]
    pub favorite_corridors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct UserPreferencesResponse {
    #[serde(flatten)]
    pub preferences: UserPreferences,
    /// `null` when the user has never saved preferences.
    pub updated_at: Option<DateTime<Utc>>,
}

/// Validate a preferences document, returning a message for the first problem.
pub fn validate(prefs: &UserPreferences) -> Result<(), String> {
    if prefs.dashboard_layout.len() > MAX_WIDGETS {
        return Err(format!(
            "dashboard_layout may hold at most {MAX_WIDGETS} widgets"
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for w in &prefs.dashboard_layout {
        let id_ok = !w.id.is_empty()
            && w.id.len() <= MAX_WIDGET_ID_LEN
            && w.id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !id_ok {
            return Err(format!(
                "widget id must be 1-{MAX_WIDGET_ID_LEN} characters of letters, digits, '_' or '-'"
            ));
        }
        if !(0..=MAX_WIDGET_ORDER).contains(&w.order) {
            return Err(format!(
                "widget order must be between 0 and {MAX_WIDGET_ORDER}"
            ));
        }
        if !seen.insert(w.id.as_str()) {
            return Err(format!("duplicate widget id '{}'", w.id));
        }
    }
    if let Some(window) = &prefs.default_window {
        if !matches!(window.as_str(), "24h" | "7d" | "30d" | "90d") {
            return Err("default_window must be one of 24h, 7d, 30d, 90d".to_string());
        }
    }
    if prefs.favorite_corridors.len() > MAX_FAVORITE_CORRIDORS {
        return Err(format!(
            "favorite_corridors may hold at most {MAX_FAVORITE_CORRIDORS} entries"
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for key in &prefs.favorite_corridors {
        validate_corridor_key(key).map_err(|m| format!("favorite_corridors: {m}"))?;
        if !seen.insert(key.as_str()) {
            return Err(format!("duplicate favorite corridor '{key}'"));
        }
    }
    Ok(())
}

pub async fn load(pool: &SqlitePool, user_id: &str) -> anyhow::Result<UserPreferencesResponse> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT preferences, updated_at FROM user_preferences WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(match row {
        None => UserPreferencesResponse {
            preferences: UserPreferences::default(),
            updated_at: None,
        },
        Some((json, updated_at)) => UserPreferencesResponse {
            // A row written by an older schema that no longer parses falls
            // back to defaults instead of locking the user out.
            preferences: serde_json::from_str(&json).unwrap_or_default(),
            updated_at: DateTime::parse_from_rfc3339(&updated_at)
                .map(|d| d.with_timezone(&Utc))
                .ok(),
        },
    })
}

/// Read the caller's preferences (defaults when none are stored).
#[utoipa::path(
    get,
    path = "/api/users/me/preferences",
    responses(
        (status = 200, description = "Stored preferences, or defaults", body = UserPreferencesResponse),
        (status = 401, description = "Missing or invalid token")
    ),
    security(("bearer_auth" = [])),
    tag = "Auth"
)]
pub async fn get_preferences(
    State(pool): State<SqlitePool>,
    user: AuthUser,
) -> ApiResult<Json<UserPreferencesResponse>> {
    Ok(Json(load(&pool, &user.user_id).await?))
}

/// Replace the caller's preferences.
#[utoipa::path(
    put,
    path = "/api/users/me/preferences",
    request_body = UserPreferences,
    responses(
        (status = 200, description = "Preferences saved", body = UserPreferencesResponse),
        (status = 400, description = "Validation failed"),
        (status = 401, description = "Missing or invalid token"),
        (status = 422, description = "Malformed JSON or unknown field")
    ),
    security(("bearer_auth" = [])),
    tag = "Auth"
)]
pub async fn put_preferences(
    State(pool): State<SqlitePool>,
    user: AuthUser,
    Json(prefs): Json<UserPreferences>,
) -> ApiResult<Json<UserPreferencesResponse>> {
    validate(&prefs).map_err(|m| ApiError::bad_request("INVALID_PREFERENCES", m))?;
    let mut prefs = prefs;
    prefs.dashboard_layout.sort_by_key(|w| w.order);
    let json = serde_json::to_string(&prefs)
        .map_err(|e| ApiError::internal("SERIALIZATION_ERROR", e.to_string()))?;
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO user_preferences (user_id, preferences, updated_at) VALUES (?, ?, ?)
         ON CONFLICT(user_id) DO UPDATE SET preferences = excluded.preferences,
                                            updated_at = excluded.updated_at",
    )
    .bind(&user.user_id)
    .bind(&json)
    .bind(now.to_rfc3339())
    .execute(&pool)
    .await?;
    Ok(Json(UserPreferencesResponse {
        preferences: prefs,
        updated_at: Some(now),
    }))
}

/// Routes; must be mounted behind `auth_middleware`.
pub fn routes(pool: SqlitePool) -> Router {
    Router::new()
        .route(
            "/users/me/preferences",
            get(get_preferences).put(put_preferences),
        )
        .with_state(pool)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(id: &str, order: i64) -> DashboardWidget {
        DashboardWidget {
            id: id.into(),
            visible: true,
            order,
        }
    }

    #[test]
    fn accepts_valid_document() {
        let prefs = UserPreferences {
            dashboard_layout: vec![widget("volume-chart", 1), widget("live_feed", 0)],
            default_window: Some("7d".into()),
            favorite_corridors: vec!["USDC:GA->XLM:native".into()],
        };
        assert!(validate(&prefs).is_ok());
        assert!(validate(&UserPreferences::default()).is_ok());
    }

    #[test]
    fn rejects_bad_documents() {
        let bad_id = UserPreferences {
            dashboard_layout: vec![widget("<script>", 0)],
            ..Default::default()
        };
        assert!(validate(&bad_id).is_err());
        let dup = UserPreferences {
            dashboard_layout: vec![widget("a", 0), widget("a", 1)],
            ..Default::default()
        };
        assert!(validate(&dup).unwrap_err().contains("duplicate"));
        let order = UserPreferences {
            dashboard_layout: vec![widget("a", -1)],
            ..Default::default()
        };
        assert!(validate(&order).is_err());
        let window = UserPreferences {
            default_window: Some("1y".into()),
            ..Default::default()
        };
        assert!(validate(&window).is_err());
        let corridor = UserPreferences {
            favorite_corridors: vec!["nope".into()],
            ..Default::default()
        };
        assert!(validate(&corridor).is_err());
        let many = UserPreferences {
            dashboard_layout: (0..51).map(|i| widget(&format!("w{i}"), i)).collect(),
            ..Default::default()
        };
        assert!(validate(&many).is_err());
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let r: Result<UserPreferences, _> =
            serde_json::from_str(r#"{"dashboard_layout": [], "is_admin": true}"#);
        assert!(r.is_err());
    }
}
