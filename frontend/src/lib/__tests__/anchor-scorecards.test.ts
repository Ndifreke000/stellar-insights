import { afterEach, describe, expect, it, vi } from "vitest";
import {
  compareComponents,
  componentLabel,
  formatLatency,
  getAnchorScore,
  getAnchorSettlementStages,
  rankScorecards,
  scoreGrade,
  scoreTier,
  stageLabel,
  weakestComponent,
  type AnchorHealthScoreExplanation,
  type ScorecardRow,
} from "@/lib/api/anchor-scorecards";
import type { AnchorMetrics } from "@/lib/api/types";

function anchor(over: Partial<AnchorMetrics>): AnchorMetrics {
  return {
    id: "a",
    name: "Anchor",
    stellar_account: "GA",
    reliability_score: 90,
    asset_coverage: 1,
    failure_rate: 1,
    total_transactions: 100,
    successful_transactions: 99,
    failed_transactions: 1,
    status: "green",
    ...over,
  };
}

function explanation(
  id: string,
  composite: number,
  comps: [string, number, number][],
): AnchorHealthScoreExplanation {
  return {
    anchor_id: id,
    methodology_version: "v1",
    composite_score: composite,
    status: "Green",
    methodology_doc_url: "",
    computed_at: "2026-01-01T00:00:00Z",
    components: comps.map(([name, normalized_score, weight]) => ({
      name,
      normalized_score,
      weight,
      raw_metric: 0,
      weighted_score: normalized_score * weight,
      description: "",
    })),
  };
}

describe("scoreTier / scoreGrade", () => {
  it("maps scores to tiers at the boundaries", () => {
    expect(scoreTier(95)).toBe("excellent");
    expect(scoreTier(90)).toBe("excellent");
    expect(scoreTier(89.9)).toBe("good");
    expect(scoreTier(60)).toBe("fair");
    expect(scoreTier(10)).toBe("poor");
    expect(scoreTier(Number.NaN)).toBe("poor");
  });

  it("assigns letter grades", () => {
    expect(scoreGrade(99)).toBe("A+");
    expect(scoreGrade(91)).toBe("A");
    expect(scoreGrade(85)).toBe("B");
    expect(scoreGrade(72)).toBe("C");
    expect(scoreGrade(61)).toBe("D");
    expect(scoreGrade(3)).toBe("F");
    expect(scoreGrade(Number.POSITIVE_INFINITY)).toBe("–");
  });
});

describe("labels", () => {
  it("uses known labels and humanises unknown names", () => {
    expect(componentLabel("toml_validity")).toBe("stellar.toml");
    expect(componentLabel("new_metric")).toBe("New metric");
    expect(stageLabel("on_chain")).toBe("On-chain");
    expect(stageLabel("kyc_wait")).toBe("Kyc wait");
  });
});

describe("rankScorecards", () => {
  const rows: ScorecardRow[] = [
    { anchor: anchor({ id: "1", name: "Bravo", reliability_score: 80, failure_rate: 5, total_transactions: 10 }) },
    {
      anchor: anchor({ id: "2", name: "Alpha", reliability_score: 70, failure_rate: 1, total_transactions: 500 }),
      score: explanation("2", 95, []),
    },
    { anchor: anchor({ id: "3", name: "Charlie", reliability_score: 80, failure_rate: 3, total_transactions: 50 }) },
  ];

  it("ranks by composite score, falling back to reliability", () => {
    expect(rankScorecards(rows, "composite").map((r) => r.anchor.id)).toEqual(["2", "1", "3"]);
  });

  it("ranks failure rate ascending", () => {
    expect(rankScorecards(rows, "failure_rate").map((r) => r.anchor.id)).toEqual(["2", "3", "1"]);
  });

  it("ranks volume descending and names alphabetically", () => {
    expect(rankScorecards(rows, "volume").map((r) => r.anchor.id)).toEqual(["2", "3", "1"]);
    expect(rankScorecards(rows, "name").map((r) => r.anchor.name)).toEqual(["Alpha", "Bravo", "Charlie"]);
  });

  it("does not mutate its input", () => {
    const copy = [...rows];
    rankScorecards(rows, "name");
    expect(rows).toEqual(copy);
  });
});

describe("compareComponents", () => {
  it("aligns components and picks a leader per component", () => {
    const a = explanation("a", 90, [["availability", 99, 0.3], ["latency", 70, 0.2]]);
    const b = explanation("b", 80, [["availability", 95, 0.3], ["latency", 88, 0.2], ["toml_validity", 50, 0.1]]);
    const result = compareComponents([a, b, undefined]);
    expect(result.map((r) => r.name)).toEqual(["availability", "latency", "toml_validity"]);
    expect(result[0]).toMatchObject({ scores: [99, 95, undefined], leader: 0 });
    expect(result[1].leader).toBe(1);
    expect(result[2]).toMatchObject({ scores: [undefined, 50, undefined], leader: 1 });
  });

  it("returns nothing when no explanation has loaded", () => {
    expect(compareComponents([undefined])).toEqual([]);
  });
});

describe("weakestComponent", () => {
  it("weighs the shortfall by the component weight", () => {
    const exp = explanation("a", 80, [
      ["availability", 60, 0.1], // gap 4
      ["success_rate", 80, 0.4], // gap 8
    ]);
    expect(weakestComponent(exp)?.name).toBe("success_rate");
    expect(weakestComponent(undefined)).toBeUndefined();
  });
});

describe("formatLatency", () => {
  it("chooses a unit", () => {
    expect(formatLatency(850.4)).toBe("850ms");
    expect(formatLatency(3400)).toBe("3.4s");
    expect(formatLatency(126_000)).toBe("2.1m");
    expect(formatLatency(-1)).toBe("–");
  });
});

describe("fetchers", () => {
  afterEach(() => vi.restoreAllMocks());

  it("requests the score and stages endpoints with an encoded id", async () => {
    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockImplementation(async () => new Response(JSON.stringify({ ok: true }), { status: 200 }));
    await getAnchorScore("a/b");
    await getAnchorSettlementStages("id-1");
    expect(fetchMock.mock.calls[0][0]).toBe("http://localhost:8080/api/anchors/a%2Fb/score");
    expect(fetchMock.mock.calls[1][0]).toBe("http://localhost:8080/api/anchors/id-1/settlement-stages");
  });
});
