# Stellar Insights TypeScript SDK

TypeScript client for the Stellar Insights API and realtime feed.

## Install

```bash
npm install @stellar-insights/sdk
```

## Usage

```ts
import { StellarInsightsClient } from '@stellar-insights/sdk';

const client = new StellarInsightsClient({ baseUrl: 'http://localhost:8080' });
const preflight = await client.preflight({
  sourceAsset: 'USDC',
  destinationAsset: 'NGN',
  amountUsd: 2500,
});
```

## Realtime WebSocket client

The SDK ships a typed, resumable WebSocket client. Channels are typed via the
`ChannelMap` interface, so subscribers receive typed payloads for each channel.

```ts
import { WebSocketManager } from '@stellar-insights/sdk';

const ws = new WebSocketManager({
  url: 'ws://localhost:8080/ws',
  // Optional: resume from a known sequence number.
  sinceSeq: 0,
});

// Typed subscription: `msg` is typed for the "corridors" channel.
const unsubscribe = ws.subscribe('corridors', (msg) => {
  console.log(msg.seq, msg.payload);
});

await ws.connect();
// ...
unsubscribe();
ws.close();
```

### Reconnection and resume

On an unexpected disconnect the client reconnects automatically using
exponential backoff with jitter. When reconnecting it sends the last observed
`seq` as `since_seq`, so the server can replay any missed messages. The client
tracks the highest `seq` seen across all channels.

- `reconnect: false` disables automatic reconnection.
- `maxRetries` caps the number of reconnect attempts (default `Infinity`).
- `baseDelayMs` / `maxDelayMs` tune the backoff window.

The resume sequence is tracked as follows:

1. Every incoming message carries a monotonically increasing `seq`.
2. The client records the highest `seq` observed across all channels.
3. On reconnect the client sends `{ "type": "resume", "since_seq": <lastSeq> }`
   so the server replays everything after that sequence from its replay buffer.
4. Replayed messages are delivered to subscribers in order, and the tracked
   sequence advances as they arrive, so a second disconnect resumes from the
   newest message rather than replaying duplicates.

If no message has been observed yet, the client resumes from the `sinceSeq`
option (default `0`). Backoff delays are exponential (`baseDelayMs * 2^attempt`)
capped at `maxDelayMs`, with random jitter applied to avoid reconnect storms.
=======

### Node and browser support

The client uses the global `WebSocket` implementation available in browsers and
in Node 22+. For older Node versions, pass a compatible constructor via the
`WebSocketImpl` option:

```ts
import WebSocket from 'ws';

const ws = new WebSocketManager({
  url: 'ws://localhost:8080/ws',
  WebSocketImpl: WebSocket as unknown as typeof globalThis.WebSocket,
});
```

## Package contents

The published package contains runtime code only. Internal tooling and
scaffolding modules (for example `npm_publishing_setup.ts`,
`sdk_unit_tests.ts` and `react_native_compatibility.ts`) are not part of the
public API and are not exported from the package entry point. They live outside
`src` and are excluded from the build output.

You can verify what will be published with:

```bash
npm pack --dry-run
```

## Types

- `src/types/generated.ts` is generated from `docs/openapi.json`. Do not edit it; run `npm run generate:types`.
- `src/types/index.ts` holds every other public type and re-exports the generated ones. Add new types here, not in a new file.

`src/public_api.test.ts` checks the list of public exports. If you change it on purpose, run `npx vitest run src/public_api.test.ts -u`.

## Development

```bash
npm install
npm test
```
