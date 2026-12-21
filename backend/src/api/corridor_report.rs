//! Downloadable corridor report:
//! `GET /api/export/corridors/{corridor_key}/report?format=csv|json&window=7d`.
//!
//! JSON carries the whole picture (period comparison, health score with its
//! explanations, anomalies and the bucketed series); CSV carries the series
//! as rows for spreadsheets. Both come from the same stored aggregates as the
//! trends/health endpoints, so a report always agrees with the dashboard.

use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderValue},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::api::corridor_insights::{
    build_health, build_trends, validated_key, CorridorHealthResponse, CorridorTrendsResponse,
};
use crate::error::{ApiError, ApiResult};
use crate::services::corridor_series::{Bucket, SeriesPoint, Window};
use crate::state::AppState;

#[derive(Debug, Deserialize, IntoParams)]
pub struct ReportQuery {
    /// `json` (default) or `csv`.
    pub format: Option<String>,
    /// `24h`, `7d` (default), `30d` or `90d`.
    pub window: Option<String>,
    /// `hour` or `day`; defaults to hourly up to 7d, daily beyond.
    pub bucket: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CorridorReport {
    pub corridor_key: String,
    pub generated_at: DateTime<Utc>,
    pub trends: CorridorTrendsResponse,
    /// `null` for the 90d window (health is scored over at most 30 days).
    pub health: Option<CorridorHealthResponse>,
}

/// Quote-safe CSV cell for user-influenced text (formula injection guard).
fn csv_text(value: &str) -> String {
    if value.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{value}")
    } else {
        value.to_string()
    }
}

fn opt(v: Option<f64>) -> String {
    v.map(|x| x.to_string()).unwrap_or_default()
}

/// Render the series as CSV.
pub fn series_csv(corridor_key: &str, series: &[SeriesPoint]) -> anyhow::Result<Vec<u8>> {
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record([
        "corridor_key",
        "bucket_start",
        "total_transactions",
        "successful_transactions",
        "failed_transactions",
        "success_rate",
        "volume_usd",
        "avg_latency_ms",
        "liquidity_depth_usd",
    ])?;
    let key = csv_text(corridor_key);
    for p in series {
        w.write_record([
            key.clone(),
            p.bucket_start.to_rfc3339(),
            p.total_transactions.to_string(),
            p.successful_transactions.to_string(),
            p.failed_transactions.to_string(),
            opt(p.success_rate),
            p.volume_usd.to_string(),
            opt(p.avg_latency_ms),
            p.liquidity_depth_usd.to_string(),
        ])?;
    }
    Ok(w.into_inner()
        .map_err(|e| anyhow::anyhow!("csv flush: {e}"))?)
}

/// File name safe for `Content-Disposition`: corridor codes only.
fn file_stem(corridor_key: &str, window: Window) -> String {
    let codes: Vec<&str> = corridor_key
        .split("->")
        .filter_map(|side| side.split(':').next())
        .collect();
    let stem: String = codes
        .join("-")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    format!("corridor-{}-{}", stem, window.as_str())
}

/// Download a corridor report.
#[utoipa::path(
    get,
    path = "/api/export/corridors/{corridor_key}/report",
    params(
        ("corridor_key" = String, Path, description = "Corridor key"),
        ReportQuery
    ),
    responses(
        (status = 200, description = "Report file (application/json or text/csv)", body = CorridorReport),
        (status = 400, description = "Invalid key, format, window or bucket"),
        (status = 404, description = "No stored data for this corridor")
    ),
    tag = "Export"
)]
pub async fn export_corridor_report(
    State(state): State<AppState>,
    Path(corridor_key): Path<String>,
    Query(params): Query<ReportQuery>,
) -> ApiResult<Response> {
    validated_key(&corridor_key)?;
    let csv = match params.format.as_deref().map(str::trim) {
        None | Some("" | "json") => false,
        Some("csv") => true,
        Some(_) => {
            return Err(ApiError::bad_request(
                "UNSUPPORTED_FORMAT",
                "format must be json or csv",
            ))
        }
    };
    let window = Window::parse(params.window.as_deref(), Window::Week)
        .map_err(|m| ApiError::bad_request("INVALID_WINDOW", m))?;
    let bucket = Bucket::parse(params.bucket.as_deref(), window.default_bucket())
        .map_err(|m| ApiError::bad_request("INVALID_BUCKET", m))?;
    if window == Window::Quarter && bucket == Bucket::Hour {
        return Err(ApiError::bad_request(
            "INVALID_BUCKET",
            "hourly buckets are limited to windows of 30 days or less",
        ));
    }

    let now = Utc::now();
    let pool = state.db.pool();
    let Some(trends) = build_trends(pool, &corridor_key, window, bucket, now).await? else {
        return Err(ApiError::not_found(
            "NO_CORRIDOR_DATA",
            "No stored metrics for this corridor in the requested window",
        ));
    };
    let stem = file_stem(&corridor_key, window);

    if csv {
        let body = series_csv(&corridor_key, &trends.series)?;
        return Ok((
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/csv; charset=utf-8"),
                ),
                (
                    header::CONTENT_DISPOSITION,
                    HeaderValue::from_str(&format!("attachment; filename=\"{stem}.csv\""))
                        .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
                ),
            ],
            body,
        )
            .into_response());
    }

    let health = if window == Window::Quarter {
        None
    } else {
        build_health(pool, &corridor_key, window, now).await?
    };
    let report = CorridorReport {
        corridor_key,
        generated_at: now,
        trends,
        health,
    };
    Ok((
        [(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_str(&format!("attachment; filename=\"{stem}.json\""))
                .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
        )],
        Json(report),
    )
        .into_response())
}

pub fn routes(state: AppState) -> Router {
    Router::new()
        .route(
            "/export/corridors/{corridor_key}/report",
            get(export_corridor_report),
        )
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn file_stem_is_header_safe() {
        assert_eq!(
            file_stem("USDC:GA5Z->XLM:native", Window::Week),
            "corridor-USDC-XLM-7d"
        );
    }

    #[test]
    fn csv_has_header_and_rows() {
        let p = SeriesPoint {
            bucket_start: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap(),
            total_transactions: 10,
            successful_transactions: 9,
            failed_transactions: 1,
            success_rate: Some(90.0),
            volume_usd: 12.5,
            avg_latency_ms: None,
            liquidity_depth_usd: 0.0,
        };
        let out = String::from_utf8(series_csv("USDC:GA->XLM:native", &[p]).unwrap()).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("corridor_key,bucket_start"));
        assert_eq!(
            lines[1],
            "USDC:GA->XLM:native,2026-01-01T00:00:00+00:00,10,9,1,90,12.5,,0"
        );
    }

    #[test]
    fn csv_text_neutralizes_formulas() {
        assert_eq!(csv_text("=HYPERLINK()"), "'=HYPERLINK()");
        assert_eq!(csv_text("USDC"), "USDC");
    }
}
