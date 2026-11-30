//! Unified search across anchors, assets and corridors.
//!
//! `GET /api/search?q=usdc&types=anchor,corridor&limit=10` returns one ranked
//! list so a command palette can resolve "USDC", an anchor's home domain or a
//! `G...` issuer account without three round trips. Matching is
//! case-insensitive; exact matches rank above prefix matches, which rank above
//! substring matches, and ties are broken by a popularity signal (anchor
//! reliability, asset holders, corridor volume).

use std::collections::{HashMap, HashSet};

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
            Some(SearchResult {
                result_type: SearchResultType::Anchor,
                href: format!("/anchors/{id}"),
                id,
                title: name,
                subtitle: if status.is_empty() {
                    subtitle
                } else {
                    format!("{subtitle} · {status}")
                },
                matched_field: field.to_string(),
                score: relevance(strength, reliability / 100.0),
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
    let rows: Vec<(String, String, i64, Option<String>)> = sqlx::query_as(
        r"
        SELECT a.asset_code, a.asset_issuer, COALESCE(a.num_holders, 0), an.name
        FROM assets a
        LEFT JOIN anchors an ON an.id = a.anchor_id
        WHERE LOWER(a.asset_code) LIKE ?1 ESCAPE '\'
           OR LOWER(a.asset_issuer) LIKE ?1 ESCAPE '\'
        LIMIT ?2
        ",
    )
    .bind(&pattern)
    .bind(CANDIDATE_ROWS)
    .fetch_all(pool)
    .await?;

    // Popularity: holders on a log scale, saturating at one million.
    let results = rows
        .into_iter()
        .filter_map(|(code, issuer, holders, anchor_name)| {
            let (strength, field) =
                best_match(needle, &[("code", &code), ("issuer", &issuer)])?;
            let popularity = ((holders.max(0) as f64) + 1.0).log10() / 6.0;
            let issuer_short = shorten_account(&issuer);
            Some(SearchResult {
                result_type: SearchResultType::Asset,
                id: format!("{code}:{issuer}"),
                href: format!("/assets/{code}/{issuer}"),
                title: code,
                subtitle: anchor_name.map_or_else(
                    || issuer_short.clone(),
                    |name| format!("{name} · {issuer_short}"),
                ),
                matched_field: field.to_string(),
                score: relevance(strength, popularity),
            })
        })
        .collect();
    Ok(sort_and_truncate(results, limit))
}

/// Split a corridor key `CODE:ISSUER->CODE:ISSUER` into its two asset codes.
fn corridor_codes(key: &str) -> Option<(&str, &str)> {
    let (src, dst) = key.split_once("->")?;
    let src_code = src.split(':').next()?;
    let dst_code = dst.split(':').next()?;
    Some((src_code, dst_code))
}

async fn search_corridors(
    pool: &SqlitePool,
    needle: &str,
    limit: usize,
) -> anyhow::Result<Vec<SearchResult>> {
    let pattern = like_pattern(needle);
    // Registered corridors, plus corridors that only exist as aggregated
    // metrics; the 30-day volume is the popularity signal for both.
    let registered: Vec<(String,)> = sqlx::query_as(
        r"
        SELECT source_asset_code || ':' || source_asset_issuer || '->' ||
               destination_asset_code || ':' || destination_asset_issuer
        FROM corridors
        WHERE LOWER(source_asset_code) LIKE ?1 ESCAPE '\'
           OR LOWER(destination_asset_code) LIKE ?1 ESCAPE '\'
           OR LOWER(source_asset_issuer) LIKE ?1 ESCAPE '\'
           OR LOWER(destination_asset_issuer) LIKE ?1 ESCAPE '\'
        LIMIT ?2
        ",
    )
    .bind(&pattern)
    .bind(CANDIDATE_ROWS)
    .fetch_all(pool)
    .await?;

    let since = (chrono::Utc::now() - chrono::Duration::days(30))
        .date_naive()
        .to_string();
    let observed: Vec<(String, f64)> = sqlx::query_as(
        r"
        SELECT corridor_key, COALESCE(SUM(volume_usd), 0)
        FROM corridor_metrics
        WHERE LOWER(corridor_key) LIKE ?1 ESCAPE '\' AND date >= ?2
        GROUP BY corridor_key
        LIMIT ?3
        ",
    )
    .bind(&pattern)
    .bind(&since)
    .bind(CANDIDATE_ROWS)
    .fetch_all(pool)
    .await?;

    let mut volumes: HashMap<String, f64> = observed.into_iter().collect();
    let mut keys: Vec<String> = registered.into_iter().map(|(k,)| k).collect();
    let mut seen: HashSet<String> = keys.iter().cloned().collect();
    for key in volumes.keys() {
        if seen.insert(key.clone()) {
            keys.push(key.clone());
        }
    }

    let results = keys
        .into_iter()
        .filter_map(|key| {
            let (src, dst) = corridor_codes(&key)?;
            let label = format!("{src} → {dst}");
            let (strength, field) = best_match(
                needle,
                &[
                    ("source_asset", src),
                    ("destination_asset", dst),
                    ("label", &format!("{src}-{dst}")),
                    ("corridor_key", &key),
                ],
            )?;
            let volume = volumes.remove(&key).unwrap_or(0.0);
            // Popularity: 30-day USD volume on a log scale, saturating at $1B.
            let popularity = (volume.max(0.0) + 1.0).log10() / 9.0;
            Some(SearchResult {
                result_type: SearchResultType::Corridor,
                href: format!("/corridors/{}", urlencoding::encode(&key)),
                subtitle: if volume > 0.0 {
                    format!("${volume:.0} volume (30d)")
                } else {
                    "No volume in the last 30 days".to_string()
                },
                id: key,
                title: label,
                matched_field: field.to_string(),
                score: relevance(strength, popularity),
            })
        })
        .collect();
    Ok(sort_and_truncate(results, limit))
}

/// Run the search against the database (no caching).
pub async fn run_search(
    pool: &SqlitePool,
    needle: &str,
    types: &[SearchResultType],
    limit: usize,
) -> anyhow::Result<SearchResponse> {
    let mut results = Vec::new();
    let mut counts = SearchCounts::default();
    for t in types {
        let found = match t {
            SearchResultType::Anchor => search_anchors(pool, needle, limit).await?,
            SearchResultType::Asset => search_assets(pool, needle, limit).await?,
            SearchResultType::Corridor => search_corridors(pool, needle, limit).await?,
        };
        match t {
            SearchResultType::Anchor => counts.anchor = found.len(),
            SearchResultType::Asset => counts.asset = found.len(),
            SearchResultType::Corridor => counts.corridor = found.len(),
        }
        results.extend(found);
    }
    results.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(SearchResponse {
        query: needle.to_string(),
        results,
        counts,
    })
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
    Query(params): Query<SearchQuery>,
) -> ApiResult<Json<SearchResponse>> {
    let needle = normalize_query(&params.q)?;
    let types = parse_types(params.types.as_deref())?;
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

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
    let response = cached_query(&state.cache, &cache_key, CACHE_TTL_SECS, || async {
        run_search(&pool, &needle, &types, limit).await
    })
    .await?;
    Ok(Json(response))
}

pub fn routes(state: AppState) -> Router {
    Router::new()
        .route("/search", get(search))
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn match_strength_orders_exact_prefix_substring() {
        assert_eq!(match_strength("usdc", "USDC"), Some(3));
        assert_eq!(match_strength("usd", "USDC"), Some(2));
        assert_eq!(match_strength("sdc", "USDC"), Some(1));
        assert_eq!(match_strength("eur", "USDC"), None);
        assert_eq!(match_strength("x", ""), None);
    }

    #[test]
    fn exact_match_beats_popular_prefix_match() {
        assert!(relevance(3, 0.0) > relevance(2, 1.0));
        assert!(relevance(2, 0.0) > relevance(1, 1.0));
        assert!(relevance(2, 0.9) > relevance(2, 0.1));
        assert_eq!(relevance(1, f64::NAN), relevance(1, 0.0));
    }

    #[test]
    fn like_pattern_escapes_wildcards() {
        assert_eq!(like_pattern("a%b_c\\"), "%a\\%b\\_c\\\\%");
    }

    #[test]
    fn query_validation() {
        assert!(normalize_query(" a ").is_err());
        assert!(normalize_query(&"x".repeat(65)).is_err());
        assert!(normalize_query("us\u{0}dc").is_err());
        assert_eq!(normalize_query("  USDC ").unwrap(), "usdc");
    }

    #[test]
    fn type_parsing() {
        assert_eq!(parse_types(None).unwrap().len(), 3);
        assert_eq!(
            parse_types(Some("anchors,anchor")).unwrap(),
            vec![SearchResultType::Anchor]
        );
        assert!(parse_types(Some("wallet")).is_err());
    }

    #[test]
    fn corridor_codes_split() {
        assert_eq!(
            corridor_codes("USDC:GA5Z->XLM:native"),
            Some(("USDC", "XLM"))
        );
        assert_eq!(corridor_codes("nonsense"), None);
    }
}
