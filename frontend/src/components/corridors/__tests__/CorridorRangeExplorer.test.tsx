import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, renderHook, screen } from "@testing-library/react";
import { CorridorRangeBar, PeriodComparison } from "@/components/corridors/CorridorRangeExplorer";
import { useCorridorRangeView } from "@/hooks/useCorridorRangeView";
import { SuccessRateChart, formatTick, isIntraday } from "@/components/corridor-charts";
import type { CorridorDetailData } from "@/lib/api/corridors";

const replace = vi.fn();
let query = "";
vi.mock("next/navigation", () => ({
  useRouter: () => ({ replace }),
  usePathname: () => "/en/corridors/USDC-XLM",
  useSearchParams: () => new URLSearchParams(query),
}));

const H = 3_600_000;
const END = Date.parse("2026-05-01T00:00:00Z");
const iso = (hoursAgo: number) => new Date(END - hoursAgo * H).toISOString();

function detail(): CorridorDetailData {
  return {
    corridor: {} as CorridorDetailData["corridor"],
    // current 24h: 99% on 300 attempts + 90% on 100 → 96.75 weighted; previous 24h: 90%
    historical_success_rate: [
      { timestamp: iso(30), success_rate: 90, attempts: 100 },
      { timestamp: iso(10), success_rate: 90, attempts: 100 },
      { timestamp: iso(0), success_rate: 99, attempts: 300 },
    ],
    historical_volume: [
      { timestamp: iso(30), volume_usd: 1000 },
      { timestamp: iso(1), volume_usd: 1500 },
    ],
    historical_slippage: [
      { timestamp: iso(30), average_slippage_bps: 10 },
      { timestamp: iso(1), average_slippage_bps: 5 },
    ],
    liquidity_trends: [
      { timestamp: iso(30), liquidity_usd: 2e6, volume_24h_usd: 1 },
      { timestamp: iso(2), liquidity_usd: 3e6, volume_24h_usd: 1 },
    ],
    latency_distribution: [],
  };
}

beforeEach(() => {
  replace.mockClear();
  query = "";
});

describe("useCorridorRangeView", () => {
  it("defaults to 30d without comparison", () => {
    const { result } = renderHook(() => useCorridorRangeView(detail()));
    expect(result.current.range).toBe("30d");
    expect(result.current.compare).toBe(false);
    expect(result.current.sliced?.successRate).toHaveLength(3);
  });

  it("handles the backend's payload, which has no slippage or liquidity history", () => {
    query = "range=24h&compare=1";
    const { historical_slippage: _slippage, ...rest } = detail();
    const data: CorridorDetailData = { ...rest, liquidity_trends: [] };
    const { result } = renderHook(() => useCorridorRangeView(data));
    expect(result.current.sliced?.volume).toHaveLength(1);
    expect(result.current.sliced?.slippage).toEqual([]);
    expect(result.current.sliced?.metrics.map((m) => m.label)).toEqual(["Success rate", "Volume"]);
  });

  it("reads range and compare from the URL and computes deltas", () => {
    query = "range=24h&compare=1";
    const { result } = renderHook(() => useCorridorRangeView(detail()));
    expect(result.current.compare).toBe(true);
    const s = result.current.sliced!;
    expect(s.successRate).toHaveLength(2);
    const [success, volume, liquidity, slippage] = s.metrics;
    expect(success.delta.current).toBeCloseTo(96.75);
    expect(success.delta.previous).toBe(90);
    expect(volume.delta).toMatchObject({ current: 1500, previous: 1000, changePct: 50 });
    expect(liquidity.delta.current).toBe(3e6);
    expect(slippage.higherIsBetter).toBe(false);
  });

  it("never compares on the 'all' range and ignores unknown ranges", () => {
    query = "range=all&compare=1";
    expect(renderHook(() => useCorridorRangeView(detail())).result.current.compare).toBe(false);
    query = "range=1y";
    expect(renderHook(() => useCorridorRangeView(detail())).result.current.range).toBe("30d");
  });

  it("writes changes to the URL", () => {
    const { result } = renderHook(() => useCorridorRangeView(detail()));
    result.current.setRange("7d");
    expect(replace).toHaveBeenCalledWith("/en/corridors/USDC-XLM?range=7d", { scroll: false });
  });
});

describe("CorridorRangeBar", () => {
  it("exposes the ranges as a radio group and disables compare on 'all'", () => {
    const onRange = vi.fn();
    const { rerender } = render(
      <CorridorRangeBar range="7d" compare={false} onRangeChange={onRange} onCompareChange={vi.fn()} />,
    );
    expect(screen.getByRole("radio", { name: "7d" })).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByRole("radio", { name: "24h" }));
    expect(onRange).toHaveBeenCalledWith("24h");
    rerender(<CorridorRangeBar range="all" compare onRangeChange={onRange} onCompareChange={vi.fn()} />);
    expect(screen.getByRole("checkbox")).toBeDisabled();
  });
});

describe("PeriodComparison", () => {
  it("colours changes by whether they are improvements", () => {
    render(
      <PeriodComparison
        range="7d"
        metrics={[
          { label: "Volume", delta: { current: 150, previous: 100, change: 50, changePct: 50 }, higherIsBetter: true, format: String },
          { label: "Slippage", delta: { current: 12, previous: 10, change: 2, changePct: 20 }, higherIsBetter: false, format: String },
          { label: "New", delta: { current: 1 }, higherIsBetter: true, format: String },
        ]}
      />,
    );
    expect(screen.getByText("+50.0%")).toBeInTheDocument();
    expect(screen.getByText("(better)")).toBeInTheDocument();
    expect(screen.getByText("(worse)")).toBeInTheDocument();
    expect(screen.getByText("no prior data")).toBeInTheDocument();
  });
});

describe("corridor charts", () => {
  it("shows an empty state, the range label and an export control", () => {
    render(<SuccessRateChart data={[]} rangeLabel="Last 24 hours" />);
    expect(screen.getByText("No data in this time range")).toBeInTheDocument();
    expect(screen.getByText("Last 24 hours")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Export Historical Success Rate Last 24 hours/ })).toBeInTheDocument();
  });

  it("formats ticks by span", () => {
    expect(isIntraday([{ timestamp: iso(5) }, { timestamp: iso(0) }])).toBe(true);
    expect(isIntraday([{ timestamp: iso(100) }, { timestamp: iso(0) }])).toBe(false);
    expect(formatTick("garbage", true)).toBe("garbage");
  });
});
