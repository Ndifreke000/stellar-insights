# @payraider/react

React hooks and components for [PayRaider](https://github.com/Ndifreke000/stellar-insights), built on top of [`@payraider/sdk`](../typescript).

## Install

Not on npm yet. Build `sdk/typescript` and `sdk/react` in this repository, then install both from their folders:

```bash
npm install /path/to/stellar-insights/sdk/typescript /path/to/stellar-insights/sdk/react
```

## Quickstart

```tsx
import { PayRaiderProvider, CorridorReliabilityCard } from "@payraider/react";

export function App() {
  return (
    <PayRaiderProvider network="mainnet">
      <CorridorReliabilityCard source="USDC" destination="BRL" />
    </PayRaiderProvider>
  );
}
```

`PayRaiderProvider` also accepts a pre-built client (useful if your
app already constructs one, e.g. with a custom `baseUrl` or auth token):

```tsx
import { PayRaider } from "@payraider/sdk";
import { PayRaiderProvider } from "@payraider/react";

const client = new PayRaider({ baseUrl: "https://your-backend.example.com" });

<PayRaiderProvider client={client}>...</PayRaiderProvider>;
```

## Hooks

```tsx
import { useCorridor, useCorridors } from "@payraider/react";

function CorridorList() {
  const { data, isLoading, error } = useCorridors();
  // ...
}

function CorridorDetail() {
  const { data, isLoading, error, refetch } = useCorridor("USDC", "BRL");
  // ...
}
```

Both hooks return `{ data, error, isLoading, refetch }` and must be called
under a `<PayRaiderProvider>`.

### `usePreflight` — check a corridor before paying

```tsx
import { usePreflight } from "@payraider/react";

function PayoutButton({ amount }: { amount: number }) {
  const { data, isLoading, isValidating, error, refetch } = usePreflight(
    { source_asset: "USDC", destination_asset: "NGN", amount_usd: amount },
    { staleTime: 30_000 }, // optional; this is the default
  );

  if (isLoading) return <button disabled>Checking corridor…</button>;
  if (error && !data) return <button onClick={refetch}>Retry check</button>;

  return (
    <button disabled={data?.decision === "hold"} title={data?.summary}>
      {data?.decision === "proceed" ? "Pay out" : `Pay out (${data?.decision})`}
      {isValidating && " ↻"}
    </button>
  );
}
```

- **Dedupe.** Every component asking for the same params (in any key order)
  shares one in-flight request and one cached result.
- **Stale-while-revalidate.** A cached result younger than `staleTime` is
  returned without a request. An older one is returned immediately while a
  fresh one loads in the background (`isValidating` is `true` meanwhile). If
  revalidation fails, the last good `data` is kept and `error` is set.
- **Conditional.** Pass `null` as params, or `{ enabled: false }`, to skip
  fetching until inputs are ready.
- **Reset.** `clearPreflightCache()` drops every cached result, for example
  on sign-out or between tests. `clearPreflightCache(client)` drops one
  client's results.

The cache lives in memory per client, so mainnet and testnet providers never
share results. It uses no browser- or Node-only APIs and works in React
Native.

## Server rendering

The hooks are SSR-safe: they never read `window`/`document` during render and
do not start fetching until after mount, so server and client render the same
initial markup (no hydration warnings). On the first client render they return
`isLoading: true` and fetch in an effect.

### Hydrating `useCorridor` from server-fetched data

Fetch on the server and pass the result to the hook as `initialData`. The hook
renders that data on the first pass and does not fetch until `refetch()` is
called (set `hydrate: false` to fetch anyway):

```tsx
// app/corridors/page.tsx (server component)
import { PayRaider } from "@payraider/sdk";
import { CorridorDetail } from "./CorridorDetail";

export default async function Page() {
  const client = new PayRaider({ baseUrl: process.env.PAYRAIDER_API_URL });
  const corridor = await client.corridors.get("USDC", "BRL");
  return <CorridorDetail initial={corridor} />;
}
```

```tsx
// app/corridors/CorridorDetail.tsx (client component)
"use client";

import { PayRaiderProvider, useCorridor } from "@payraider/react";

function Detail({ initial }) {
  const { data, error } = useCorridor("USDC", "BRL", { initialData: initial });
  if (error) return <p>Could not load corridor.</p>;
  return <p>{data?.success_rate}</p>;
}

export function CorridorDetail({ initial }) {
  return (
    <PayRaiderProvider network="mainnet">
      <Detail initial={initial} />
    </PayRaiderProvider>
  );
}
```

`PayRaiderProvider` also accepts a JSON-serialisable `dehydratedState`
(`{ entries: Record<string, unknown> }`) and stores it in a hydration cache,
but the published hooks do not read from it yet. Suspense mode, an RSC-safe
`@payraider/react/server` entry point and prefetch helpers are designed in
[`sdk/docs/REACT_SSR_SUSPENSE.md`](../docs/REACT_SSR_SUSPENSE.md) and are not
exported yet.

### Per-request cache warning

Never create a single `PayRaider` client (or provider) at module scope in a
server component: it would be shared by every request and could leak one
user's data into another's render. Construct the client inside the server
component (or a request-scoped helper).

## Components

- **`CorridorReliabilityCard`** — success rate, latency, and volume for a
  single corridor. Ships with minimal inline default styling (no CSS or
  Tailwind dependency) so it drops into any host app; pass `className` to
  restyle it with your own design system.

More components/hooks (trust scores, network health, liquidity pools) can
follow the same pattern — see `src/hooks/useCorridor.ts` for the shape to
copy.

## License

MIT
