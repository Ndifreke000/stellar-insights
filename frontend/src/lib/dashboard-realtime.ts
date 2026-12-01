import type { CorridorUpdate } from "@/hooks/useRealtimeCorridors";

/** The slice of dashboard data that realtime corridor updates touch. */
export interface RealtimePatchable {
  kpi: { successRate: { value: number } };
  corridors: { id: string; volume24h: number }[];
}

/**
 * Fold a realtime corridor update into the dashboard data without mutating
 * it. The previous code wrote into the shared kpi object, so React could
 * skip the re-render and the cached data was changed in place.
 */
export function applyCorridorUpdate<T extends RealtimePatchable>(prev: T | null, update: CorridorUpdate): T | null {
  if (!prev) return prev;
  let next = prev;
  if (typeof update.success_rate === "number" && Number.isFinite(update.success_rate)) {
    next = {
      ...next,
      kpi: { ...next.kpi, successRate: { ...next.kpi.successRate, value: update.success_rate } },
    };
  }
  const vol = update.liquidity_volume_24h_usd;
  if (update.corridor_key && typeof vol === "number" && Number.isFinite(vol)) {
    if (next.corridors.some((c) => c.id === update.corridor_key)) {
      next = {
        ...next,
        corridors: next.corridors.map((c) => (c.id === update.corridor_key ? { ...c, volume24h: vol } : c)),
      };
    }
  }
  return next;
}
