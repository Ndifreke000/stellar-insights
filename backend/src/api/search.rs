//! Unified search across anchors, assets and corridors.
//!
//! `GET /api/search?q=usdc&types=anchor,corridor&limit=10` returns one ranked
//! list so a command palette can resolve "USDC", an anchor's home domain or a
//! `G...` issuer account without three round trips. Matching is
//! case-insensitive; exact matches rank above prefix matches, which rank above
//! substring matches, and ties are broken by a popularity signal (anchor
//! reliability, asset holders, corridor volume).

use axum::{
    extract::{Query, State},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use utoipa::{IntoParams, ToSchema};

use crate::cache::helpers::cached_query;
use crate::cache::keys;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// Shortest accepted query (after trimming).
pub const MIN_QUERY_LEN: usize = 2;
/// Longest accepted query; longer input is rejected rather than truncated.
pub const MAX_QUERY_LEN: usize = 64;
/// Default and maximum number of results returned per entity type.
const DEFAULT_LIMIT: usize = 10;
const MAX_LIMIT: usize = 50;
/// Rows fetched from SQLite per entity type before ranking.
const CANDIDATE_ROWS: i64 = 200;
/// Search results are cheap to recompute but hit on every keystroke.
const CACHE_TTL_SECS: usize = 30;

#[derive(Debug, Deserialize, IntoParams)]
pub struct SearchQuery {
    /// Search text (2-64 characters).
    pub q: String,
    /// Comma-separated subset of `anchor`, `asset`, `corridor` (default: all).
    pub types: Option<String>,
    /// Maximum results per type, 1-50 (default 10).
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SearchResultType {
    Anchor,
    Asset,
    Corridor,
}

impl SearchResultType {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "anchor" | "anchors" => Some(Self::Anchor),
            "asset" | "assets" => Some(Self::Asset),
            "corridor" | "corridors" => Some(Self::Corridor),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SearchResult {
    #[serde(rename = "type")]
    pub result_type: SearchResultType,
    /// Anchor UUID, `CODE:ISSUER` for assets, or the corridor key.
    pub id: String,
    pub title: String,
    pub subtitle: String,
    /// Relative path of the frontend page for this result.
    pub href: String,
    /// Which field matched (`name`, `home_domain`, `code`, ...).
    pub matched_field: String,
    /// Human-readable explanation of why this result matched.
    pub match_reason: String,
    /// Relevance in 0..=100; higher is better.
    pub score: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct SearchCounts {
    pub anchor: usize,
    pub asset: usize,
    pub corridor: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SearchResponse {
    pub query: String,
    pub results: Vec<SearchResult>,
    pub counts: SearchCounts,
}

/// How well `field` matches the lower-cased `needle`: 3 exact, 2 prefix,
/// 1 substring, `None` for no match.
#[must_use]
pub fn match_strength(needle: &str, field: &str) -> Option<u8> {
    let field = field.to_lowercase();
    if field.is_empty() {
        return None;
    }
    if field == needle {
        Some(3)
    } else if field.starts_with(needle) {
        Some(2)
    } else if field.contains(needle) {
        Some(1)
    } else {
        None
    }
}

/// Score a candidate from its best-matching field and a popularity signal in
/// 0..=1. Match strength dominates: an exact match always outranks a prefix
/// match, whatever the popularity.
#[must_use]
pub fn relevance(strength: u8, popularity: f64) -> f64 {
    let base = match strength {
        3 => 70.0,
        2 => 45.0,
        _ => 20.0,
    };
    let pop = if popularity.is_finite() {
        popularity.clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((base + pop * 24.0) * 100.0).round() / 100.0
}

/// Score a candidate, adding a verification bonus so verified assets/anchors
/// outrank unverified lookalikes with the same match strength.
#[must_use]
pub fn relevance_with_verification(strength: u8, popularity: f64, verified: bool) -> f64 {
    let base = relevance(strength, popularity);
    let bonus = if verified { 6.0 } else { 0.0 };
    ((base + bonus).min(100.0) * 100.0).round() / 100.0
}

/// Build a human-readable match reason from the matched field and strength.
#[must_use]
pub fn match_reason(field: &str, strength: u8) -> String {
    let kind = match strength {
        3 => "exact match",
        2 => "prefix match",
        _ => "substring match",
    };
    format!("{kind} on {field}")
}

/// Best match over `(field_name, value)` pairs.
fn best_match<'a>(needle: &str, fields: &[(&'a str, &str)]) -> Option<(u8, &'a str)> {
    fields
        .iter()
        .filter_map(|(name, value)| match_strength(needle, value).map(|s| (s, *name)))
        .max_by_key(|(s, _)| *s)
}

/// Escape `%`, `_` and the escape char itself for a `LIKE ... ESCAPE '\'`.
#[must_use]
pub fn like_pattern(needle: &str) -> String {
    let mut out = String::with_capacity(needle.len() + 2);
    out.push('%');
    for c in needle.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

/// Normalize and validate the query text.
pub fn normalize_query(raw: &str) -> Result<String, ApiError> {
    let q = raw.trim();
    let len = q.chars().count();
    if !(MIN_QUERY_LEN..=MAX_QUERY_LEN).contains(&len) {
        return Err(ApiError::bad_request(
            "INVALID_QUERY",
            format!("q must be between {MIN_QUERY_LEN} and {MAX_QUERY_LEN} characters"),
        ));
    }
    if q.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "INVALID_QUERY",
            "q must not contain control characters",
        ));
    }
    Ok(q.to_lowercase())
}

fn parse_types(raw: Option<&str>) -> Result<Vec<SearchResultType>, ApiError> {
    let Some(raw) = raw.filter(|s| !s.trim().is_empty()) else {
        return Ok(vec![
            SearchResultType::Anchor,
            SearchResultType::Asset,
            SearchResultType::Corridor,
        ]);
    };
    let mut out = Vec::new();
    for part in raw.split(',') {
        let t = SearchResultType::parse(part).ok_or_else(|| {
            ApiError::bad_request(
                "INVALID_TYPES",
                "types must be a comma-separated subset of anchor, asset, corridor",
            )
        })?;
        if !out.contains(&t) {
            out.push(t);
        }
    }
    Ok(out)
}

fn shorten_account(account: &str) -> String {
    if account.len() > 12 && account.is_ascii() {
        format!("{}…{}", &account[..4], &account[account.len() - 4..])
    } else {
        account.to_string()
    }
}

fn sort_and_truncate(mut results: Vec<SearchResult>, limit: usize) -> Vec<SearchResult> {
    results.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.title.cmp(&b.title))
    });
    results.truncate(limit);
    results
}

async fn search_anchors(
    pool: &SqlitePool,
    needle: &str,
    limit: usize,
) -> anyhow::Result<Vec<SearchResult>> {
    let pattern = like_pattern(needle);
    let rows: Vec<(String, String, String, Option<String>, f64, String)> = sqlx::query_as(
        r"
        SELECT id, name, stellar_account, home_domain,
               COALESCE(reliability_score, 0), COALESCE(status, '')
        FROM anchors
        WHERE LOWER(name) LIKE ?1 ESCAPE '\'
           OR LOWER(COALESCE(home_domain, '')) LIKE ?1 ESCAPE '\'
           OR LOWER(stellar_account) LIKE ?1 ESCAPE '\'
        LIMIT ?2
        ",
    )
    .bind(&pattern)
    .bind(CANDIDATE_ROWS)
    .fetch_all(pool)
    .await?;

    let results = rows
        .into_iter()
        .filter_map(|(id, name, account, domain, reliability, status)| {
            let domain = domain.unwrap_or_default();
            let (strength, field) = best_match(
                needle,
                &[
                    ("name", &name),
                    ("home_domain", &domain),
                    ("stellar_account", &account),
                ],
            )?;
            let subtitle = if domain.is_empty() {
                shorten_account(&account)
            } else {
                domain.clone()
            };
            let verified = status.eq_ignore_ascii_case("verified");
            Some(SearchResult {
                result_type: SearchResultType::Anchor,
                href: format!("/anchors/{id}"),
                id,
                title: name,
                subtitle,
                matched_field: field.to_string(),
                match_reason: match_reason(field, strength),
                score: relevance_with_verification(strength, reliability, verified),
            })
        })
        .collect();

    Ok(sort_and_truncate(results, limit))
}

async fn search_assets(
    pool: &SqlitePool,
    needle: &str,
    limit: usize,
) -> anyhow::Result<Vec<SearchResult>> {
    let pattern = like_pattern(needle);
    let rows: Vec<(String, String, Option<String>, Option<String>, i64, bool)> = sqlx::query_as(
        r"
        SELECT a.asset_code, a.asset_issuer, COALESCE(an.name, ''),
               COALESCE(an.home_domain, ''), COALESCE(a.num_holders, 0), 0
        FROM assets a
        LEFT JOIN anchors an ON an.id = a.anchor_id
        WHERE LOWER(a.asset_code) LIKE ?1 ESCAPE '\'
           OR LOWER(a.asset_issuer) LIKE ?1 ESCAPE '\'
           OR LOWER(COALESCE(an.home_domain, '')) LIKE ?1 ESCAPE '\'
        LIMIT ?2
        ",
    )
    .bind(&pattern)
    .bind(CANDIDATE_ROWS)
    .fetch_all(pool)
    .await?;

    let max_holders = rows.iter().map(|r| r.4).max().unwrap_or(0).max(1) as f64;

    let results = rows
        .into_iter()
        .filter_map(|(code, issuer, name, domain, holders, verified)| {
            let name = name.unwrap_or_default();
            let domain = domain.unwrap_or_default();
            let (strength, field) = best_match(
                needle,
                &[
                    ("code", &code),
                    ("issuer", &issuer),
                    ("name", &name),
                    ("home_domain", &domain),
                ],
            )?;
            let popularity = (holders as f64 / max_holders).clamp(0.0, 1.0);
            Some(SearchResult {
                result_type: SearchResultType::Asset,
                id: format!("{code}:{issuer}"),
                title: code.clone(),
                subtitle: if domain.is_empty() {
                    shorten_account(&issuer)
                } else {
                    domain
                },
                href: format!("/assets/{code}-{issuer}"),
                matched_field: field.to_string(),
                match_reason: match_reason(field, strength),
                score: relevance_with_verification(strength, popularity, verified),
            })
        })
        .collect();

    Ok(sort_and_truncate(results, limit))
}

async fn search_corridors(
    pool: &SqlitePool,
    needle: &str,
    limit: usize,
) -> anyhow::Result<Vec<SearchResult>> {
    let pattern = like_pattern(needle);
    let rows: Vec<(String, String, String, f64)> = sqlx::query_as(
        r"
        SELECT corridor_key, MAX(asset_a_code), MAX(asset_b_code),
               CAST(COALESCE(SUM(volume_usd), 0) AS REAL)
        FROM corridor_metrics
        WHERE LOWER(asset_a_code) LIKE ?1 ESCAPE '\'
           OR LOWER(asset_b_code) LIKE ?1 ESCAPE '\'
           OR LOWER(corridor_key) LIKE ?1 ESCAPE '\'
        GROUP BY corridor_key
        LIMIT ?2
        ",
    )
    .bind(&pattern)
    .bind(CANDIDATE_ROWS)
    .fetch_all(pool)
    .await?;

    let max_volume = rows.iter().map(|r| r.3).fold(0.0_f64, f64::max).max(1.0);

    let results = rows
        .into_iter()
        .filter_map(|(id, source, destination, volume)| {
            let (strength, field) = best_match(
                needle,
                &[
                    ("source_asset", &source),
                    ("destination_asset", &destination),
                ],
            )?;
            let popularity = (volume / max_volume).clamp(0.0, 1.0);
            Some(SearchResult {
                result_type: SearchResultType::Corridor,
                id,
                title: format!("{source} → {destination}"),
                subtitle: format!("${volume:.0} volume"),
                href: format!("/corridors/{source}-{destination}"),
                matched_field: field.to_string(),
                match_reason: match_reason(field, strength),
                score: relevance(strength, popularity),
            })
        })
        .collect();

    Ok(sort_and_truncate(results, limit))
}

/// Search across anchors, assets and corridors, returning a ranked list.
pub async fn search_all(
    pool: &SqlitePool,
    needle: &str,
    types: &[SearchResultType],
    limit: usize,
) -> anyhow::Result<Vec<SearchResult>> {
    let mut results = Vec::new();
    if types.contains(&SearchResultType::Anchor) {
        results.extend(search_anchors(pool, needle, limit).await?);
    }
    if types.contains(&SearchResultType::Asset) {
        results.extend(search_assets(pool, needle, limit).await?);
    }
    if types.contains(&SearchResultType::Corridor) {
        results.extend(search_corridors(pool, needle, limit).await?);
    }
    Ok(sort_and_truncate(results, limit))
}

/// Search anchors, assets and corridors.
#[utoipa::path(
    get,
    path = "/api/search",
    params(SearchQuery),
    responses(
        (status = 200, description = "Ranked matches across entity types", body = SearchResponse),
        (status = 400, description = "Query too short/long or unknown type"),
        (status = 500, description = "Internal server error")
    ),
    tag = "Search"
)]
pub async fn search(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<SearchResponse>> {
    let needle = normalize_query(&query.q)?;
    let types = parse_types(query.types.as_deref())?;
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

    let type_key: Vec<&str> = types
        .iter()
        .map(|t| match t {
            SearchResultType::Anchor => "anchor",
            SearchResultType::Asset => "asset",
            SearchResultType::Corridor => "corridor",
        })
        .collect();
    let cache_key = format!(
        "{}:search:{}:{}:{}",
        keys::active_network(),
        type_key.join(","),
        limit,
        urlencoding::encode(&needle)
    );
    let pool = state.db.pool().clone();
    let results = cached_query(&state.cache, &cache_key, CACHE_TTL_SECS, || async {
        search_all(&pool, &needle, &types, limit).await
    })
    .await?;

    let mut counts = SearchCounts::default();
    for r in &results {
        match r.result_type {
            SearchResultType::Anchor => counts.anchor += 1,
            SearchResultType::Asset => counts.asset += 1,
            SearchResultType::Corridor => counts.corridor += 1,
        }
    }

    Ok(Json(SearchResponse {
        query: needle,
        results,
        counts,
    }))
}

/// Router for the search API (merged into the v1 router).
pub fn routes(state: AppState) -> Router {
    Router::new()
        .route("/search", get(search))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_match_outranks_prefix_and_substring() {
        assert_eq!(match_strength("usdc", "USDC"), Some(3));
        assert_eq!(match_strength("usdc", "USDC.e"), Some(2));
        assert_eq!(match_strength("usdc", "my-usdc-token"), Some(1));
        assert_eq!(match_strength("usdc", "EURC"), None);
    }

    #[test]
    fn verified_exact_match_ranks_first() {
        let verified = relevance_with_verification(3, 0.5, true);
        let unverified = relevance_with_verification(3, 0.5, false);
        let lookalike = relevance_with_verification(2, 1.0, false);
        assert!(verified > unverified);
        assert!(verified > lookalike);
    }

    #[test]
    fn match_reason_describes_field_and_strength() {
        assert_eq!(match_reason("code", 3), "exact match on code");
        assert_eq!(match_reason("issuer", 2), "prefix match on issuer");
        assert_eq!(
            match_reason("home_domain", 1),
            "substring match on home_domain"
        );
    }

    #[test]
    fn issuer_prefix_matches() {
        assert_eq!(match_strength("gabc", "GABC123"), Some(2));
    }

    #[test]
    fn home_domain_matches() {
        assert_eq!(match_strength("circle.com", "circle.com"), Some(3));
        assert_eq!(match_strength("circle", "circle.com"), Some(2));
    }

    #[test]
    fn query_validation_rejects_short_and_control_chars() {
        assert!(normalize_query("a").is_err());
        assert!(normalize_query("us\x00dc").is_err());
        assert_eq!(normalize_query("  USDC  ").unwrap(), "usdc");
    }
}
