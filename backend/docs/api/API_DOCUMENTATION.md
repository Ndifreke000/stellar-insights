# PayRaider API Documentation

## Overview

The API serves payment corridor, anchor and asset analytics for the Stellar network. Its main endpoint is the pre-payment check, `GET /api/v1/preflight`.

There is no public hosted instance. The examples use a backend running on your machine.

**Base URL:** `http://localhost:8080`
**OpenAPI spec:** [`docs/openapi.json`](../../../docs/openapi.json), which lists every endpoint with its parameters and response types. A running backend also serves Swagger UI at `/api/docs`.

The spec also describes some handlers that the server does not mount yet: SEP-31, contract events, `/api/verifications` and the `/api/snapshots` generate and health routes. They return 404 and are left out below. Sign-in, API key, billing and transaction routes are mounted only when SEP-10 (`SEP10_SERVER_PUBLIC_KEY`) and Redis are set up.

## Authentication

Read-only endpoints, including preflight, corridors and anchors, need no key. An API key gives you your own rate limit. Send it as a bearer token:

```bash
curl -H "Authorization: Bearer YOUR_API_KEY" \
  http://localhost:8080/api/anchors
```

The [integration guide](../../../docs/guides/INTEGRATION_GUIDE.md) shows how to create a key.

### OAuth 2.0

For third-party integrations, use OAuth 2.0:

```bash
# Get authorization code
POST /api/oauth/authorize

# Exchange for access token
POST /api/oauth/token
Content-Type: application/json

{
  "grant_type": "authorization_code",
  "code": "AUTH_CODE",
  "client_id": "YOUR_CLIENT_ID",
  "client_secret": "YOUR_CLIENT_SECRET"
}
```

## Core Endpoints

### Pre-payment check
- `GET /api/v1/preflight` - Decision for one payment (`proceed`, `caution`, `hold` or `unknown`)
- `POST /api/v1/preflight` - Same, with a JSON body
- `POST /api/v1/preflight/batch` - Check 1 to 100 payments

See the [decision model](../services/DECISION_MODEL.md).

### Anchors
- `GET /api/anchors` - List all anchors
- `GET /api/anchors/{id}` - Get anchor details
- `GET /api/anchors/account/{account}` - Get anchor by account
- `GET /api/analytics/muxed` - Get muxed account analytics

### Payment Corridors
- `GET /api/corridors` - List payment corridors
- `GET /api/corridors/{corridor_key}` - Get corridor details
- `GET /api/corridors/{corridor_key}/failures` - Failed payments among the last 1,000 network payments, with Stellar result codes
- `GET /api/corridors/{corridor_key}/health-score` - Get the health score

A corridor key is `CODE:ISSUER->CODE:ISSUER` (URL-encoded), with `XLM:native` for XLM. Latency fields are always 0 because settlement time is not measured.

### Snapshots
- `GET /api/v1/snapshots/{id}` - Get a snapshot
- `GET /api/v1/snapshots/{id}/verify` - Check a snapshot against the hash stored on Stellar
- `GET /api/v1/snapshots/chain/verify` - Check the whole hash chain

### Price Feed
- `GET /api/prices?asset=...` - Get the price of an asset
- `GET /api/prices/batch` - Get several prices
- `GET /api/prices/convert?asset=...&amount=...` - Convert an amount to USD

### Cost Calculator
- `POST /api/cost-calculator/estimate` - Estimate payment costs and compare routes

### Alerts
- `GET /api/alerts/rules` - List alert rules
- `POST /api/alerts/rules` - Create alert rule
- `PUT /api/alerts/rules/{id}` - Update alert rule
- `DELETE /api/alerts/rules/{id}` - Delete alert rule
- `GET /api/alerts/history` - Get alert history

### Webhooks
- `POST /api/v1/webhooks` - Register webhook
- `GET /api/v1/webhooks` - List webhooks
- `DELETE /api/v1/webhooks/{id}` - Delete webhook
- `POST /api/v1/webhooks/{id}/test` - Test webhook

## Examples

### Check a payment

```bash
curl "http://localhost:8080/api/v1/preflight?source_asset=XLM&destination_asset=USDC&amount_usd=100"
```

The [decision model](../services/DECISION_MODEL.md#example-full-response) shows a full response.

### Estimate payment costs

```bash
curl -X POST "http://localhost:8080/api/cost-calculator/estimate" \
  -H "Content-Type: application/json" \
  -d '{"source_currency": "USDC", "destination_currency": "NGN", "source_amount": 1000}'
```

The response has `best_route`, every route in `routes` with its cost breakdown, and the network `fee_model`.

## Error Handling

Most errors have this shape. `details` and `request_id` are optional:

```json
{
  "error": {
    "code": "INVALID_AMOUNT",
    "message": "amount_usd must be a positive number"
  }
}
```

Use the HTTP status to tell the kind of error: 400 invalid input, 401 not signed in, 403 not allowed, 404 not found, 429 too many requests, 500 server error, 503 a service the API needs is unavailable. The code gives the exact reason.

## Rate Limiting

The API implements a three-tier rate limiting system based on client authentication status and subscription level.

### Rate Limit Tiers

| Tier | Limit | Default Requests/Minute |
|------|-------|-------------------------|
| Anonymous | Per IP address (IPv6 masked to /48) | 60 |
| Authenticated | Per API key or user account | 200 |
| Premium | Paid subscription tier | 1,000 |

**How to upgrade your tier:**

1. **Authenticated tier:** Create an account and generate an API key
   - Include key in `Authorization: Bearer YOUR_API_KEY` header
   - Keys follow format `si_live_*` (production) or `si_test_*` (testing)

2. **Premium tier:** pay for the Pro plan in USDC through `POST /api/billing/invoices` (only when the operator set `PAYRAIDER_TREASURY_ACCOUNT`)

### Per-Endpoint Rate Limits

Some endpoints have stricter limits due to computational cost:

| Endpoint | Authenticated | Premium |
|----------|---------------|---------|
| `/api/analytics` | 40/min | 100/min |
| `/api/rpc` | 200/min | 500/min |

### Export Cost Budget

`GET /api/v1/export/corridors` and `GET /api/v1/export/anchors` are charged against
a daily cost budget per client, on top of the request limits above. Every request
is charged, including `HEAD`, so do not probe the URL before downloading. A refused
request is not charged.

Pass `format=csv`, `format=json` or `format=excel` (`xlsx` also works). Responses
that reach the budget check include:

| Header | Meaning |
|--------|---------|
| `X-Cost-Estimate` | Units this export costs |
| `X-Remaining-Budget` | Units left after this request |
| `X-Total-Budget` | Full daily budget for your tier |
| `X-Tier` | Your tier |
| `X-Budget-Refresh-At` | Unix time when the budget refreshes |

If the budget is too low, the API returns `429` with code `INSUFFICIENT_BUDGET` and
a `Retry-After` header. The web export dialog shows the cost, the budget left and
this error.

### Response Headers

Every API response includes rate limit information in headers:

```
RateLimit-Limit: 200                          # Your current limit
RateLimit-Remaining: 195                      # Requests remaining in current window
RateLimit-Reset: 1234567890                   # Unix timestamp when limit resets
X-RateLimit-Policy: 200 requests per 60 seconds
X-RateLimit-Client: api-key-abc123            # Your client ID (authenticated requests)
```

When you exceed your rate limit, the response includes:

```
HTTP/1.1 429 Too Many Requests
Retry-After: 45                                # Seconds to wait before retrying
RateLimit-Limit: 200
RateLimit-Remaining: 0
RateLimit-Reset: 1234567890
X-RateLimit-Policy: 200 requests per 60 seconds

{
  "error": "Rate limit exceeded",
  "limit": 200,
  "reset_after": 45
}
```

### Handling Rate Limits

**Recommended client implementation:**

```javascript
// Example: JavaScript client with retry logic
async function fetchWithRateLimit(url, options = {}) {
  const response = await fetch(url, options);
  
  // Check rate limit headers
  const limit = response.headers.get('RateLimit-Limit');
  const remaining = response.headers.get('RateLimit-Remaining');
  const reset = response.headers.get('RateLimit-Reset');
  
  if (response.status === 429) {
    const retryAfter = response.headers.get('Retry-After');
    const delaySeconds = parseInt(retryAfter || '60');
    
    console.warn(`Rate limited. Waiting ${delaySeconds}s before retry`);
    await new Promise(resolve => setTimeout(resolve, delaySeconds * 1000));
    
    // Retry the request
    return fetchWithRateLimit(url, options);
  }
  
  // Log remaining requests
  if (remaining) {
    console.log(`Requests remaining: ${remaining}/${limit}`);
  }
  
  return response.json();
}
```

```python
# Example: Python client with backoff
import requests
import time

def fetch_with_rate_limit(url, headers=None):
    response = requests.get(url, headers=headers)
    
    # Check rate limit headers
    limit = response.headers.get('RateLimit-Limit')
    remaining = response.headers.get('RateLimit-Remaining')
    
    if response.status_code == 429:
        retry_after = int(response.headers.get('Retry-After', 60))
        print(f"Rate limited. Waiting {retry_after}s before retry...")
        time.sleep(retry_after)
        return fetch_with_rate_limit(url, headers)
    
    # Log remaining requests
    if remaining:
        print(f"Requests remaining: {remaining}/{limit}")
    
    return response.json()
```

### Best Practices

1. **Monitor your usage:** Check `RateLimit-Remaining` header to avoid hitting the limit
2. **Implement backoff:** Use `Retry-After` header value when implementing retries
3. **Batch requests:** Group multiple queries into single requests when possible
4. **Cache results:** Store responses with appropriate TTLs to reduce API calls

## Pagination

List endpoints support pagination:

```bash
GET /api/anchors?limit=50&cursor=NEXT_CURSOR
```

**Response:**
```json
{
  "data": [],
  "pagination": {
    "limit": 50,
    "total": 312,
    "has_next": true,
    "has_prev": false,
    "next_cursor": "djE6bzo1MA",
    "prev_cursor": null
  }
}
```

Pass `next_cursor` as `cursor` to get the next page. `offset` still works but is deprecated.

## WebSocket API

Real-time updates via WebSocket:

```javascript
const ws = new WebSocket('ws://localhost:8080/ws');

ws.onopen = () => {
  ws.send(JSON.stringify({
    type: 'subscribe',
    channels: ['corridor:USDC:ISSUER->XLM:native']
  }));
};

ws.onmessage = (event) => {
  const data = JSON.parse(event.data);
  console.log('Update:', data);
};
```

## SDKs

TypeScript, React and Python clients are in [`sdk/`](../../../sdk/docs/README.md). They are not on npm or PyPI yet. Set the base URL to your own backend.

## Support

Open an issue on [GitHub](https://github.com/Ndifreke000/stellar-insights/issues).

## Changelog

See [CHANGELOG.md](../../../CHANGELOG.md) for API version history and breaking changes.
