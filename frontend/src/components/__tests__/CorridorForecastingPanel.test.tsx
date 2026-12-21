import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import { ApiError } from "@/lib/api/api";
import { trendsToHealthHistory, type CorridorSeriesPoint } from "@/lib/api/corridor-insights";
import { generateForecast } from "@/components/charts/CorridorHealthForecastChart";

const trends = vi.fn();
vi.mock("@/lib/react-query/queries", () => ({
  useCorridorTrendsMany: (keys: string[], window: string) => trends(keys, window),
}));
vi.mock("next/dynamic", () => ({
  default: () =>
    function Chart({ forecast }: { forecast: { corridorId: string } }) {
      return <div data-testid="forecast-chart">{forecast.corridorId}</div>;
    },
}));

import { CorridorForecastingPanel, MIN_HISTORY_POINTS } from "../CorridorForecastingPanel";

const corridor = (id: string) =>
  ({ id, source_asset: "USDC", destination_asset: id, health_score: 90 }) as never;

function series(n: number, rate = 95): CorridorSeriesPoint[] {
  return Array.from({ length: n }, (_, i) => ({
    bucket_start: `2030-01-${String(i + 1).padStart(2, "0")}T00:00:00Z`,
    total_transactions: 10,
    successful_transactions: 9,
    failed_transactions: 1,
    success_rate: rate - i,
    volume_usd: 100,
    avg_latency_ms: 300,
    liquidity_depth_usd: 1000,
  }));
}

describe("CorridorForecastingPanel (#2999)", () => {
  beforeEach(() => trends.mockReset());

  it("forecasts from fetched history", () => {
    trends.mockReturnValue([{ isPending: false, isError: false, data: { series: series(10) } }]);
    render(<CorridorForecastingPanel corridors={[corridor("PHP")]} />);
    expect(trends).toHaveBeenCalledWith(["PHP"], "30d");
    expect(screen.getByTestId("forecast-chart").textContent).toBe("PHP");
  });

  it("shows the empty state when history is too short or missing", () => {
    trends.mockReturnValue([
      { isPending: false, isError: false, data: { series: series(MIN_HISTORY_POINTS - 1) } },
      { isPending: false, isError: true, error: new ApiError(404, "no data") },
    ]);
    render(<CorridorForecastingPanel corridors={[corridor("A"), corridor("B")]} />);
    expect(screen.queryByTestId("forecast-chart")).toBeNull();
    expect(screen.getAllByTestId("forecast-insufficient")).toHaveLength(2);
  });

  it("shows an error state for other failures", () => {
    trends.mockReturnValue([{ isPending: false, isError: true, error: new Error("500") }]);
    render(<CorridorForecastingPanel corridors={[corridor("A")]} />);
    expect(screen.getByTestId("forecast-error").textContent).toContain("500");
  });
});

describe("trendsToHealthHistory", () => {
  it("drops empty buckets and keeps the daily success rate", () => {
    const s = series(3);
    s[1] = { ...s[1], success_rate: null, total_transactions: 0 };
    const h = trendsToHealthHistory({ series: s });
    expect(h).toEqual([
      { date: "2030-01-01", health: 95 },
      { date: "2030-01-03", health: 93 },
    ]);
  });

  it("feeds the forecaster with confidence bands", () => {
    const f = generateForecast(trendsToHealthHistory({ series: series(10) }), "X", "X", 7);
    const future = f.points.filter((p: { actual: number | null }) => p.actual === null);
    expect(future).toHaveLength(7);
    for (const p of future as { lower: number; upper: number; forecast: number }[]) {
      expect(p.lower).toBeLessThanOrEqual(p.forecast);
      expect(p.upper).toBeGreaterThanOrEqual(p.forecast);
    }
  });
});
