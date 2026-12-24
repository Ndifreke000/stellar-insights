# Distributed Tracing Context Propagation — Verification Guide

## Overview

The Stellar Insights backend implements W3C TraceContext propagation for distributed tracing across service boundaries using OpenTelemetry and the `tracing` crate.

## Architecture

### Trace Context Flow

1. **Inbound**: `trace_propagation_middleware` extracts W3C `traceparent` and `tracestate` headers from incoming HTTP requests
2. **Processing**: `TraceIdLayer` stamps `trace_id` and `span_id` onto every span, so all log events carry trace IDs
3. **Outbound**: `send_traced()` opens a client span (`outbound_request`, with `otel.kind=client` and a `peer.service` field) and sends the request with a W3C `traceparent` (and `tracestate`) header taken from that span. The span is the parent of the downstream service's work.

Outbound calls that use `send_traced()`:

| Call | `peer.service` | Source |
|------|----------------|--------|
| Horizon REST requests (ledgers, payments, pools, pagination) | `horizon` | `backend/src/rpc/horizon/` |
| Soroban JSON-RPC requests (`getHealth`, `getLedgers`) | `soroban` | `backend/src/rpc/soroban/client.rs` |
| Webhook deliveries | `webhook` | `backend/src/services/webhook_dispatcher.rs`, `backend/src/webhooks/queue.rs`, `backend/src/webhooks/channel.rs` |

`inject_trace_context()` remains available for requests that build their own send step.

### Configuration

| Variable | Default | Description |
|----------|---------|-------------|
| `OTEL_ENABLED` | `true` | Enable/disable OpenTelemetry |
| `OTEL_EXPORTER_OTLP_ENDPOINT` | `http://localhost:4318/v1/traces` | OTLP endpoint |
| `LOG_FORMAT` | `json` | Log format |
| `LOG_DIR` | (none) | Rotating log directory |

## Verifying with Jaeger

### 1. Start Jaeger
```bash
docker run -d --name jaeger -p 16686:16686 -p 4318:4318 jaegertracing/all-in-one:latest
```

### 2. Start Backend
```bash
OTEL_ENABLED=true OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318/v1/traces cargo run
```

### 3. Verify
- Open http://localhost:16686
- Select `payraider-backend` service
- Each request creates a trace with unique `trace_id`
- Downstream calls share the same `trace_id`
- Span durations are recorded

## Tests

Unit test `send_traced_sends_traceparent_on_outbound_request` in `backend/src/observability/tracing.rs` sends a request to a `wiremock` server inside an OpenTelemetry-enabled subscriber and asserts the recorded request carries a well-formed `traceparent` with a non-zero trace ID. No real service is contacted.

Comprehensive propagation tests in `backend/tests/observability/tracing_propagation_tests.rs` cover:
- Inbound traceparent extraction
- Malformed header handling
- Outbound trace context injection
- End-to-end multi-hop propagation
- Tracestate propagation
- Multi-hop trace ID consistency
