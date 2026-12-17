import { describe, it, expect } from "vitest";
import { computeTrend, trendFromPeriod } from "../kpi-trend";

describe("computeTrend (#2996)", () => {
  it("rising success rate shows an up trend", () => {
    expect(computeTrend(95, 90)).toEqual({ trend: 5.6, trendDirection: "up" });
  });

  it("falling value shows a down trend", () => {
    expect(computeTrend(80, 100)).toEqual({ trend: -20, trendDirection: "down" });
  });

  it("no history shows a neutral state", () => {
    expect(computeTrend(95, null)).toEqual({ trend: null, trendDirection: null });
    expect(trendFromPeriod(undefined)).toEqual({ trend: null, trendDirection: null });
  });

  it("unchanged value is flat", () => {
    expect(computeTrend(10, 10)).toEqual({ trend: 0, trendDirection: "flat" });
    expect(computeTrend(0, 0)).toEqual({ trend: 0, trendDirection: "flat" });
  });

  it("zero baseline gives direction without a percentage", () => {
    expect(computeTrend(5, 0)).toEqual({ trend: null, trendDirection: "up" });
  });
});
