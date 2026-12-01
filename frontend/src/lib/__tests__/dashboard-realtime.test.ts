import { describe, expect, it } from "vitest";
import { applyCorridorUpdate } from "@/lib/dashboard-realtime";
import type { CorridorUpdate } from "@/hooks/useRealtimeCorridors";

const base = () => ({
  kpi: { successRate: { value: 90, trend: 1 }, other: { value: 1 } },
  corridors: [
    { id: "A", volume24h: 1, name: "a" },
    { id: "B", volume24h: 2, name: "b" },
  ],
});
const upd = (over: Partial<CorridorUpdate>): CorridorUpdate => ({
  corridor_key: "A",
  asset_a_code: "",
  asset_a_issuer: "",
  asset_b_code: "",
  asset_b_issuer: "",
  ...over,
});

describe("applyCorridorUpdate", () => {
  it("patches success rate and corridor volume immutably", () => {
    const prev = base();
    const snapshot = JSON.stringify(prev);
    const next = applyCorridorUpdate(prev, upd({ success_rate: 97, liquidity_volume_24h_usd: 500 }))!;
    expect(next.kpi.successRate).toEqual({ value: 97, trend: 1 });
    expect(next.corridors[0].volume24h).toBe(500);
    expect(next.corridors[1]).toBe(prev.corridors[1]);
    expect(next).not.toBe(prev);
    expect(next.kpi).not.toBe(prev.kpi);
    expect(JSON.stringify(prev)).toBe(snapshot);
  });

  it("returns the same object when nothing applies", () => {
    const prev = base();
    expect(applyCorridorUpdate(prev, upd({ corridor_key: "Z", liquidity_volume_24h_usd: 5 }))).toBe(prev);
    expect(applyCorridorUpdate(prev, upd({ success_rate: Number.NaN }))).toBe(prev);
    expect(applyCorridorUpdate(null, upd({ success_rate: 1 }))).toBeNull();
  });
});
