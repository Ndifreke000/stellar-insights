import { describe, it, expect, vi } from "vitest";
import {
  buildCorridorExportUrl,
  fetchCorridorExport,
  filenameFromDisposition,
  parseCostHeaders,
  ExportError,
} from "../analytics-export";

const CSV = "corridor_key,source_asset_code\nUSDC-XLM,USDC\n";

function response(body: string, init: ResponseInit) {
  return new Response(body, init);
}

describe("analytics export client (#2998)", () => {
  it("builds the backend URL with range and format", () => {
    const url = buildCorridorExportUrl("http://api/api/", {
      format: "csv",
      start: new Date("2026-01-01T00:00:00Z"),
      end: new Date("2026-01-31T00:00:00Z"),
    });
    expect(url).toBe(
      "http://api/api/export/corridors?format=csv&start_date=2026-01-01T00%3A00%3A00.000Z&end_date=2026-01-31T00%3A00%3A00.000Z",
    );
  });

  it("CSV download matches backend output and surfaces cost headers", async () => {
    const fetchImpl = vi.fn().mockResolvedValue(
      response(CSV, {
        status: 200,
        headers: {
          "content-type": "text/csv",
          "content-disposition": 'attachment; filename="corridors_export.csv"',
          "x-cost-estimate": "1.5",
          "x-remaining-budget": "98.5",
          "x-total-budget": "100",
          "x-tier": "Anonymous",
        },
      }),
    );
    const progress = vi.fn();
    const res = await fetchCorridorExport("u", "csv", progress, fetchImpl as unknown as typeof fetch);
    expect(await res.blob.text()).toBe(CSV);
    expect(res.filename).toBe("corridors_export.csv");
    expect(res.cost).toMatchObject({ estimate: 1.5, remainingBudget: 98.5, totalBudget: 100, tier: "Anonymous" });
    expect(progress).toHaveBeenCalled();
  });

  it("range over the limit shows the backend error", async () => {
    const fetchImpl = vi.fn().mockResolvedValue(
      response(
        JSON.stringify({ error: { code: "RANGE_TOO_WIDE", message: "Requested range is 120 days; exports are limited to 90 days" } }),
        { status: 400, headers: { "content-type": "application/json" } },
      ),
    );
    await expect(fetchCorridorExport("u", "csv", undefined, fetchImpl as unknown as typeof fetch)).rejects.toMatchObject({
      status: 400,
      code: "RANGE_TOO_WIDE",
      message: expect.stringContaining("limited to 90 days"),
    });
  });

  it("insufficient budget is reported as an ExportError with cost", async () => {
    const fetchImpl = vi.fn().mockResolvedValue(
      response(JSON.stringify({ error: "RATE_LIMITED", code: "INSUFFICIENT_BUDGET", message: "Insufficient budget" }), {
        status: 429,
        headers: { "x-remaining-budget": "0" },
      }),
    );
    const err = await fetchCorridorExport("u", "json", undefined, fetchImpl as unknown as typeof fetch).catch((e) => e);
    expect(err).toBeInstanceOf(ExportError);
    expect(err.code).toBe("INSUFFICIENT_BUDGET");
    expect(err.cost.remainingBudget).toBe(0);
  });

  it("parses helpers", () => {
    expect(filenameFromDisposition(null, "x.csv")).toBe("x.csv");
    expect(parseCostHeaders(new Headers()).estimate).toBeNull();
  });
});
