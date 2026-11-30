/**
 * Client-side time-range slicing and period-over-period comparison for the
 * historical series the corridor detail endpoint returns.
 */

export const TIME_RANGES = ["24h", "7d", "30d", "all"] as const;
export type TimeRange = (typeof TIME_RANGES)[number];

export const RANGE_MS: Record<Exclude<TimeRange, "all">, number> = {
  "24h": 24 * 60 * 60 * 1000,
  "7d": 7 * 24 * 60 * 60 * 1000,
  "30d": 30 * 24 * 60 * 60 * 1000,
};

export const RANGE_LABEL: Record<TimeRange, string> = {
  "24h": "Last 24 hours",
  "7d": "Last 7 days",
  "30d": "Last 30 days",
  all: "All data",
};

export interface Timestamped {
  timestamp: string;
}

function ts(p: Timestamped): number {
  return new Date(p.timestamp).getTime();
}

/**
 * The reference "now" for slicing: the newest point's time. Anchoring to the
 * data (rather than the wall clock) keeps a slightly stale series from
 * rendering empty.
 */
export function latestTimestamp(series: Timestamped[][]): number | undefined {
  let max: number | undefined;
  for (const s of series) {
    for (const p of s) {
      const t = ts(p);
      if (Number.isFinite(t) && (max === undefined || t > max)) max = t;
    }
  }
  return max;
}

/** Points in (end - range, end]. `all` returns every valid point. */
export function sliceRange<T extends Timestamped>(points: T[], range: TimeRange, end: number | undefined): T[] {
  const valid = points.filter((p) => Number.isFinite(ts(p)));
  if (range === "all" || end === undefined) return valid;
  const start = end - RANGE_MS[range];
  return valid.filter((p) => {
    const t = ts(p);
    return t > start && t <= end;
  });
}

/** Points in the window immediately before the current one: (end - 2r, end - r]. */
export function slicePreviousRange<T extends Timestamped>(points: T[], range: TimeRange, end: number | undefined): T[] {
  if (range === "all" || end === undefined) return [];
  return sliceRange(points, range, end - RANGE_MS[range]);
}

export type Aggregate = "mean" | "sum" | "last" | "weighted";

/**
 * Reduce a numeric field. `weighted` averages `key` weighted by `weightKey`
 * (e.g. success rate weighted by attempts) and falls back to the mean when
 * all weights are zero.
 */
export function aggregate<T>(
  points: T[],
  key: keyof T,
  how: Aggregate,
  weightKey?: keyof T,
): number | undefined {
  const values = points
    .map((p) => ({ v: Number(p[key]), w: weightKey ? Number(p[weightKey]) : 1 }))
    .filter((x) => Number.isFinite(x.v));
  if (values.length === 0) return undefined;
  switch (how) {
    case "sum":
      return values.reduce((s, x) => s + x.v, 0);
    case "last":
      return values[values.length - 1].v;
    case "weighted": {
      const totalW = values.reduce((s, x) => s + (Number.isFinite(x.w) ? x.w : 0), 0);
      if (totalW > 0) return values.reduce((s, x) => s + x.v * (Number.isFinite(x.w) ? x.w : 0), 0) / totalW;
      return values.reduce((s, x) => s + x.v, 0) / values.length;
    }
    case "mean":
    default:
      return values.reduce((s, x) => s + x.v, 0) / values.length;
  }
}

export interface PeriodDelta {
  current?: number;
  previous?: number;
  /** Absolute change (current - previous). */
  change?: number;
  /** Relative change in percent; undefined when previous is 0 or missing. */
  changePct?: number;
}

export function periodDelta(current: number | undefined, previous: number | undefined): PeriodDelta {
  if (current === undefined || previous === undefined) return { current, previous };
  const change = current - previous;
  const changePct = previous !== 0 ? (change / Math.abs(previous)) * 100 : undefined;
  return { current, previous, change, changePct };
}

/** Whether a change is good news, given whether higher values are better. */
export function deltaSentiment(delta: PeriodDelta, higherIsBetter: boolean, epsilon = 1e-9): "up" | "down" | "flat" {
  if (delta.change === undefined || Math.abs(delta.change) < epsilon) return "flat";
  const improved = higherIsBetter ? delta.change > 0 : delta.change < 0;
  return improved ? "up" : "down";
}
