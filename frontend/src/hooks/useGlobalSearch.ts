"use client";

import { useEffect, useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { getCorridors } from "@/lib/api/corridors";
import { useAnchors } from "@/lib/react-query/queries";
import { queryKeys } from "@/lib/react-query/keys";
import {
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

/** Anchors are fetched once (cached) and searched locally. */
const ANCHOR_SEARCH_LIMIT = 100;

/**
 * Live entity search for the command palette. Corridors are searched on the
 * backend (`GET /corridors?search=`); anchors are filtered locally. Nothing
 * is fetched until `enabled` (the palette is open).
 */
export function useGlobalSearch(query: string, enabled: boolean, debounceMs = 200) {
  const debounced = useDebouncedValue(query.trim(), debounceMs);
  const remoteEnabled = enabled && debounced.length >= MIN_REMOTE_QUERY;

  const filters = { search: debounced, limit: MAX_RESULTS_PER_KIND * 2 };
  const corridorsQuery = useQuery({
    queryKey: queryKeys.corridorList(filters),
    queryFn: () => getCorridors(filters),
    enabled: remoteEnabled,
    staleTime: 60_000,
    retry: false,
  });

  // useAnchors has no `enabled` flag; the list is small and shared with the
  // anchors pages through the cache, so it is fine to load it with the palette.
  const anchorsQuery = useAnchors({ limit: ANCHOR_SEARCH_LIMIT });

  const corridors: EntityResult[] = useMemo(
    () => (remoteEnabled && corridorsQuery.data ? rankCorridors(corridorsQuery.data.data, debounced) : []),
    [remoteEnabled, corridorsQuery.data, debounced],
  );

  const anchors: EntityResult[] = useMemo(
    () => (enabled ? searchAnchors(anchorsQuery.data?.data ?? [], debounced) : []),
    [enabled, anchorsQuery.data, debounced],
  );

  return {
    corridors,
    anchors,
    /** True while the debounced query is still catching up or a request is in flight. */
    isSearching:
      enabled &&
      query.trim().length >= MIN_REMOTE_QUERY &&
      (query.trim() !== debounced || corridorsQuery.isFetching),
    corridorError: remoteEnabled && corridorsQuery.isError,
  };
}
