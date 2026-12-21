# React SDK: Suspense-ready hooks with SSR hydration

> Design doc for issue **#2844** (implemented under **#3088**). Status: **implemented**.

## Problem

`@payraider/react` hooks fetch data only in the browser. Next.js (App Router) integrators who want to render corridor data on the server, stream it with `<Suspense>`, or avoid a loading spinner on first paint have no supported way to do that today.

## Current state

| File | Behaviour |
| --- | --- |
| [`sdk/react/src/PayRaiderProvider.tsx`](../sdk/react/src/PayRaiderProvider.tsx) | Client context (`"use client"`) that holds one `PayRaider` client and one `QueryCache`. Accepts an optional `initialState` (from `dehydrate`) so the first client render already has server-fetched data. |
| [`sdk/react/src/hooks/useCorridor.ts`](../sdk/react/src/hooks/useCorridor.ts), [`useCorridors.ts`](../sdk/react/src/hooks/useCorridors.ts) | Built on the shared `QueryCache` via `useSyncExternalStore`, with request dedupe and a server snapshot that reads hydrated data. `isLoading` is `false` when hydrated data is present. |
| [`sdk/react/src/hooks/usePreflight.ts`](../sdk/react/src/hooks/usePreflight.ts) | Uses the same generic cache. `clearPreflightCache` and `preflightKey` remain exported for backward compatibility. |
| [`sdk/react/src/hooks/useSuspense*.ts`](../sdk/react/src/hooks/) | `useSuspenseCorridor`, `useSuspenseCorridors`, `useSuspensePreflight`: throw the in-flight promise while there is no data, return `data: T` (never `null`), and throw errors to the nearest error boundary. |
| [`sdk/react/src/server.ts`](../sdk/react/src/server.ts) | RSC-safe entry point (`@payraider/react/server`): `createServerCache`, `prefetchCorridor`, `prefetchCorridors`, `prefetchPreflight`, `prefetchQuery`, `dehydrate`. No React client APIs. |
| [`sdk/typescript/src/websocket-manager.ts`](../sdk/typescript/src/websocket-manager.ts) | Ref-counted WebSocket connections keyed by `rpcUrl + network`, used by `useCorridorSubscription` / `useRealtime`. |

The cache is generic and serialisable, and every hook is built on top of it.

## Design

### 1. Generic query cache (`sdk/react/src/cache/`)

Pull the cache out of `usePreflight.ts` into a reusable `QueryCache`:

```ts
interface QueryState<T> { data: T | null; error: Error | null; updatedAt: number; isValidating: boolean }

class QueryCache {
  get<T>(key: QueryKey): QueryState<T>;
  fetch<T>(key: QueryKey, fn: () => Promise<T>): Promise<T>; // dedupes in-flight requests
  set<T>(key: QueryKey, data: T, updatedAt?: number): void;  // used by hydration and realtime
  subscribe(key: QueryKey, cb: () => void): () => void;
  dehydrate(): DehydratedState;                              // JSON-safe snapshot
  hydrate(state: DehydratedState): void;                     // never overwrites newer data
}
```

- Keys look like `["corridor", source, destination]`, `["corridors", params]` and `["preflight", params]`, serialised with the existing `preflightKey` stable-stringify logic.
- Each `PayRaiderProvider` owns one cache, so two providers (mainnet and testnet) never share entries. This matches how the preflight cache is scoped today.
- `MAX_ENTRIES` eviction and the 30 s default `staleTime` carry over unchanged.
- `clearPreflightCache` and `preflightKey` stay exported for backward compatibility.

### 2. Server data helpers (RSC-safe entry point)

Add a separate entry point, `@payraider/react/server`, with no React client APIs in it, so React Server Components can import it:

```ts
// app/corridors/[pair]/page.tsx (Server Component)
import { createClient } from "@payraider/sdk";
import { createServerCache, prefetchCorridor, dehydrate } from "@payraider/react/server";
import { PayRaiderHydrate } from "@payraider/react";

export default async function Page({ params }) {
  const client = createClient("mainnet");
  const cache = createServerCache();               // one per request; never module-global
  await prefetchCorridor(cache, client, "USDC", params.pair);
  return (
    <PayRaiderHydrate state={dehydrate(cache)}>
      <CorridorPanel source="USDC" destination={params.pair} />
    </PayRaiderHydrate>
  );
}
```

Helpers: `prefetchCorridor`, `prefetchCorridors`, `prefetchPreflight`, plus a generic `prefetchQuery(cache, key, fn)`.

Rules:
- A cache must be created **per request**. A module-level cache on the server would leak one user's data into another user's response.
- `dehydrate` only includes successful entries. Errors are not serialised, so the client retries.
- The build adds `src/server.ts` to the `tsup` entries and a `"./server"` entry under `exports` in `package.json`.

### 3. Hydration and Suspense

- `PayRaiderProvider.tsx` and the hooks carry a `"use client"` banner (tsup `banner` option plus a directive at the top of each file).
- `<PayRaiderHydrate state>` calls `cache.hydrate(state)` **during render** (not in an effect), so the first client render already has the data and **no client refetch happens** while the data is fresh. `PayRaiderProvider` also accepts `initialState` for the same purpose.
- Hooks pass a real `getServerSnapshot` to `useSyncExternalStore` that reads the hydrated cache, so server and client markup match.
- Suspense variants: `useSuspenseCorridor`, `useSuspenseCorridors`, `useSuspensePreflight`. While there is no data they throw the in-flight promise from `cache.fetch` and they return `data: T` (never `null`). Errors are thrown to the nearest error boundary.
- The existing non-suspense hooks keep their return shape (`data | null`, `isLoading`, `refetch`). `useCorridor` and `useCorridors` use the shared cache internally, which also gives them request dedupe.
- An alternative considered was a single `{ suspense: true }` option. It was rejected because the return type would have to change depending on a runtime flag.

#### Suspense mode usage

```tsx
// Client Component
"use client";
import { Suspense } from "react";
import { useSuspenseCorridor } from "@payraider/react";

function CorridorPanel({ source, destination }: { source: string; destination: string }) {
  const { data } = useSuspenseCorridor(source, destination); // data is never null
  return <span>{data.rate}</span>;
}

export function Panel(props: { source: string; destination: string }) {
  return (
    <Suspense fallback={<span>Loading…</span>}>
      <CorridorPanel {...props} />
    </Suspense>
  );
}
```

When the page was rendered on the server with `prefetchCorridor` + `dehydrate`, the suspense hook resolves synchronously from the hydrated cache on the client and the fallback is never shown.

### 4. Realtime via the shared client

- `useCorridorSubscription(source, destination)` (and a lower-level `useRealtime(topic, handler)`) acquires a connection through `acquireConnection` / `releaseConnection` in `websocket-manager.ts`, so every component on a page shares one socket.
- Incoming events call `cache.set(key, data)`. Every hook reading that key re-renders, and no extra HTTP request is made.
- Subscriptions are opened only in effects, never on the server.

## Docs

- A "Server rendering & Suspense" section in [`sdk/react/README.md`](../sdk/react/README.md) covers the Next.js App Router example above, a Pages Router (`getServerSideProps` + `dehydrate`) variant, the suspense hooks, and the per-request-cache warning.
- A minimal Next.js App Router fixture lives under `sdk/react/test/fixtures/next-app` and is exercised by the SSR tests below.

## Tasks

- [x] Extract `QueryCache` from `usePreflight.ts`; port `usePreflight` to it with no behaviour change (existing tests pass unchanged)
- [x] Port `useCorridor` / `useCorridors` to the cache
- [x] `@payraider/react/server` entry: `createServerCache`, `prefetch*`, `dehydrate`
- [x] `<PayRaiderHydrate>` + `getServerSnapshot` + `"use client"` banner
- [x] `useSuspense*` hooks
- [x] Realtime hook on top of `websocket-manager.ts`
- [x] README + Next.js example
- [x] Tests (below)

## Test plan

Vitest with `react-dom/server` (already a dev dependency through `react-dom`), plus a Next.js App Router fixture app:

1. **SSR with prefetched data, no client refetch.** This is the acceptance test. Prefetch with a mocked client, then `renderToString` inside `<PayRaiderHydrate>` and assert that the markup contains the corridor data. Next, `hydrateRoot` on the same markup with a fresh mocked client and assert that `client.corridors.get` was called **0 times** and that there are no hydration-mismatch warnings.
2. Stale hydrated data (older than `staleTime`) renders immediately, then revalidates exactly once.
3. A suspense hook throws a promise, resolves, and renders. An API error reaches the error boundary.
4. Two components with the same key cause one request.
5. Two simultaneous server caches don't share data (request isolation).
6. A realtime event updates every subscriber without an HTTP call, and unmounting releases the socket.
7. **Next.js fixture app.** `sdk/react/test/fixtures/next-app` renders a corridor page as a Server Component (prefetch + `dehydrate` + `<PayRaiderHydrate>`) with a Suspense boundary around a client component using `useSuspenseCorridor`. The test asserts the server HTML contains the corridor data, that hydrating the same markup produces **no hydration warnings** (console `error`/`warn` spy is empty), and that the fallback is not rendered on the client.

## Acceptance criteria

- SSR and Suspense supported, as tested above
- No hydration warnings in the Next.js fixture app
- No breaking change to existing hook return types
- CI green (`npm run lint`, `npm test` in `sdk/react`)
- No new TODOs without a linked issue
