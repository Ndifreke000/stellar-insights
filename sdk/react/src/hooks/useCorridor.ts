import { useEffect, useState, useCallback, useMemo } from "react";
import type { CorridorDetail } from "@payraider/sdk";
import { usePayRaiderClient } from "../PayRaiderProvider.js";

export interface UseCorridorOptions {
  /**
   * Server-fetched data to hydrate from. When provided, the hook uses this
   * value as its initial state so the server and client render identically
   * (no hydration mismatch) and no fetch is issued until `refetch()` is called.
   */
  initialData?: CorridorDetail | null;
  /**
   * Server-side error to hydrate from, if the server fetch failed.
   */
  initialError?: Error | null;
  /**
   * When true, the hook will not fetch on mount if `initialData` is provided.
   * Defaults to true.
   */
  hydrate?: boolean;
}

export interface UseCorridorResult {
  data: CorridorDetail | null;
  error: Error | null;
  isLoading: boolean;
  refetch: () => void;
}

const isServer = typeof window === "undefined";

/**
 * Fetches reliability/liquidity detail for a single payment corridor
 * (e.g. `useCorridor("USDC", "BRL")`).
 *
 * SSR-safe: no client-only side effects run during server rendering, and
 * passing `initialData` (from a server component / loader) hydrates the hook
 * so the first client render matches the server markup.
 */
export function useCorridor(
  source: string,
  destination: string,
  options: UseCorridorOptions = {},
): UseCorridorResult {
  const { initialData = null, initialError = null, hydrate = true } = options;
  const client = usePayRaiderClient();

  const hasInitial = initialData !== null || initialError !== null;

  const [data, setData] = useState<CorridorDetail | null>(initialData);
  const [error, setError] = useState<Error | null>(initialError);
  const [isLoading, setIsLoading] = useState(!hasInitial);
  const [refetchToken, setRefetchToken] = useState(0);

  // Keep hydrated state in sync if the caller supplies new server data.
  useEffect(() => {
    if (initialData !== null) {
      setData(initialData);
      setError(null);
      setIsLoading(false);
    } else if (initialError !== null) {
      setError(initialError);
      setIsLoading(false);
    }
  }, [initialData, initialError]);

  useEffect(() => {
    // Never fetch during SSR; the server render must be side-effect free.
    if (isServer) return;
    // Skip the initial fetch when hydrated from server data and not refetching.
    if (hydrate && hasInitial && refetchToken === 0) return;

    let cancelled = false;
    setIsLoading(true);
    setError(null);

    client.corridors
      .get(source, destination)
      .then((result) => {
        if (!cancelled) setData(result);
      })
      .catch((err) => {
        if (!cancelled) setError(err instanceof Error ? err : new Error(String(err)));
      })
      .finally(() => {
        if (!cancelled) setIsLoading(false);
      });

    return () => {
      cancelled = true;
    };
  }, [client, source, destination, refetchToken, hydrate, hasInitial]);

  const refetch = useCallback(() => setRefetchToken((t) => t + 1), []);

  return { data, error, isLoading, refetch };
}

// ---------------------------------------------------------------------------
// Suspense-compatible variant
// ---------------------------------------------------------------------------

interface SuspenseCacheEntry {
  status: "pending" | "resolved" | "rejected";
  promise: Promise<CorridorDetail>;
  value?: CorridorDetail;
  error?: Error;
}

const suspenseCache = new Map<string, SuspenseCacheEntry>();

function cacheKey(source: string, destination: string): string {
  return `${source}\u0000${destination}`;
}

function getOrCreateEntry(
  client: ReturnType<typeof usePayRaiderClient>,
  source: string,
  destination: string,
): SuspenseCacheEntry {
  const key = cacheKey(source, destination);
  const existing = suspenseCache.get(key);
  if (existing) return existing;

  const promise = client.corridors.get(source, destination).then(
    (value) => {
      const entry = suspenseCache.get(key);
      if (entry) {
        entry.status = "resolved";
        entry.value = value;
      }
      return value;
    },
    (err) => {
      const error = err instanceof Error ? err : new Error(String(err));
      const entry = suspenseCache.get(key);
      if (entry) {
        entry.status = "rejected";
        entry.error = error;
      }
      throw error;
    },
  );

  const entry: SuspenseCacheEntry = { status: "pending", promise };
  suspenseCache.set(key, entry);
  return entry;
}

/**
 * Clears the Suspense cache. Useful in tests and after mutations.
 */
export function clearCorridorSuspenseCache(): void {
  suspenseCache.clear();
}

export interface UseCorridorSuspenseResult {
  data: CorridorDetail;
  refetch: () => void;
}

/**
 * Suspense-compatible variant of `useCorridor`. Throws the in-flight promise
 * while loading so the nearest `<Suspense>` boundary renders its fallback,
 * and throws the error on rejection so an error boundary can catch it.
 *
 * Must be used inside a `<Suspense>` boundary. On the server, callers should
 * pass `initialData` (or pre-populate the cache) to avoid suspending during
 * SSR; if `initialData` is supplied it is returned immediately.
 */
export function useCorridorSuspense(
  source: string,
  destination: string,
  options: { initialData?: CorridorDetail } = {},
): UseCorridorSuspenseResult {
  const { initialData } = options;
  const client = usePayRaiderClient();
  const [, forceUpdate] = useState(0);

  const key = cacheKey(source, destination);

  // Seed the cache with server-fetched data so SSR and first client render match.
  if (initialData !== undefined && !suspenseCache.has(key)) {
    suspenseCache.set(key, {
      status: "resolved",
      promise: Promise.resolve(initialData),
      value: initialData,
    });
  }

  const entry = getOrCreateEntry(client, source, destination);

  if (entry.status === "pending") {
    throw entry.promise;
  }
  if (entry.status === "rejected") {
    throw entry.error ?? new Error("Failed to load corridor");
  }

  const refetch = useCallback(() => {
    suspenseCache.delete(key);
    forceUpdate((n) => n + 1);
  }, [key]);

  const data = useMemo(() => entry.value as CorridorDetail, [entry.value]);

  return { data, refetch };
}