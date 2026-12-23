use anyhow::Result;
use axum::{body::Body, extract::Request, middleware::Next, response::Response};
use opentelemetry::global;
use opentelemetry::trace::TracerProvider;
use opentelemetry::KeyValue;
use opentelemetry_otlp::WithExportConfig;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::resource::Resource;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_opentelemetry::OpenTelemetrySpanExt;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, Layer};

const MAX_LOG_FILES: usize = 30;

// opentelemetry 0.32 removed `global::shutdown_tracer_provider()`; shutdown is now an
// instance method on the provider, so we stash it here for `shutdown_tracing()` to use.
static OTEL_PROVIDER: std::sync::OnceLock<opentelemetry_sdk::trace::SdkTracerProvider> =
    std::sync::OnceLock::new();

fn init_otel_tracer(service_name: &str) -> Result<opentelemetry_sdk::trace::Tracer> {
    // HTTP/protobuf OTLP on 4318; avoids pulling `tonic` into the crate graph.
    let endpoint = std::env::var("OTEL_EXPORTER_OTLP_ENDPOINT")
        .unwrap_or_else(|_| "http://localhost:4318/v1/traces".to_string());

    let resource = Resource::builder()
        .with_attribute(KeyValue::new("service.name", service_name.to_string()))
        .build();

    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_endpoint(endpoint)
        .build()?;

    let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder()
        .with_batch_exporter(exporter)
        .with_resource(resource)
        .build();

    global::set_tracer_provider(provider.clone());
    let _ = OTEL_PROVIDER.set(provider.clone());
    Ok(provider.tracer("payraider-backend"))
}

/// Initialize tracing. When `LOG_DIR` is set, logs are also written to a rotating file
/// (daily rotation, up to 30 files retained). The returned guard must be held for the
/// process lifetime so that file logs are flushed; drop it only at shutdown.
pub fn init_tracing(service_name: &str) -> Result<Option<WorkerGuard>> {
    // Register W3C TraceContext as the global propagator so that
    // `traceparent` / `tracestate` headers are used for context propagation.
    global::set_text_map_propagator(TraceContextPropagator::new());

    // Note: no separate `tracing_log::LogTracer::init()` call here -
    // `tracing_subscriber`'s `.init()` below already installs the log/tracing
    // bridge itself (via its "tracing-log" feature), so calling both panics
    // with a `SetLoggerError` on the second, redundant registration.

    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        // Log targets are module paths under the crate name, so the crate name
        // (not "backend") must be used or every application log is filtered out.
        .unwrap_or_else(|_| "payraider_backend=info,tower_http=info".into());

    let log_format = std::env::var("LOG_FORMAT").unwrap_or_else(|_| "json".to_string());
    let use_json = log_format.eq_ignore_ascii_case("json");

    let otel_enabled = std::env::var("OTEL_ENABLED")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(true);

    // Optional rotating file appender
    let log_dir = std::env::var("LOG_DIR").ok();
    let (file_writer, file_guard) = if let Some(ref dir) = log_dir {
        std::fs::create_dir_all(dir)?;
        let appender = RollingFileAppender::builder()
            .rotation(Rotation::DAILY)
            .filename_prefix("payraider")
            .filename_suffix("log")
            .max_log_files(MAX_LOG_FILES)
            .build(dir)?;
        let (nb, guard) = tracing_appender::non_blocking(appender);
        (Some(nb), Some(guard))
    } else {
        (None, None)
    };

    // OTel layer must be registered on `registry()` first so `LookupSpan` bounds are satisfied.

    if otel_enabled {
        let otel_tracer = init_otel_tracer(service_name)?;
        let otel_layer = tracing_opentelemetry::layer().with_tracer(otel_tracer);
        let base = tracing_subscriber::registry()
            .with(otel_layer)
            .with(TraceIdLayer)
            .with(env_filter);

        match (use_json, file_writer) {
            (true, Some(w)) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .json()
                    // Top-level event fields (request_id, http_status, …) for Filebeat/Logstash.
                    .flatten_event(true)
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                let file_layer = tracing_subscriber::fmt::layer()
                    .json()
                    // Top-level event fields (request_id, http_status, …) for Filebeat/Logstash.
                    .flatten_event(true)
                    .with_writer({
                        let w = w.clone();
                        move || redacting(w.clone())
                    })
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).with(file_layer).init();
            }
            (true, None) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .json()
                    // Top-level event fields (request_id, http_status, …) for Filebeat/Logstash.
                    .flatten_event(true)
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).init();
            }
            (false, Some(w)) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                let file_layer = tracing_subscriber::fmt::layer()
                    .with_writer({
                        let w = w.clone();
                        move || redacting(w.clone())
                    })
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).with(file_layer).init();
            }
            (false, None) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).init();
            }
        }
        tracing::info!("OpenTelemetry tracing enabled");
    } else {
        let base = tracing_subscriber::registry().with(env_filter);
        match (use_json, file_writer) {
            (true, Some(w)) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .json()
                    // Top-level event fields (request_id, http_status, …) for Filebeat/Logstash.
                    .flatten_event(true)
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                let file_layer = tracing_subscriber::fmt::layer()
                    .json()
                    // Top-level event fields (request_id, http_status, …) for Filebeat/Logstash.
                    .flatten_event(true)
                    .with_writer({
                        let w = w.clone();
                        move || redacting(w.clone())
                    })
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).with(file_layer).init();
            }
            (true, None) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .json()
                    // Top-level event fields (request_id, http_status, …) for Filebeat/Logstash.
                    .flatten_event(true)
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).init();
            }
            (false, Some(w)) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                let file_layer = tracing_subscriber::fmt::layer()
                    .with_writer({
                        let w = w.clone();
                        move || redacting(w.clone())
                    })
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).with(file_layer).init();
            }
            (false, None) => {
                let stdout_layer = tracing_subscriber::fmt::layer()
                    .with_writer(|| redacting(std::io::stdout()))
                    .with_target(true)
                    .with_level(true)
                    .boxed();
                base.with(stdout_layer).init();
            }
        }
    }

    Ok(file_guard)
}

pub fn shutdown_tracing() {
    if let Some(provider) = OTEL_PROVIDER.get() {
        let _ = provider.shutdown();
    }
}

/// Wraps any `io::Write` sink so every completed log line passes through
/// [`crate::logging::redaction::redact_pii_line`] before being written.
/// This is the emission-time PII safety net for GDPR erasure: emails,
/// Stellar secret keys, JWTs, and sensitive key/value pairs never reach
/// stdout or the log files, regardless of which code path logged them.
pub struct RedactingWriter<W> {
    inner: W,
    buf: Vec<u8>,
}

/// Build a redacting writer factory for `fmt::layer().with_writer(...)`.
///
/// Pass the result of a call like `redacting(std::io::stdout())` or
/// `redacting(nonblocking_appender)`; each event gets a fresh writer.
pub fn redacting<W: std::io::Write>(inner: W) -> RedactingWriter<W> {
    RedactingWriter {
        inner,
        buf: Vec::with_capacity(4096),
    }
}

impl<W: std::io::Write> std::io::Write for RedactingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(buf);
        while let Some(pos) = self.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let text = String::from_utf8_lossy(&line);
            self.inner
                .write_all(crate::logging::redaction::redact_pii_line(&text).as_bytes())?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if !self.buf.is_empty() {
            let rem = std::mem::take(&mut self.buf);
            let text = String::from_utf8_lossy(&rem);
            self.inner
                .write_all(crate::logging::redaction::redact_pii_line(&text).as_bytes())?;
        }
        self.inner.flush()
    }
}

/// A [`tracing_subscriber::Layer`] that stamps `trace_id` and `span_id` onto
/// every span's extensions the moment it is created, so that all log events
/// emitted inside that span automatically carry those fields.
///
/// This is the idiomatic way to get W3C trace context into structured logs
/// without re-emitting events or touching the fmt layer.
pub struct TraceIdLayer;

impl<S> Layer<S> for TraceIdLayer
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        _attrs: &tracing::span::Attributes<'_>,
        id: &tracing::span::Id,
        ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let span = ctx.span(id).expect("span must exist on new_span");
        // Seed with a placeholder; the real IDs are stamped in on_record once
        // the OTel layer has attached its context (see trace_propagation_middleware).
        span.extensions_mut().insert(TraceIds {
            trace_id: String::new(),
            span_id: String::new(),
        });
    }

    fn on_record(
        &self,
        id: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let span = ctx.span(id).expect("span must exist on record");
        let mut exts = span.extensions_mut();
        if let Some(ids) = exts.get_mut::<TraceIds>() {
            let mut visitor = TraceIdVisitor(ids);
            values.record(&mut visitor);
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: tracing_subscriber::layer::Context<'_, S>) {
        // Pull trace_id / span_id from the nearest enclosing span that has them.
        let ids = ctx.lookup_current().and_then(|span| {
            let exts = span.extensions();
            exts.get::<TraceIds>().cloned()
        });

        if let Some(TraceIds { trace_id, span_id }) = ids {
            if !trace_id.is_empty() {
                // Record onto the current span so the fmt layer picks them up.
                tracing::Span::current().record("trace_id", trace_id.as_str());
                tracing::Span::current().record("span_id", span_id.as_str());
            }
        }
        let _ = event;
    }
}

#[derive(Clone)]
struct TraceIds {
    trace_id: String,
    span_id: String,
}

struct TraceIdVisitor<'a>(&'a mut TraceIds);

impl tracing::field::Visit for TraceIdVisitor<'_> {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        match field.name() {
            "trace_id" => self.0.trace_id = value.to_owned(),
            "span_id" => self.0.span_id = value.to_owned(),
            _ => {}
        }
    }
    fn record_debug(&mut self, _field: &tracing::field::Field, _value: &dyn std::fmt::Debug) {}
}

/// Axum middleware that extracts W3C TraceContext headers (`traceparent`, `tracestate`)
/// from incoming requests, sets them as the parent context on the current span, and
/// records `trace_id` / `span_id` as structured span fields so every log event
/// emitted during the request carries those IDs.
///
/// Must be placed *inside* `TraceLayer` in the middleware stack (i.e. added before
/// `TraceLayer` in the `.layer()` chain) so a span already exists when this runs.
pub async fn trace_propagation_middleware(req: Request<Body>, next: Next) -> Response {
    let carrier: std::collections::HashMap<String, String> = req
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|v| (name.as_str().to_owned(), v.to_owned()))
        })
        .collect();

    // Extract remote context via the globally registered W3C TraceContext propagator.
    let parent_cx = global::get_text_map_propagator(|propagator| propagator.extract(&carrier));

    let span = tracing::Span::current();
    let _ = span.set_parent(parent_cx.clone());

    // Stamp trace_id / span_id onto the span so structured logs carry them.
    use opentelemetry::trace::TraceContextExt as _;
    let span_ctx = parent_cx.span().span_context().clone();
    if span_ctx.is_valid() {
        span.record("trace_id", span_ctx.trace_id().to_string().as_str());
        span.record("span_id", span_ctx.span_id().to_string().as_str());
    }

    next.run(req).await
}

/// Inject the current trace context into an outbound `reqwest::RequestBuilder`.
///
/// Uses the globally registered propagator (W3C `TraceContext` by default) so
/// that `traceparent` / `tracestate` headers are forwarded to downstream
/// services, preserving the distributed trace across service boundaries.
///
/// # Example
/// ```rust,ignore
/// let response = inject_trace_context(client.get(&url)).send().await?;
/// ```
pub fn inject_trace_context(builder: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let mut carrier = std::collections::HashMap::new();
    let cx = opentelemetry::Context::current();
    global::get_text_map_propagator(|propagator| {
        propagator.inject_context(&cx, &mut carrier);
    });

    let mut builder = builder;
    for (key, value) in carrier {
        builder = builder.header(key, value);
    }
    builder
}

/// Sends an outbound request (RPC or webhook) inside a client span.
///
/// The `traceparent` header is injected from that span's context, so the
/// downstream service sees this span as the parent of its own work.
/// `peer` names the remote side (for example `"horizon"` or `"webhook"`).
pub async fn send_traced(
    builder: reqwest::RequestBuilder,
    peer: &'static str,
) -> reqwest::Result<reqwest::Response> {
    use tracing::Instrument as _;

    let span = tracing::info_span!(
        "outbound_request",
        otel.kind = "client",
        peer.service = peer
    );
    let cx = span.context();
    let mut carrier = std::collections::HashMap::new();
    global::get_text_map_propagator(|propagator| {
        propagator.inject_context(&cx, &mut carrier);
    });

    let mut builder = builder;
    for (key, value) in carrier {
        builder = builder.header(key, value);
    }
    builder.send().instrument(span).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        middleware,
        routing::get,
        Router,
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn propagation_middleware_does_not_break_requests() {
        let app = Router::new()
            .route("/ping", get(|| async { StatusCode::OK }))
            .layer(middleware::from_fn(trace_propagation_middleware));

        let response = app
            .oneshot(Request::builder().uri("/ping").body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[test]
    fn inject_trace_context_does_not_panic_without_active_span() {
        // Verify inject_trace_context is safe to call even when no OTel span is active.
        // Without a real OTLP exporter the carrier will simply be empty.
        global::set_text_map_propagator(TraceContextPropagator::new());
        let client = reqwest::Client::new();
        let builder = client.get("http://localhost");
        // Should not panic
        let _ = inject_trace_context(builder);
    }

    #[tokio::test]
    async fn propagation_middleware_accepts_traceparent_header() {
        let app = Router::new()
            .route("/ping", get(|| async { StatusCode::OK }))
            .layer(middleware::from_fn(trace_propagation_middleware));

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/ping")
                    // Valid W3C traceparent header
                    .header(
                        "traceparent",
                        "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }
}

/// Re-export redaction utilities for use throughout the application
pub use crate::logging::redaction::{
    redact_account, redact_amount, redact_email, redact_hash, redact_ip, redact_token,
    redact_user_id, Redacted,
};

#[cfg(test)]
mod outbound_tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn send_traced_sends_traceparent_on_outbound_request() {
        global::set_text_map_propagator(TraceContextPropagator::new());
        let provider = opentelemetry_sdk::trace::SdkTracerProvider::builder().build();
        let subscriber = tracing_subscriber::registry()
            .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("outbound-test")));
        let _guard = tracing::subscriber::set_default(subscriber);

        // Mock HTTP peer: records requests, makes no real network calls.
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&server)
            .await;

        let client = reqwest::Client::new();
        let response = send_traced(client.post(format!("{}/hook", server.uri())), "webhook")
            .await
            .expect("request should be sent");
        assert!(response.status().is_success());

        let received = server.received_requests().await.expect("recording enabled");
        assert_eq!(received.len(), 1);
        let traceparent = received[0]
            .headers
            .get("traceparent")
            .expect("traceparent header present")
            .to_str()
            .expect("ascii header");

        // Format: version-traceid-spanid-flags (W3C Trace Context).
        let parts: Vec<&str> = traceparent.split('-').collect();
        assert_eq!(parts.len(), 4, "malformed traceparent: {traceparent}");
        assert_eq!(parts[0], "00");
        assert_eq!(parts[1].len(), 32);
        assert_ne!(parts[1], "0".repeat(32));
        assert_eq!(parts[2].len(), 16);
    }
}
