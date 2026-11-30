"use client";

import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { getCorridors } from "@/lib/api/corridors";
import { ApiError } from "@/lib/api/api";
import { fetchAnchors } from "@/lib/api/anchor";
import { queryKeys } from "@/lib/react-query/keys";
import {
  getUnifiedSearch,
  groupUnifiedResults,
  MAX_RESULTS_PER_KIND,
  MIN_REMOTE_QUERY,
  rankCorridors,
  searchAnchors,
  type EntityResult,
} from "@/lib/global-search";

export function useDebouncedValue<T>(value: T, delayMs: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setDebounced(value), delayMs);
    return () => clearTimeout(t);
  }, [value, delayMs]);
  return debounced;
}

/** Anchors fetched for the local fallback search. */
const ANCHOR_SEARCH_LIMIT = 100;

/** A backend without `GET /search` answers 404/405; switch to the fallback. */
function isMissingEndpoint(error: unknown): boolean {
  return error instanceof ApiError && (error.status === 404 || error.status === 405);
}

/**
 * Live entity search for the command palette.
 *
 * Uses the unified `GET /search` endpoint (anchors, assets and corridors in
 * one ranked response). If the backend does not have it yet, falls back to
 * `GET /corridors?search=` plus a local filter over the anchors list.
 */
export function useGlobalSearch(query: string, enabled: boolean, debounceMs = 200) {
  const debounced = useDebouncedValue(query.trim(), debounceMs);
  const remoteEnabled = enabled && debounced.length >= MIN_REMOTE_QUERY;

  const unified = useQuery({
    queryKey: queryKeys.search(debounced),
    queryFn: () => getUnifiedSearch(debounced),
    enabled: remoteEnabled,
    staleTime: 30_000,
    retry: false,
  });
  const useFallback = remoteEnabled && isMissingEndpoint(unified.error);

  const filters = { search: debounced, limit: MAX_RESULTS_PER_KIND * 2 };
  const corridorsQuery = useQuery({
    queryKey: queryKeys.corridorList(filters),
    queryFn: () => getCorridors(filters),
    enabled: useFallback,
    staleTime: 60_000,
    retry: false,
  });
  const anchorsQuery = useQuery({
    queryKey: queryKeys.anchorList({ limit: ANCHOR_SEARCH_LIMIT }),
    queryFn: () => fetchAnchors({ limit: ANCHOR_SEARCH_LIMIT }),
    enabled: useFallback,
    staleTime: 60_000,
    retry: false,
  });

  const results = useMemo((): Record<"corridor" | "anchor" | "asset", EntityResult[]> => {
    const empty = { corridor: [], anchor: [], asset: [] };
    if (!remoteEnabled) return empty;
    if (useFallback) {
      return {
        corridor: corridorsQuery.data ? rankCorridors(corridorsQuery.data.data, debounced) : [],
        anchor: searchAnchors(anchorsQuery.data?.data ?? [], debounced),
        asset: [],
      };
    }
    // Guard against a malformed body so one bad response cannot crash the palette.
    return Array.isArray(unified.data?.results) ? groupUnifiedResults(unified.data.results) : empty;
  }, [remoteEnabled, useFallback, unified.data, corridorsQuery.data, anchorsQuery.data, debounced]);

  const fetching = useFallback ? corridorsQuery.isFetching || anchorsQuery.isFetching : unified.isFetching;
  const errored = useFallback ? corridorsQuery.isError : unified.isError;

  return {
    corridors: results.corridor,
    anchors: results.anchor,
    assets: results.asset,
    /** True while the debounced query is catching up or a request is in flight. */
    isSearching:
      enabled && query.trim().length >= MIN_REMOTE_QUERY && (query.trim() !== debounced || fetching),
    searchError: remoteEnabled && errored && !fetching,
  };
}
