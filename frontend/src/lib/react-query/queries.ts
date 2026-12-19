"use client";

/**
 * Server-state hooks — the ONLY way components should read API data.
 *
 * Every hook here shares the app-wide QueryClient, so two components asking for
 * the same resource share one request and one cache entry. Keys come from
 * `./keys`; realtime updates are applied through `useRealtimeCacheSync`.
 *
 * See docs/FRONTEND_STATE_MANAGEMENT.md.
 */
import { useCallback } from "react";
import {
  keepPreviousData,
  useInfiniteQuery,
  useQueries,
  useQuery,
  useQueryClient,
  type UseQueryResult,
} from "@tanstack/react-query";

import {
  getCorridorDetail,
  getCorridors,
  type CorridorDetailData,
  type CorridorFilters,
} from "@/lib/api/corridors";
import {
  fetchAnchors,
  getAnchorDetail,
  type ListAnchorsParams,
} from "@/lib/api/anchor";
import {
  getAnchorScore,
  getAnchorSettlementStages,
  type AnchorHealthScoreExplanation,
} from "@/lib/api/anchor-scorecards";
import {
  getCorridorAnomalies,
  getCorridorHealthScore,
  getCorridorTrends,
  getNetworkAnomalies,
  isNoCorridorData,
  type InsightWindow,
  type NetworkAnomalyOptions,
  type TrendWindow,
} from "@/lib/api/corridor-insights";
import {
  getStreamingTransactions,
  type TransactionFilters,
} from "@/lib/api/transactions";
import { getNextCursor } from "@/lib/api/pagination";
import { getProposals } from "@/lib/governance-api";
import type { ProposalStatus } from "@/types/governance";
import type { CorridorUpdate } from "@/hooks/useRealtimeCorridors";
import { syncRealtimeMessageToQueryCache } from "@/contexts/RealtimeContext";
import { queryKeys } from "./keys";

/** Metrics refresh server-side every few minutes; don't refetch more often. */
const METRICS_STALE_TIME = 60 * 1000;

// ── Corridors ────────────────────────────────────────────────────────────────

export function useCorridors(filters: CorridorFilters = {}) {
  return useQuery({
    queryKey: queryKeys.corridorList(filters),
    queryFn: () => getCorridors(filters),
    staleTime: METRICS_STALE_TIME,
    // Keep showing the previous result while a new filter combination loads.
    placeholderData: keepPreviousData,
  });
}

/**
 * Cursor-paginated infinite query for virtualised corridor tables (#2835).
 * Server-driven sorting and filtering reset the cursor chain cleanly.
 */
export function useInfiniteCorridors(
  filters: Omit<CorridorFilters, "cursor"> = {},
) {
  return useInfiniteQuery({
    queryKey: queryKeys.corridorInfiniteList(filters),
    queryFn: ({ pageParam }) =>
      getCorridors({
        ...filters,
        limit: filters.limit ?? 50,
        cursor: pageParam,
      }),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: getNextCursor,
    staleTime: METRICS_STALE_TIME,
    placeholderData: keepPreviousData,
  });
}

/**
 * Cursor-paginated infinite query for virtualised transaction tables (#2835).
 */
export function useInfiniteTransactions(
  filters: Omit<TransactionFilters, "cursor"> = {},
) {
  return useInfiniteQuery({
    queryKey: queryKeys.transactionStream(filters),
    queryFn: ({ pageParam }) =>
      getStreamingTransactions({
        ...filters,
        limit: filters.limit ?? 50,
        cursor: pageParam,
      }),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: getNextCursor,
    staleTime: 15 * 1000,
    placeholderData: keepPreviousData,
  });
}

export function useCorridorDetail(corridorId: string | undefined) {
  return useQuery({
    queryKey: queryKeys.corridorDetail(corridorId ?? ""),
    queryFn: () => getCorridorDetail(corridorId as string),
    enabled: !!corridorId,
    staleTime: METRICS_STALE_TIME,
  });
}

// Module-level so its identity is stable: React Query then only recomputes (and
// returns a new object) when an underlying query result actually changes.
function combineCorridorDetails(results: UseQueryResult<CorridorDetailData>[]) {
  return {
    data: results.map((r) => r.data),
    errors: results.map((r) => r.error),
    isPending: results.some((r) => r.isPending && !r.isError),
  };
}

/**
 * Fetch several corridor details in parallel, sharing cache with
 * `useCorridorDetail`. `data[i]` is `undefined` until (or if never) loaded.
 */
export function useCorridorDetails(corridorIds: string[]) {
  return useQueries({
    queries: corridorIds.map((id) => ({
      queryKey: queryKeys.corridorDetail(id),
      queryFn: () => getCorridorDetail(id),
      staleTime: METRICS_STALE_TIME,
    })),
    combine: combineCorridorDetails,
  });
}

// ── Corridor insights ───────────────────────────────────────────────────────

/** Daily trend series for several corridors in parallel (forecasting, #2999). */
export function useCorridorTrendsMany(keys: string[], window: TrendWindow) {
  return useQueries({
    queries: keys.map((key) => ({
      queryKey: queryKeys.corridorTrends(key, window, "day"),
      queryFn: () => getCorridorTrends(key, window, "day"),
      staleTime: METRICS_STALE_TIME,
      retry: (count: number, error: unknown) => !isNoCorridorData(error) && count < 1,
    })),
  });
}

/** Retry transient failures once, but never the "no data stored" 404. */
const retryUnlessNoData = (count: number, error: unknown) => !isNoCorridorData(error) && count < 1;

export function useCorridorHealthScore(key: string | undefined, window: InsightWindow) {
  return useQuery({
    queryKey: queryKeys.corridorHealthScore(key ?? "", window),
    queryFn: () => getCorridorHealthScore(key as string, window),
    enabled: !!key,
    staleTime: METRICS_STALE_TIME,
    retry: retryUnlessNoData,
  });
}

export function useCorridorAnomalies(key: string | undefined, lookback: InsightWindow) {
  return useQuery({
    queryKey: queryKeys.corridorAnomalies(key ?? "", lookback),
    queryFn: () => getCorridorAnomalies(key as string, lookback),
    enabled: !!key,
    staleTime: METRICS_STALE_TIME,
    retry: retryUnlessNoData,
  });
}

export function useNetworkAnomalies(opts: NetworkAnomalyOptions = {}) {
  return useQuery({
    queryKey: queryKeys.networkAnomalies({ ...opts }),
    queryFn: () => getNetworkAnomalies(opts),
    staleTime: METRICS_STALE_TIME,
    retry: retryUnlessNoData,
  });
}

// ── Anchors ──────────────────────────────────────────────────────────────────

export function useAnchors(params: ListAnchorsParams = {}) {
  return useQuery({
    queryKey: queryKeys.anchorList(params),
    queryFn: () => fetchAnchors(params),
    staleTime: METRICS_STALE_TIME,
    placeholderData: keepPreviousData,
  });
}

export function useAnchorDetail(address: string | undefined) {
  return useQuery({
    queryKey: queryKeys.anchorDetail(address ?? ""),
    queryFn: () => getAnchorDetail(address as string),
    enabled: !!address,
    staleTime: METRICS_STALE_TIME,
  });
}

/**
 * Health-score explanations for several anchors at once. Returns one entry per
 * id (in order) plus whether any is still loading; failures are per anchor so
 * one missing score never blanks the whole page.
 */
export function useAnchorScores(anchorIds: string[]) {
  return useQueries({
    queries: anchorIds.map((id) => ({
      queryKey: queryKeys.anchorScore(id),
      queryFn: () => getAnchorScore(id),
      staleTime: METRICS_STALE_TIME,
      retry: 1,
    })),
    combine: (results) => ({
      scores: results.map((r) => r.data) as (
        | AnchorHealthScoreExplanation
        | undefined
      )[],
      errors: results.map((r) => r.error),
      isLoading: results.some((r) => r.isPending && !r.isError),
    }),
  });
}

export function useAnchorSettlementStages(anchorId: string | undefined) {
  return useQuery({
    queryKey: queryKeys.anchorSettlementStages(anchorId ?? ""),
    queryFn: () => getAnchorSettlementStages(anchorId as string),
    enabled: !!anchorId,
    staleTime: METRICS_STALE_TIME,
    retry: 1,
  });
}

// ── Governance ───────────────────────────────────────────────────────────────

export function useProposals(status?: ProposalStatus) {
  return useQuery({
    queryKey: queryKeys.proposals(status),
    queryFn: () => getProposals(status),
    staleTime: 30 * 1000,
    placeholderData: keepPreviousData,
  });
}

// ── Realtime → cache synchronisation ─────────────────────────────────────────

/**
 * Callbacks that apply WebSocket events to the query cache, so every component
 * showing that resource updates together. Pass them to the realtime hooks:
 *
 *   const sync = useRealtimeCacheSync();
 *   useRealtimeCorridors({ onCorridorUpdate: sync.onCorridorUpdate });
 */
export function useRealtimeCacheSync() {
  const queryClient = useQueryClient();

  const onCorridorUpdate = useCallback(
    (update: CorridorUpdate) => {
      syncRealtimeMessageToQueryCache(queryClient, {
        type: "corridor_update",
        ...update,
      });
    },
    [queryClient],
  );

  const onAnchorUpdate = useCallback(
    (update: {
      anchor_id: string;
      name?: string;
      reliability_score?: number;
      status?: string;
    }) => {
      syncRealtimeMessageToQueryCache(queryClient, {
        type: "anchor_update",
        ...update,
      });
    },
    [queryClient],
  );

  return { onCorridorUpdate, onAnchorUpdate };
}
