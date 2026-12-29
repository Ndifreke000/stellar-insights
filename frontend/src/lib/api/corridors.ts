import { api } from "./api";
import type { PaginatedResponse } from "./pagination";
import {LatencyDataPoint, LiquidityDataPoint, SlippageDataPoint, SuccessRateDataPoint, VolumeDataPoint } from "./types";


export interface CorridorMetrics {
  id: string;
  source_asset: string;
  destination_asset: string;
  success_rate: number;
  total_attempts: number;
  successful_payments: number;
  failed_payments: number;
  /** 0 when not measured, which is always the case for the current backend. */
  average_latency_ms: number;
  median_latency_ms: number;
  p95_latency_ms: number;
  p99_latency_ms: number;
  liquidity_depth_usd: number;
  liquidity_volume_24h_usd: number;
  liquidity_trend: "increasing" | "stable" | "decreasing";
  /** Absent: the backend does not measure corridor slippage. */
  average_slippage_bps?: number;
  health_score: number;
  last_updated: string;
}

// Kept for existing imports; the canonical type lives in ./pagination.
export type { PaginatedResponse } from "./pagination";

export interface CorridorDetailData {
  corridor: CorridorMetrics;
  historical_success_rate: SuccessRateDataPoint[];
  latency_distribution: LatencyDataPoint[];
  liquidity_trends: LiquidityDataPoint[];
  historical_volume?: VolumeDataPoint[];
  historical_slippage?: SlippageDataPoint[];
  related_corridors?: CorridorMetrics[];
}

/**
 * Fetch corridor metrics by ID
 */
export async function getCorridorDetail(
  corridorId: string,
): Promise<CorridorDetailData> {
  return api.get<CorridorDetailData>(`/corridors/${corridorId}`);
}

export interface CorridorFailedPayment {
  id: string;
  transaction_hash: string;
  timestamp: string;
  source_account: string;
  destination_account: string;
  amount: number;
  /** Asset code `amount` is denominated in. */
  amount_asset?: string;
  result_code: string;
  category: string;
  error_message: string;
}

export interface PaginatedCorridorFailures {
  corridor_key: string;
  items: CorridorFailedPayment[];
  total: number;
  page: number;
  page_size: number;
  total_pages: number;
}

/**
 * Fetch recent failures with result codes for a corridor
 */
export async function getCorridorFailures(
  corridorKey: string,
  page = 1,
  limit = 10,
): Promise<PaginatedCorridorFailures> {
  // Errors propagate: an unreachable API must not read as "no failures".
  return api.get<PaginatedCorridorFailures>(
    `/corridors/${encodeURIComponent(corridorKey)}/failures?page=${page}&limit=${limit}`,
  );
}

export interface CorridorFilters {
  success_rate_min?: number;
  success_rate_max?: number;
  volume_min?: number;
  volume_max?: number;
  asset_code?: string;
  source_asset?: string;
  destination_asset?: string;
  status?: string;
  search?: string;
  time_period?: "7d" | "30d" | "90d" | "";
  limit?: number;
  /** Opaque cursor from `pagination.next_cursor`. */
  cursor?: string;
  sort_by?: "success_rate" | "health_score" | "liquidity";
  sort_order?: "asc" | "desc";
}

/**
 * Fetch one page of corridors (for listing and navigation).
 */
export async function getCorridors(
  filters: CorridorFilters = {},
): Promise<PaginatedResponse<CorridorMetrics>> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(filters)) {
    if (value !== undefined && value !== "") params.append(key, String(value));
  }
  const query = params.toString();
  return api.get<PaginatedResponse<CorridorMetrics>>(
    query ? `/corridors?${query}` : "/corridors",
  );
}
