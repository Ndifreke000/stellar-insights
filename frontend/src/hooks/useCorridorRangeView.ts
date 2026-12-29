"use client";

import { useMemo } from "react";
import type { CorridorDetailData } from "@/lib/api/corridors";
import { useUrlState } from "@/hooks/useUrlState";
import {
  aggregate,
  latestTimestamp,
  periodDelta,
  sliceRange,
  slicePreviousRange,
  TIME_RANGES,
  type TimeRange,
} from "@/lib/time-series";
import type { ComparisonMetric } from "@/components/corridors/CorridorRangeExplorer";

const DEFAULTS = { range: "30d", compare: false };

const pct = (n: number) => `${n.toFixed(1)}%`;
const usd = (n: number) =>
  new Intl.NumberFormat(undefined, { style: "currency", currency: "USD", notation: "compact", minimumFractionDigits: 0, maximumFractionDigits: 1 }).format(n);
const bps = (n: number) => `${n.toFixed(1)} bps`;

/**
 * The corridor detail page's time-range state (deep-linked via
 * `?range=7d&compare=1`) plus the sliced series and period comparison.
 */
export function useCorridorRangeView(data: CorridorDetailData | null) {
  const [view, setView] = useUrlState(DEFAULTS, { range: TIME_RANGES });
  const range = view.range as TimeRange;
  const compare = view.compare && range !== "all";

  const sliced = useMemo(() => {
    if (!data) return null;
    // Not every backend version sends every series.
    const successRate = data.historical_success_rate ?? [];
    const volume = data.historical_volume ?? [];
    const slippage = data.historical_slippage ?? [];
    const liquidity = data.liquidity_trends ?? [];
    const end = latestTimestamp([successRate, volume, slippage, liquidity]);
    const cur = {
      successRate: sliceRange(successRate, range, end),
      volume: sliceRange(volume, range, end),
      slippage: sliceRange(slippage, range, end),
      liquidity: sliceRange(liquidity, range, end),
    };
    const prev = {
      successRate: slicePreviousRange(successRate, range, end),
      volume: slicePreviousRange(volume, range, end),
      slippage: slicePreviousRange(slippage, range, end),
      liquidity: slicePreviousRange(liquidity, range, end),
    };
    const metrics: ComparisonMetric[] = [
      {
        label: "Success rate",
        delta: periodDelta(
          aggregate(cur.successRate, "success_rate", "weighted", "attempts"),
          aggregate(prev.successRate, "success_rate", "weighted", "attempts"),
        ),
        higherIsBetter: true,
        format: pct,
      },
      {
        label: "Volume",
        delta: periodDelta(aggregate(cur.volume, "volume_usd", "sum"), aggregate(prev.volume, "volume_usd", "sum")),
        higherIsBetter: true,
        format: usd,
      },
    ];
    if (liquidity.length > 0) {
      metrics.push({
        label: "Liquidity (end of period)",
        delta: periodDelta(aggregate(cur.liquidity, "liquidity_usd", "last"), aggregate(prev.liquidity, "liquidity_usd", "last")),
        higherIsBetter: true,
        format: usd,
      });
    }
    if (slippage.length > 0) {
      metrics.push({
        label: "Avg slippage",
        delta: periodDelta(
          aggregate(cur.slippage, "average_slippage_bps", "mean"),
          aggregate(prev.slippage, "average_slippage_bps", "mean"),
        ),
        higherIsBetter: false,
        format: bps,
      });
    }
    return { ...cur, metrics };
  }, [data, range]);

  return {
    range,
    compare,
    setRange: (r: TimeRange) => setView({ range: r }),
    setCompare: (c: boolean) => setView({ compare: c }),
    sliced,
  };
}
