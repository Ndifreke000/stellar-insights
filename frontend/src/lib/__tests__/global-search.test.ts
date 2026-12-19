import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  clearRecent,
  getUnifiedSearch,
  groupUnifiedResults,
  loadRecent,
  mapUnifiedResult,
  matchScore,
  MAX_RECENT,
  pushRecent,
  rankCorridors,
  RECENT_KEY,
  searchAnchors,
  type EntityResult,
  type UnifiedSearchResult,
} from "@/lib/global-search";
import type { AnchorMetrics } from "@/lib/api/types";
import type { CorridorMetrics } from "@/lib/api/corridors";

const anchor = (id: string, name: string, account = `G${id.toUpperCase()}XXXXXXXX`): AnchorMetrics => ({
  id,
  name,
  stellar_account: account,
  reliability_score: 90,
  asset_coverage: 1,
  failure_rate: 1,
  total_transactions: 1,
  successful_transactions: 1,
  failed_transactions: 0,
  status: "green",
});

const corridor = (id: string, src: string, dst: string): CorridorMetrics => ({
  id,
  source_asset: src,
  destination_asset: dst,
  success_rate: 98.25,
  total_attempts: 1,
  successful_payments: 1,
  failed_payments: 0,
  average_latency_ms: 1,
  median_latency_ms: 1,
  p95_latency_ms: 1,
  p99_latency_ms: 1,
  liquidity_depth_usd: 1,
  liquidity_volume_24h_usd: 1,
  liquidity_trend: "stable",
  average_slippage_bps: 1,
  health_score: 91.4,
  last_updated: "",
});

describe("matchScore", () => {
  it("orders exact > prefix > word prefix > substring > subsequence", () => {
    expect(matchScore("usdc", "USDC")).toBe(100);
    expect(matchScore("us", "USDC")).toBe(75);
    expect(matchScore("xlm", "USDC → XLM")).toBe(60);
    expect(matchScore("sdc", "USDC")).toBe(40);
    expect(matchScore("udc", "USDC")).toBe(10);
    expect(matchScore("zzz", "USDC")).toBe(0);
    expect(matchScore("  ", "USDC")).toBe(0);
  });
});

describe("searchAnchors", () => {
  const anchors = [anchor("1", "MoneyGram"), anchor("2", "Anclap"), anchor("3", "Money Express")];

  it("ranks by match quality then name", () => {
    expect(searchAnchors(anchors, "money").map((r) => r.label)).toEqual(["Money Express", "MoneyGram"]);
  });

  it("builds an anchor detail link and a shortened account", () => {
    const [r] = searchAnchors(anchors, "anclap");
    expect(r.href).toBe("/anchors/G2XXXXXXXX");
    expect(r.sublabel).toBe("G2XXXX…XXXX");
  });

  it("returns nothing for a blank query and respects the limit", () => {
    expect(searchAnchors(anchors, " ")).toEqual([]);
    expect(searchAnchors(anchors, "m", 1)).toHaveLength(1);
  });
});

describe("rankCorridors", () => {
  it("keeps every backend result, best label match first", () => {
    const res = rankCorridors(
      [corridor("EURC-USDC", "EURC", "USDC"), corridor("USDC-XLM", "USDC", "XLM")],
      "usdc",
    );
    expect(res.map((r) => r.id)).toEqual(["USDC-XLM", "EURC-USDC"]);
    expect(res[0]).toMatchObject({
      label: "USDC → XLM",
      href: "/corridors/USDC-XLM",
      sublabel: "98.3% success · health 91",
    });
  });
});

describe("recent items", () => {
  beforeEach(() => localStorage.clear());
  const item = (id: string): EntityResult => ({ kind: "corridor", id, label: id, href: `/corridors/${id}` });

  it("pushes to the front, de-duplicates and caps", () => {
    for (let i = 0; i < MAX_RECENT + 2; i++) pushRecent(item(String(i)));
    pushRecent(item("3"));
    const recent = loadRecent();
    expect(recent).toHaveLength(MAX_RECENT);
    expect(recent[0].id).toBe("3");
    expect(recent.filter((r) => r.id === "3")).toHaveLength(1);
  });

  it("ignores corrupt or unsafe stored entries", () => {
    localStorage.setItem(
      RECENT_KEY,
      JSON.stringify([
        { kind: "anchor", id: "x", label: "X", href: "https://evil.example" },
        { kind: "anchor", id: "y", label: "Y", href: "//evil.example" },
        { kind: "nope", id: "z", label: "Z", href: "/z" },
        item("ok"),
      ]),
    );
    expect(loadRecent().map((r) => r.id)).toEqual(["ok"]);
    localStorage.setItem(RECENT_KEY, "{not json");
    expect(loadRecent()).toEqual([]);
  });

  it("clears", () => {
    pushRecent(item("a"));
    clearRecent();
    expect(loadRecent()).toEqual([]);
  });
});

describe("unified search mapping", () => {
  const hit = (over: Partial<UnifiedSearchResult>): UnifiedSearchResult => ({
    type: "anchor",
    id: "1",
    title: "T",
    subtitle: "S",
    href: "/anchors/1",
    matched_field: "name",
    score: 50,
    ...over,
  });

  it("keeps anchor and corridor hrefs and sends assets to a filtered corridor list", () => {
    expect(mapUnifiedResult(hit({}))).toMatchObject({ kind: "anchor", href: "/anchors/1" });
    expect(mapUnifiedResult(hit({ type: "corridor", href: "/corridors/USDC%3AG-XLM" }))?.href).toBe("/corridors/USDC%3AG-XLM");
    expect(mapUnifiedResult(hit({ type: "asset", title: "USDC", href: "/assets/USDC/GA" }))).toMatchObject({
      kind: "asset",
      href: "/corridors?q=USDC",
    });
  });

  it("drops unsafe or unknown hits", () => {
    expect(mapUnifiedResult(hit({ href: "https://evil.example" }))).toBeNull();
    expect(mapUnifiedResult(hit({ href: "//evil.example" }))).toBeNull();
    expect(mapUnifiedResult(hit({ type: "pool" as UnifiedSearchResult["type"] }))).toBeNull();
  });

  it("groups by kind in score order with a per-kind cap", () => {
    const grouped = groupUnifiedResults(
      [
        hit({ id: "low", score: 10 }),
        hit({ id: "high", score: 90 }),
        hit({ id: "c", type: "corridor", href: "/corridors/c" }),
      ],
      1,
    );
    expect(grouped.anchor.map((e) => e.id)).toEqual(["high"]);
    expect(grouped.corridor.map((e) => e.id)).toEqual(["c"]);
    expect(grouped.asset).toEqual([]);
  });

  it("calls /search with the query and limit", async () => {
    const spy = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(JSON.stringify({ query: "x", results: [], counts: {} })));
    await getUnifiedSearch("usd c", 3);
    expect(String(spy.mock.calls[0][0])).toBe("http://localhost:8080/api/search?q=usd+c&limit=3");
    spy.mockRestore();
  });
});
