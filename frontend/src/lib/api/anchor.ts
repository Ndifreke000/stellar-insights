import { isStellarAccountAddress } from "../address";
import { api } from "./api";
import { appendPageParams, type PageRequest, type PaginatedResponse } from "./pagination";
import { AnchorDetailData, AnchorMetrics } from "./types";


/**
 * Fetch detailed metrics for a single anchor (by G-address, M-address, or anchor ID).
 *
 * Errors propagate to the caller; there is deliberately no mock fallback
 * (#3000) — fabricated reliability numbers must never render.
 */
export async function getAnchorDetail(
  address: string,
): Promise<AnchorDetailData> {
  const trimmed = address?.trim() ?? "";
  if (isStellarAccountAddress(trimmed)) {
    return api.get<AnchorDetailData>(
      `/anchors/account/${encodeURIComponent(trimmed)}`,
    );
  }
  return api.get<AnchorDetailData>(`/anchors/${trimmed}`);
}

/** Paginated anchor list, as returned by `GET /api/anchors`. */
export type AnchorsResponse = PaginatedResponse<AnchorMetrics>;

export type ListAnchorsParams = PageRequest;

/**
 * Fetch one page of anchors from the backend API.
 */
export async function fetchAnchors(
  params?: ListAnchorsParams,
): Promise<AnchorsResponse> {
  const query = appendPageParams(new URLSearchParams(), params).toString();
  return api.get<AnchorsResponse>(`/anchors${query ? `?${query}` : ""}`, {
    cache: "no-store",
  });
}
