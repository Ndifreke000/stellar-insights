/**
 * Display helpers for corridor metrics the backend may not measure.
 *
 * Horizon's payments stream carries no submission time, so the API reports
 * latency as 0 and leaves slippage out. Those must read as "not measured",
 * never as an excellent zero.
 */

export const NOT_MEASURED = "Not measured";

export function isMeasured(value: number | null | undefined): value is number {
  return typeof value === "number" && Number.isFinite(value) && value > 0;
}

export function formatLatency(ms: number | null | undefined, fallback = NOT_MEASURED): string {
  return isMeasured(ms) ? `${ms.toFixed(0)}ms` : fallback;
}

export function formatSlippage(bps: number | null | undefined, fallback = NOT_MEASURED): string {
  return isMeasured(bps) ? `${bps.toFixed(2)} bps` : fallback;
}
