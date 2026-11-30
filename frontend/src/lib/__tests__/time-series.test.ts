import { describe, expect, it } from "vitest";
import {
  aggregate,
  deltaSentiment,
  latestTimestamp,
  periodDelta,
  sliceRange,
  slicePreviousRange,
} from "@/lib/time-series";

const H = 60 * 60 * 1000;
const END = Date.parse("2026-03-10T00:00:00Z");
const at = (hoursAgo: number, v: number, w = 1) => ({
  timestamp: new Date(END - hoursAgo * H).toISOString(),
  v,
  w,
});

const series = [at(0, 10), at(12, 20), at(23, 30), at(30, 40), at(47, 50), at(24 * 8, 60)];

describe("latestTimestamp", () => {
  it("finds the newest valid point across series", () => {
    expect(latestTimestamp([series, [{ timestamp: "garbage" }]])).toBe(END);
    expect(latestTimestamp([[]])).toBeUndefined();
  });
});

describe("sliceRange / slicePreviousRange", () => {
  it("returns the current window inclusive of the end", () => {
    expect(sliceRange(series, "24h", END).map((p) => p.v)).toEqual([10, 20, 30]);
    expect(sliceRange(series, "7d", END)).toHaveLength(5);
    expect(sliceRange(series, "all", END)).toHaveLength(6);
  });

  it("returns the immediately preceding window", () => {
    expect(slicePreviousRange(series, "24h", END).map((p) => p.v)).toEqual([40, 50]);
    expect(slicePreviousRange(series, "all", END)).toEqual([]);
    expect(slicePreviousRange(series, "7d", undefined)).toEqual([]);
  });

  it("drops invalid timestamps", () => {
    expect(sliceRange([{ timestamp: "x" }], "all", END)).toEqual([]);
  });
});

describe("aggregate", () => {
  const pts = [at(2, 90, 100), at(1, 50, 0), at(0, 100, 300)];
  it("supports mean, sum, last and weighted", () => {
    expect(aggregate(pts, "v", "mean")).toBeCloseTo(80);
    expect(aggregate(pts, "v", "sum")).toBe(240);
    expect(aggregate(pts, "v", "last")).toBe(100);
    expect(aggregate(pts, "v", "weighted", "w")).toBeCloseTo(97.5);
  });
  it("falls back to the mean with zero weights and handles empty input", () => {
    expect(aggregate([at(0, 2, 0), at(1, 4, 0)], "v", "weighted", "w")).toBe(3);
    expect(aggregate([], "v", "mean")).toBeUndefined();
  });
});

describe("periodDelta / deltaSentiment", () => {
  it("computes absolute and relative change", () => {
    expect(periodDelta(110, 100)).toEqual({ current: 110, previous: 100, change: 10, changePct: 10 });
    expect(periodDelta(5, 0).changePct).toBeUndefined();
    expect(periodDelta(5, undefined)).toEqual({ current: 5, previous: undefined });
  });
  it("judges direction by whether higher is better", () => {
    expect(deltaSentiment(periodDelta(110, 100), true)).toBe("up");
    expect(deltaSentiment(periodDelta(110, 100), false)).toBe("down");
    expect(deltaSentiment(periodDelta(100, 100), true)).toBe("flat");
    expect(deltaSentiment(periodDelta(1, undefined), true)).toBe("flat");
  });
});
