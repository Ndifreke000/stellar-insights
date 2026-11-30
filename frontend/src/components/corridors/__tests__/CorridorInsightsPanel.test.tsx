import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import { CorridorInsightsPanel } from "@/components/corridors/CorridorInsightsPanel";

vi.mock("@/i18n/navigation", () => ({
  Link: ({ href, children }: { href: string; children: React.ReactNode }) => <a href={href}>{children}</a>,
}));

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

const health = {
  corridor_key: "USDC->XLM", window: "7d", from: "", to: "", score: 82.4, grade: "B", status: "degraded",
  components: [
    { name: "success_rate", weight: 0.4, score: 95, contribution: 38, value: 95, unit: "%", explanation: "" },
    { name: "liquidity", weight: 0.2, score: null, contribution: 0, value: null, unit: "usd", explanation: "" },
  ],
  penalties: [{ reason: "2 adverse anomalies", points: 4 }],
  reasons: ["Latency rose 30% week over week"],
  data_points: 168, anomalies: [], generated_at: "",
};
const anomalies = {
  corridor_key: "USDC->XLM", threshold: 3.5, detect_hours: 24, from: "", to: "", corridors_scanned: 1, generated_at: "",
  anomalies: [
    { corridor_key: "USDC->XLM", metric: "failure_rate", hour: "2026-04-30T10:00:00Z", observed: 0.2, expected: 0.02, robust_z: 7.1, direction: "spike", severity: "critical", adverse: true, explanation: "Failures jumped" },
  ],
};

let fetchMock: ReturnType<typeof vi.fn>;
beforeEach(() => {
  fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.includes("/health-score")) return json(health);
    if (url.includes("/anomalies")) return json(anomalies);
    return json({}, 404);
  });
  vi.stubGlobal("fetch", fetchMock);
});
afterEach(() => vi.unstubAllGlobals());

describe("CorridorInsightsPanel", () => {
  it("renders the explained health score, anomalies and report links", async () => {
    renderWithProviders(<CorridorInsightsPanel corridorKey="USDC->XLM" window="7d" />);
    expect(await screen.findByText("B")).toBeInTheDocument();
    expect(screen.getByText("82.4/100")).toBeInTheDocument();
    expect(screen.getByText("degraded")).toBeInTheDocument();
    expect(screen.getByRole("meter", { name: "Success rate" })).toHaveAttribute("aria-valuenow", "95");
    expect(screen.getByText("Liquidity: not enough data")).toBeInTheDocument();
    expect(screen.getByText(/Latency rose 30%/)).toBeInTheDocument();
    expect(screen.getByText(/−4.0 pts: 2 adverse anomalies/)).toBeInTheDocument();
    expect(await screen.findByText("Failures jumped")).toBeInTheDocument();
    expect(screen.getByText(/observed 20.0% vs expected 2.0%/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Download CSV report for 7d" })).toHaveAttribute(
      "href",
      "http://localhost:8080/api/export/corridors/USDC-%3EXLM/report?format=csv&window=7d",
    );
    expect(String(fetchMock.mock.calls[0][0])).toContain("/corridors/USDC-%3EXLM/");
  });

  it("shows an empty state for NO_CORRIDOR_DATA without retrying", async () => {
    fetchMock.mockImplementation(async () => json({ code: "NO_CORRIDOR_DATA", message: "none" }, 404));
    renderWithProviders(<CorridorInsightsPanel corridorKey="X->Y" window="24h" />);
    expect(await screen.findAllByText(/No hourly data is stored/)).toHaveLength(2);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  it("offers a retry on other failures", async () => {
    fetchMock.mockImplementation(async () => json({ message: "boom" }, 500));
    renderWithProviders(<CorridorInsightsPanel corridorKey="X->Y" window="24h" />);
    expect(await screen.findAllByText(/Could not load this panel/, {}, { timeout: 4000 })).toHaveLength(2);
  });
});
