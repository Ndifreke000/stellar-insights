import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { screen, waitFor, within, fireEvent } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import { AnchorScorecards } from "../AnchorScorecards";

const replace = vi.fn();
let currentQuery = "";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ replace }),
  usePathname: () => "/en/anchors/scorecards",
  useSearchParams: () => new URLSearchParams(currentQuery),
}));

vi.mock("@/i18n/navigation", () => ({
  Link: ({ href, children, ...rest }: { href: string; children: React.ReactNode }) => (
    <a href={href} {...rest}>{children}</a>
  ),
}));

const anchors = [
  { id: "a1", name: "Alpha Pay", stellar_account: "GALPHA", reliability_score: 70, asset_coverage: 2, failure_rate: 4, total_transactions: 1000, successful_transactions: 960, failed_transactions: 40, status: "yellow" },
  { id: "b2", name: "Beta Remit", stellar_account: "GBETA", reliability_score: 99, asset_coverage: 5, failure_rate: 1, total_transactions: 200, successful_transactions: 198, failed_transactions: 2, status: "green" },
];

function score(id: string, composite: number, latency: number) {
  return {
    anchor_id: id,
    methodology_version: "1.0",
    composite_score: composite,
    status: "Green",
    methodology_doc_url: "https://docs.example/score",
    computed_at: "2026-01-01T00:00:00Z",
    components: [
      { name: "availability", raw_metric: 99, normalized_score: 99, weight: 0.3, weighted_score: 29.7, description: "" },
      { name: "latency", raw_metric: 3000, normalized_score: latency, weight: 0.2, weighted_score: latency * 0.2, description: "" },
    ],
  };
}

function json(body: unknown, status = 200) {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
}

beforeEach(() => {
  currentQuery = "";
  replace.mockClear();
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) => {
    const url = String(input);
    if (url.includes("/anchors?")) return json({ data: anchors, pagination: { limit: 50, total: 2, has_next: false, has_prev: false, next_cursor: null, prev_cursor: null, offset: null, next_offset: null, prev_offset: null } });
    if (url.endsWith("/anchors/a1/score")) return json(score("a1", 96, 92));
    if (url.endsWith("/anchors/b2/score")) return json({ message: "boom" }, 500);
    if (url.endsWith("/settlement-stages")) {
      return json({ anchor_id: "a1", total_sample_count: 10, overall_p50_ms: 4000, overall_p95_ms: 9000, stages: [{ stage: "on_chain", p50_ms: 1000, p95_ms: 2000, avg_ms: 1100, sample_count: 10 }] });
    }
    return json({}, 404);
  });
});

afterEach(() => vi.restoreAllMocks());

describe("AnchorScorecards", () => {
  it("ranks by composite score and falls back to reliability when a score fails", async () => {
    renderWithProviders(<AnchorScorecards />);
    const cards = await screen.findAllByRole("article");
    expect(cards).toHaveLength(2);
    await waitFor(() =>
      expect(screen.getByText(/score breakdown is unavailable/i)).toBeInTheDocument(),
      // The score query retries once before reporting the failure.
      { timeout: 4000 },
    );
    // Beta still ranks on its 99 reliability score, ahead of Alpha's 96.
    expect(within(screen.getAllByRole("article")[0]).getByText("Beta Remit")).toBeInTheDocument();
    expect(screen.getByText(/Methodology 1.0/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /how scores work/i })).toHaveAttribute("href", "https://docs.example/score");
  });

  it("writes compare selections into the URL and renders the comparison", async () => {
    currentQuery = "compare=a1,b2";
    renderWithProviders(<AnchorScorecards />);
    expect(await screen.findByText(/Comparing 2 anchors/)).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("row", { name: /Latency/ })).toHaveTextContent("92"));

    fireEvent.click(screen.getByRole("button", { name: /Remove Alpha Pay from comparison/ }));
    expect(replace).toHaveBeenCalledWith("/en/anchors/scorecards?compare=b2", { scroll: false });
  });

  it("filters by tier from the URL", async () => {
    currentQuery = "tier=fair";
    renderWithProviders(<AnchorScorecards />);
    expect(await screen.findByText(/No anchors match these filters/)).toBeInTheDocument();
  });

  it("loads settlement stages on expand", async () => {
    renderWithProviders(<AnchorScorecards />);
    await screen.findAllByRole("article");
    const alpha = screen.getByText("Alpha Pay").closest("article") as HTMLElement;
    fireEvent.click(within(alpha).getByRole("button", { name: /Show settlement stages/ }));
    expect(await within(alpha).findByText("On-chain")).toBeInTheDocument();
    expect(within(alpha).getByText("End to end")).toBeInTheDocument();
  });

  it("shows a retryable error when anchors fail to load", async () => {
    vi.mocked(globalThis.fetch).mockImplementation(async () => json({ message: "down" }, 503));
    renderWithProviders(<AnchorScorecards />);
    expect(await screen.findByRole("alert")).toHaveTextContent(/could not be loaded/);
  });
});
