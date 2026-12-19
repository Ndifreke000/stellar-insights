"use client";

import React, { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Activity } from "lucide-react";
import { getApiKeyUsage, type ApiKeyInfo, type UsageWindow } from "@/lib/api-keys";
import { Skeleton } from "@/components/ui/Skeleton";

const WINDOWS: UsageWindow[] = ["24h", "7d", "30d"];

function fmtMs(v: number | null): string {
  return v === null || !Number.isFinite(v) ? "–" : `${Math.round(v)}ms`;
}

function statusClass(code: number): string {
  if (code >= 500) return "text-rose-600 dark:text-rose-400";
  if (code === 429) return "text-amber-600 dark:text-amber-400";
  if (code >= 400) return "text-orange-600 dark:text-orange-400";
  return "text-emerald-600 dark:text-emerald-400";
}

/** Per-key usage from GET /api/api-keys/{id}/usage (owner only). */
export function ApiKeyUsagePanel({ authToken, keys }: { authToken: string; keys: ApiKeyInfo[] }) {
  const usable = useMemo(() => keys.filter((k) => !k.revoked_at), [keys]);
  const [selected, setKeyId] = useState<string>("");
  const [window, setWindow] = useState<UsageWindow>("7d");
  // Default to the first key, and fall back to it if the selected key was revoked.
  const keyId = usable.some((k) => k.id === selected) ? selected : (usable[0]?.id ?? "");

  const usage = useQuery({
    queryKey: ["api-keys", keyId, "usage", window],
    queryFn: () => getApiKeyUsage(authToken, keyId, window),
    enabled: !!keyId,
    staleTime: 30_000,
    retry: false,
  });

  if (usable.length === 0) return null;
  const data = usage.data;
  const maxDay = Math.max(1, ...(data?.by_day ?? []).map((d) => d.requests));

  return (
    <section aria-labelledby="key-usage-title" className="glass mt-8 rounded-xl border border-border p-5">
      <div className="mb-4 flex flex-wrap items-center gap-3">
        <h2 id="key-usage-title" className="mr-auto flex items-center gap-2 text-lg font-semibold">
          <Activity className="h-5 w-5 text-accent" aria-hidden="true" /> Usage
        </h2>
        <label className="flex items-center gap-2 text-sm">
          <span className="text-muted-foreground">Key</span>
          <select value={keyId} onChange={(e) => setKeyId(e.target.value)} className="rounded-lg border border-border bg-background px-2 py-1 text-sm">
            {usable.map((k) => (
              <option key={k.id} value={k.id}>
                {k.name} ({k.key_prefix}…)
              </option>
            ))}
          </select>
        </label>
        <div role="radiogroup" aria-label="Usage window" className="inline-flex rounded-lg border border-border p-0.5">
          {WINDOWS.map((w) => (
            <button
              key={w}
              type="button"
              role="radio"
              aria-checked={window === w}
              onClick={() => setWindow(w)}
              className={`rounded-md px-2.5 py-1 text-xs font-semibold ${window === w ? "bg-accent text-white" : "text-muted-foreground"}`}
            >
              {w}
            </button>
          ))}
        </div>
      </div>

      {usage.isPending ? (
        <div className="grid grid-cols-2 gap-3 sm:grid-cols-4" aria-busy="true" aria-label="Loading usage">
          {[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-16 w-full" />)}
        </div>
      ) : usage.isError ? (
        <p role="alert" className="text-sm text-rose-600 dark:text-rose-400">
          Usage could not be loaded ({usage.error instanceof Error ? usage.error.message : "error"}).{" "}
          <button type="button" className="underline" onClick={() => void usage.refetch()}>Retry</button>
        </p>
      ) : data && data.total_requests === 0 ? (
        <p className="text-sm text-muted-foreground">No requests with this key in the last {window}.</p>
      ) : data ? (
        <div className="space-y-6">
          <dl className="grid grid-cols-2 gap-3 sm:grid-cols-4">
            {[
              ["Requests", data.total_requests.toLocaleString()],
              ["Error rate", `${data.error_rate.toFixed(1)}%`],
              ["Rate limited", data.rate_limited_requests.toLocaleString()],
              ["Latency avg / p95", `${fmtMs(data.avg_latency_ms)} / ${fmtMs(data.p95_latency_ms)}`],
            ].map(([label, value]) => (
              <div key={label} className="rounded-lg border border-border p-3">
                <dt className="text-xs text-muted-foreground">{label}</dt>
                <dd className="mt-1 font-mono text-lg font-bold tabular-nums">{value}</dd>
              </div>
            ))}
          </dl>

          {data.by_day.length > 0 && (
            <figure>
              <figcaption className="mb-2 text-xs font-semibold uppercase tracking-wide text-muted-foreground">Requests per day</figcaption>
              <ul className="flex h-28 items-end gap-1" aria-label="Requests per day">
                {data.by_day.map((d) => (
                  <li key={d.date} className="flex h-full flex-1 flex-col justify-end" title={`${d.date}: ${d.requests} requests, ${d.errors} errors`}>
                    <span className="sr-only">{`${d.date}: ${d.requests} requests, ${d.errors} errors`}</span>
                    <div className="flex flex-col justify-end overflow-hidden rounded-t bg-accent/70" style={{ height: `${(d.requests / maxDay) * 100}%` }} aria-hidden="true">
                      <div className="bg-rose-500" style={{ height: d.requests ? `${(d.errors / d.requests) * 100}%` : 0 }} />
                    </div>
                  </li>
                ))}
              </ul>
            </figure>
          )}

          <div className="grid gap-6 lg:grid-cols-2">
            <div className="overflow-x-auto">
              <table className="w-full text-sm">
                <caption className="mb-2 text-left text-xs font-semibold uppercase tracking-wide text-muted-foreground">Top routes</caption>
                <thead>
                  <tr className="text-left text-xs text-muted-foreground">
                    <th scope="col" className="py-1 font-medium">Route</th>
                    <th scope="col" className="py-1 text-right font-medium">Requests</th>
                    <th scope="col" className="py-1 text-right font-medium">Errors</th>
                    <th scope="col" className="py-1 text-right font-medium">Avg</th>
                  </tr>
                </thead>
                <tbody>
                  {data.top_routes.map((r) => (
                    <tr key={`${r.method} ${r.route}`} className="border-t border-border">
                      <td className="max-w-[16rem] truncate py-1 font-mono text-xs">
                        <span className="text-muted-foreground">{r.method}</span> {r.route}
                      </td>
                      <td className="py-1 text-right font-mono tabular-nums">{r.requests}</td>
                      <td className="py-1 text-right font-mono tabular-nums">{r.errors}</td>
                      <td className="py-1 text-right font-mono tabular-nums">{fmtMs(r.avg_latency_ms)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <div className="overflow-x-auto">
              <table className="w-full text-sm">
                <caption className="mb-2 text-left text-xs font-semibold uppercase tracking-wide text-muted-foreground">Recent requests</caption>
                <thead>
                  <tr className="text-left text-xs text-muted-foreground">
                    <th scope="col" className="py-1 font-medium">When</th>
                    <th scope="col" className="py-1 font-medium">Route</th>
                    <th scope="col" className="py-1 text-right font-medium">Status</th>
                    <th scope="col" className="py-1 text-right font-medium">Latency</th>
                  </tr>
                </thead>
                <tbody>
                  {data.recent.map((r, i) => (
                    <tr key={`${r.created_at}-${i}`} className="border-t border-border">
                      <td className="whitespace-nowrap py-1 text-xs text-muted-foreground">{new Date(r.created_at).toLocaleTimeString()}</td>
                      <td className="max-w-[12rem] truncate py-1 font-mono text-xs">{r.method} {r.route}</td>
                      <td className={`py-1 text-right font-mono tabular-nums ${statusClass(r.status_code)}`}>{r.status_code}</td>
                      <td className="py-1 text-right font-mono tabular-nums">{fmtMs(r.latency_ms)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {data.status_codes.length > 0 && (
                <p className="mt-2 text-xs text-muted-foreground">
                  Status codes:{" "}
                  {data.status_codes.map((s) => (
                    <span key={s.status_code} className={`mr-2 font-mono ${statusClass(s.status_code)}`}>
                      {s.status_code}×{s.requests}
                    </span>
                  ))}
                </p>
              )}
            </div>
          </div>
        </div>
      ) : null}
    </section>
  );
}
