"use client";

import {
  createContext,
  useContext,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { PayRaider, createClient, type PayRaiderConfig } from "@payraider/sdk";

/**
 * Serialisable snapshot of server-fetched data that can be passed from a
 * Next.js server component into `<PayRaiderProvider>` and hydrated on the
 * client without a second fetch (and without a hydration mismatch).
 */
export interface DehydratedState {
  /** Cache entries keyed by a stable query key (e.g. `corridor:USDC:NGN`). */
  entries: Record<string, unknown>;
}

/** Minimal shape of the cache used to hydrate server-fetched data. */
export interface PayRaiderHydrationCache {
  get<T = unknown>(key: string): T | undefined;
  set(key: string, value: unknown): void;
  has(key: string): boolean;
}

const PayRaiderContext = createContext<PayRaider | null>(null);
const PayRaiderHydrationContext =
  createContext<PayRaiderHydrationCache | null>(null);

export interface PayRaiderProviderProps {
  children: ReactNode;
  /** Use an already-constructed client — takes precedence over `network`/`config`. */
  client?: PayRaider;
  /** Convenience path: build a client for "mainnet" or "testnet". */
  network?: "mainnet" | "testnet";
  config?: Omit<PayRaiderConfig, "baseUrl">;
  /**
   * Server-fetched data to hydrate from. Must be JSON-serialisable so it can
   * cross the server/client boundary in a Next.js server component.
   */
  dehydratedState?: DehydratedState;
}

function createHydrationCache(
  dehydratedState?: DehydratedState,
): PayRaiderHydrationCache {
  const store = new Map<string, unknown>(
    dehydratedState ? Object.entries(dehydratedState.entries) : [],
  );
  return {
    get<T = unknown>(key: string): T | undefined {
      return store.get(key) as T | undefined;
    },
    set(key: string, value: unknown): void {
      store.set(key, value);
    },
    has(key: string): boolean {
      return store.has(key);
    },
  };
}

/**
 * Wrap your app (or the part of it that renders PayRaider data) in
 * this provider so `use*` hooks and components from this package can find a
 * client. Pass either a pre-built `client`, or `network` (+ optional
 * `config`) and one will be created for you.
 *
 * SSR-safe: this module is a client boundary (`"use client"`), the client is
 * created deterministically from props (never from `window`/`Date.now()`), and
 * server-fetched data can be passed via `dehydratedState` so the first client
 * render matches the server HTML.
 */
export function PayRaiderProvider({
  children,
  client,
  network = "mainnet",
  config,
  dehydratedState,
}: PayRaiderProviderProps) {
  const resolvedClient = useMemo(
    () => client ?? createClient(network, config),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- config is expected to be stable/memoized by the caller
    [client, network],
  );

  // Initialise the cache once from the server snapshot so the first client
  // render produces the same output as the server render.
  const [hydrationCache] = useState(() => createHydrationCache(dehydratedState));

  return (
    <PayRaiderContext.Provider value={resolvedClient}>
      <PayRaiderHydrationContext.Provider value={hydrationCache}>
        {children}
      </PayRaiderHydrationContext.Provider>
    </PayRaiderContext.Provider>
  );
}

export function usePayRaiderClient(): PayRaider {
  const client = useContext(PayRaiderContext);
  if (!client) {
    throw new Error(
      "usePayRaiderClient must be used within a <PayRaiderProvider>",
    );
  }
  return client;
}

/**
 * Access the hydration cache populated from `dehydratedState`. Returns `null`
 * when no provider is present so hooks can fall back to fetching.
 */
export function usePayRaiderHydration(): PayRaiderHydrationCache | null {
  return useContext(PayRaiderHydrationContext);
}
