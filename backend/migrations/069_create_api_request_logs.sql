-- Per-API-key request log written by api_analytics_middleware. Only the
-- method, route, status, latency and time are kept: no query strings,
-- headers or bodies. The middleware and the readers referenced this table
-- but no migration ever created it, so every insert failed.
CREATE TABLE IF NOT EXISTS api_request_logs (
    id TEXT PRIMARY KEY NOT NULL,
    api_key_id TEXT NOT NULL,
    method TEXT NOT NULL,
    route TEXT NOT NULL,
    status_code INTEGER NOT NULL,
    latency_ms INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

CREATE INDEX IF NOT EXISTS idx_api_request_logs_key_time
    ON api_request_logs (api_key_id, created_at DESC);

-- Daily rollups of api_request_logs. The retention job aggregates expired
-- raw rows into this table before deleting them, so long-term request
-- volume and latency trends survive pruning. One row per (day, api key,
-- method, route, status code).
CREATE TABLE IF NOT EXISTS api_request_logs_daily_rollups (
    day TEXT NOT NULL,
    api_key_id TEXT NOT NULL,
    method TEXT NOT NULL,
    route TEXT NOT NULL,
    status_code INTEGER NOT NULL,
    request_count INTEGER NOT NULL DEFAULT 0,
    total_latency_ms INTEGER NOT NULL DEFAULT 0,
    max_latency_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (day, api_key_id, method, route, status_code)
);

CREATE INDEX IF NOT EXISTS idx_api_request_logs_daily_rollups_day
    ON api_request_logs_daily_rollups (day DESC);
