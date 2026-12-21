/**
 * Client for the corridor insight endpoints (stored hourly aggregates):
 *
 *   GET /corridors/{key}/health-score?window=24h|7d|30d
 *   GET /corridors/{key}/anomalies?lookback=24h|7d|30d
 *   GET /anomalies?min_severity=&adverse_only=&limit=
 *   GET /export/corridors/{key}/report?format=csv|json&window=
 *
 * A 404 with code NO_CORRIDOR_DATA means nothing is stored for the corridor
 * yet; callers show an empty state for it rather than an error.
 */
import { api, API_BASE_URL, ApiError } from "./api";

export type InsightWindow = "24h" | "7d" | "30d";
export type Severity = "medium" | "high" | "critical";

export interface Anomaly {
  corridor_key: string | null;
  metric: "volume_usd" | "failure_rate" | "latency" | string;
  hour: string;
  observed: number;
  expected: number;
  robust_z: number;
  direction: "spike" | "drop";
  severity: Severity;
  adverse: boolean;
  explanation: string;
}

export interface AnomalyReport {
  corridor_key: string | null;
  threshold: number;
  detect_hours: number;
  from: string;
  to: string;
  corridors_scanned: number;
  anomalies: Anomaly[];
  generated_at: string;
}

export interface HealthComponent {
  name: string;
  weight: number;
  score: number | null;
  contribution: number;
  value: number | null;
  unit: string;
  explanation: string;
}

export interface CorridorHealthScore {
  corridor_key: string;
  window: InsightWindow;
  from: string;
  to: string;
  score: number;
  grade: string;
  status: "healthy" | "degraded" | "critical";
  components: HealthComponent[];
  penalties: { reason: string; points: number }[];
  reasons: string[];
  data_points: number;
  anomalies: Anomaly[];
  generated_at: string;
}

/** The route param may already be percent-encoded; normalise before re-encoding. */
export function encodeCorridorKey(key: string): string {
  let decoded = key;
  try {
    decoded = decodeURIComponent(key);
  } catch {
    // Malformed escape: use the raw value.
  }
  return encodeURIComponent(decoded);
}

export function isNoCorridorData(error: unknown): boolean {
  return error instanceof ApiError && error.status === 404;
}

export function getCorridorHealthScore(key: string, window: InsightWindow): Promise<CorridorHealthScore> {
  return api.get<CorridorHealthScore>(`/corridors/${encodeCorridorKey(key)}/health-score?window=${window}`);
}

/** Trend windows accepted by `/corridors/{key}/trends`. */
export type TrendWindow = "24h" | "7d" | "30d" | "90d";
export type TrendBucket = "hour" | "day";

export interface CorridorSeriesPoint {
  bucket_start: string;
  total_transactions: number;
  successful_transactions: number;
  failed_transactions: number;
  /** Percent, or null when the bucket had no transactions. */
  success_rate: number | null;
  volume_usd: number;
  avg_latency_ms: number | null;
  liquidity_depth_usd: number;
}

export interface CorridorTrends {
  corridor_key: string;
  window: TrendWindow;
  bucket: TrendBucket;
  from: string;
  to: string;
  series: CorridorSeriesPoint[];
}

/** Stored time series for a corridor (404 when no data, see `isNoCorridorData`). */
export function getCorridorTrends(
  key: string,
  window: TrendWindow,
  bucket: TrendBucket = "day",
): Promise<CorridorTrends> {
  return api.get<CorridorTrends>(
    `/corridors/${encodeCorridorKey(key)}/trends?window=${window}&bucket=${bucket}`,
  );
}

/**
 * Daily health history for forecasting: one point per bucket that actually
 * had transactions, using the bucket's success rate (0-100) as health.
 */
export function trendsToHealthHistory(
  trends: Pick<CorridorTrends, "series">,
): { date: string; health: number }[] {
  return trends.series
    .filter((p) => p.success_rate !== null && p.total_transactions > 0)
    .map((p) => ({
      date: p.bucket_start.split("T")[0],
      health: Math.round((p.success_rate as number) * 10) / 10,
    }));
}

export function getCorridorAnomalies(key: string, lookback: InsightWindow): Promise<AnomalyReport> {
  return api.get<AnomalyReport>(`/corridors/${encodeCorridorKey(key)}/anomalies?lookback=${lookback}`);
}

export interface NetworkAnomalyOptions {
  minSeverity?: Severity;
  adverseOnly?: boolean;
  limit?: number;
}

export function getNetworkAnomalies(opts: NetworkAnomalyOptions = {}): Promise<AnomalyReport> {
  const params = new URLSearchParams();
  if (opts.minSeverity) params.set("min_severity", opts.minSeverity);
  if (opts.adverseOnly) params.set("adverse_only", "true");
  if (opts.limit) params.set("limit", String(Math.max(1, Math.min(200, opts.limit))));
  const qs = params.toString();
  return api.get<AnomalyReport>(qs ? `/anomalies?${qs}` : "/anomalies");
}

/** Absolute URL of the downloadable corridor report (served as an attachment). */
export function corridorReportUrl(key: string, format: "csv" | "json", window: InsightWindow | "90d"): string {
  return `${API_BASE_URL}/export/corridors/${encodeCorridorKey(key)}/report?format=${format}&window=${window}`;
}

// ── Presentation helpers ─────────────────────────────────────────────────────

const METRIC_LABELS: Record<string, string> = {
  volume_usd: "Volume",
  failure_rate: "Failure rate",
  latency: "Latency",
  success_rate: "Success rate",
  liquidity: "Liquidity",
  volume_stability: "Volume stability",
  activity: "Activity",
};

export function insightLabel(name: string): string {
  return METRIC_LABELS[name] ?? name.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase());
}

const SEVERITY_RANK: Record<string, number> = { critical: 3, high: 2, medium: 1 };

/** Most severe first, then adverse before benign, then newest. */
export function sortAnomalies(list: Anomaly[]): Anomaly[] {
  return [...list].sort(
    (a, b) =>
      (SEVERITY_RANK[b.severity] ?? 0) - (SEVERITY_RANK[a.severity] ?? 0) ||
      Number(b.adverse) - Number(a.adverse) ||
      new Date(b.hour).getTime() - new Date(a.hour).getTime(),
  );
}

/** Map the page's chart range to the closest insight window. */
export function insightWindowFor(range: string): InsightWindow {
  return range === "24h" || range === "7d" ? range : "30d";
}
