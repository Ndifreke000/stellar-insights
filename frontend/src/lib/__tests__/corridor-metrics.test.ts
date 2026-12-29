import { describe, expect, it } from "vitest";
import { formatLatency, formatSlippage, isMeasured, NOT_MEASURED } from "@/lib/corridor-metrics";

describe("corridor metric helpers", () => {
  it("reads the backend's 0 and missing values as not measured", () => {
    expect(isMeasured(0)).toBe(false);
    expect(formatLatency(0)).toBe(NOT_MEASURED);
    expect(formatLatency(0, "n/a")).toBe("n/a");
    expect(formatSlippage(undefined)).toBe(NOT_MEASURED);
  });

  it("formats measured values", () => {
    expect(formatLatency(487.4)).toBe("487ms");
    expect(formatSlippage(12.5)).toBe("12.50 bps");
  });
});
