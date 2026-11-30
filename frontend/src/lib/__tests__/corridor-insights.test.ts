import { afterEach, describe, expect, it, vi } from "vitest";
import {
  corridorReportUrl,
  encodeCorridorKey,
  getCorridorAnomalies,
  getCorridorHealthScore,
  getNetworkAnomalies,
  insightLabel,
  insightWindowFor,
  isNoCorridorData,
  sortAnomalies,
  type Anomaly,
} from "@/lib/api/corridor-insights";
import { ApiError } from "@/lib/api/api";

const anomaly = (over: Partial<Anomaly>): Anomaly => ({
  corridor_key: "k",
  metric: "volume_usd",
  hour: "2026-01-01T00:00:00Z",
  observed: 1,
  expected: 1,
  robust_z: 4,
  direction: "spike",
  severity: "medium",
  adverse: false,
  explanation: "",
  ...over,
});

describe("encodeCorridorKey", () => {
  it("encodes arrows and colons once, even if already encoded", () => {
    expect(encodeCorridorKey("USDC:GA->XLM:native")).toBe("USDC%3AGA-%3EXLM%3Anative");
    expect(encodeCorridorKey("USDC%3AGA-%3EXLM")).toBe("USDC%3AGA-%3EXLM");
    expect(encodeCorridorKey("100%")).toBe("100%25");
  });
});

describe("fetchers", () => {
  afterEach(() => vi.restoreAllMocks());

  it("hit the documented paths", async () => {
    const spy = vi.spyOn(globalThis, "fetch").mockImplementation(async () => new Response("{}"));
    await getCorridorHealthScore("A->B", "7d");
    await getCorridorAnomalies("A->B", "24h");
    await getNetworkAnomalies({ minSeverity: "high", adverseOnly: true, limit: 999 });
    await getNetworkAnomalies();
    const urls = spy.mock.calls.map((c) => String(c[0]));
    expect(urls).toEqual([
      "http://localhost:8080/api/corridors/A-%3EB/health-score?window=7d",
      "http://localhost:8080/api/corridors/A-%3EB/anomalies?lookback=24h",
      "http://localhost:8080/api/anomalies?min_severity=high&adverse_only=true&limit=200",
      "http://localhost:8080/api/anomalies",
    ]);
  });

  it("builds the report URL", () => {
    expect(corridorReportUrl("A->B", "csv", "30d")).toBe(
      "http://localhost:8080/api/export/corridors/A-%3EB/report?format=csv&window=30d",
    );
  });
});

describe("helpers", () => {
  it("detects the no-data 404", () => {
    expect(isNoCorridorData(new ApiError(404, "x"))).toBe(true);
    expect(isNoCorridorData(new ApiError(500, "x"))).toBe(false);
    expect(isNoCorridorData(new Error("x"))).toBe(false);
  });

  it("labels and maps windows", () => {
    expect(insightLabel("failure_rate")).toBe("Failure rate");
    expect(insightLabel("new_thing")).toBe("New thing");
    expect(insightWindowFor("24h")).toBe("24h");
    expect(insightWindowFor("all")).toBe("30d");
  });

  it("sorts by severity, then adverse, then recency", () => {
    const sorted = sortAnomalies([
      anomaly({ explanation: "old-medium" }),
      anomaly({ severity: "critical", explanation: "critical" }),
      anomaly({ adverse: true, explanation: "adverse-medium" }),
      anomaly({ hour: "2026-02-01T00:00:00Z", explanation: "new-medium" }),
    ]);
    expect(sorted.map((a) => a.explanation)).toEqual(["critical", "adverse-medium", "new-medium", "old-medium"]);
  });
});
