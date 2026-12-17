/**
 * KPI trend calculation for the dashboard (#2996).
 *
 * Trends compare the current window with the previous one returned by the
 * backend (`GET /api/analytics/dashboard/kpis`). When either window has no
 * data the trend is `null` and the UI shows a neutral "no data" state
 * instead of a fabricated arrow.
 */
export type TrendDirection = "up" | "down" | "flat";

export interface KpiTrend {
  /** Percent change vs the previous window, rounded to 1 decimal; null = no data. */
  trend: number | null;
  trendDirection: TrendDirection | null;
}

export interface KpiPeriod {
  current: number | null;
  previous: number | null;
}

/** Changes smaller than this (in percent) are shown as flat. */
export const FLAT_THRESHOLD_PCT = 0.05;

export function computeTrend(current: number | null | undefined, previous: number | null | undefined): KpiTrend {
  if (
    current === null ||
    current === undefined ||
    previous === null ||
    previous === undefined ||
    !Number.isFinite(current) ||
    !Number.isFinite(previous)
  ) {
    return { trend: null, trendDirection: null };
  }
  if (previous === 0) {
    if (current === 0) return { trend: 0, trendDirection: "flat" };
    // No meaningful percentage from a zero baseline.
    return { trend: null, trendDirection: current > 0 ? "up" : "down" };
  }
  const pct = ((current - previous) / Math.abs(previous)) * 100;
  if (Math.abs(pct) < FLAT_THRESHOLD_PCT) return { trend: 0, trendDirection: "flat" };
  return {
    trend: Math.round(pct * 10) / 10,
    trendDirection: pct > 0 ? "up" : "down",
  };
}

export function trendFromPeriod(period: KpiPeriod | null | undefined): KpiTrend {
  return period ? computeTrend(period.current, period.previous) : { trend: null, trendDirection: null };
}
