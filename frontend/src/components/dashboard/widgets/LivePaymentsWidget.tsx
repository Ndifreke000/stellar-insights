"use client";

import React, { useMemo } from "react";
import { Zap } from "lucide-react";
import type { NewPayment } from "@/hooks/useRealtimeCorridors";
import { Link } from "@/i18n/navigation";

export interface PaymentStats {
  count: number;
  successRate: number | undefined;
  volume: number;
}

export function summarizePayments(payments: NewPayment[]): PaymentStats {
  const valid = payments.filter((p) => Number.isFinite(p.amount));
  const ok = valid.filter((p) => p.successful).length;
  return {
    count: valid.length,
    successRate: valid.length ? (ok / valid.length) * 100 : undefined,
    volume: valid.reduce((s, p) => s + p.amount, 0),
  };
}

const usd = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD", maximumFractionDigits: 2 });

/** Streaming list of the latest payments seen over the WebSocket. */
export function LivePaymentsWidget({ payments, connected, max = 12 }: { payments: NewPayment[]; connected: boolean; max?: number }) {
  const stats = useMemo(() => summarizePayments(payments), [payments]);
  const shown = payments.slice(0, max);
  return (
    <div className="glass-card flex h-full flex-col rounded-2xl p-4">
      <div className="mb-3 flex items-center justify-between">
        <h3 className="flex items-center gap-2 text-sm font-bold uppercase tracking-widest">
          <Zap className="h-4 w-4 text-emerald-500" aria-hidden="true" /> Live payments
        </h3>
        <span className={`flex items-center gap-1.5 font-mono text-[10px] ${connected ? "text-emerald-500" : "text-muted-foreground"}`}>
          <span className={`h-1.5 w-1.5 rounded-full ${connected ? "animate-pulse bg-emerald-500" : "bg-muted-foreground"}`} aria-hidden="true" />
          {connected ? "Streaming" : "Offline"}
        </span>
      </div>
      <dl className="mb-3 grid grid-cols-3 gap-2 text-center">
        <div><dt className="text-[10px] uppercase text-muted-foreground">Seen</dt><dd className="font-mono font-bold tabular-nums">{stats.count}</dd></div>
        <div><dt className="text-[10px] uppercase text-muted-foreground">Success</dt><dd className="font-mono font-bold tabular-nums">{stats.successRate === undefined ? "–" : `${stats.successRate.toFixed(1)}%`}</dd></div>
        <div><dt className="text-[10px] uppercase text-muted-foreground">Volume</dt><dd className="font-mono font-bold tabular-nums">{usd.format(stats.volume)}</dd></div>
      </dl>
      {shown.length === 0 ? (
        <p className="flex flex-1 items-center justify-center text-center font-mono text-xs uppercase tracking-widest text-muted-foreground">
          {connected ? "Waiting for payments…" : "Connect to see payments as they settle"}
        </p>
      ) : (
        <ul className="flex-1 divide-y divide-border/40 overflow-y-auto" aria-label="Latest payments">
          {shown.map((p, i) => (
            <li key={p.id ?? p.transaction_hash ?? `${p.timestamp}-${i}`} className="flex items-center gap-2 py-1.5 text-xs">
              <span className={`h-2 w-2 shrink-0 rounded-full ${p.successful ? "bg-emerald-500" : "bg-rose-500"}`} aria-hidden="true" />
              <span className="sr-only">{p.successful ? "Succeeded" : "Failed"}:</span>
              <span className="font-mono tabular-nums">{usd.format(p.amount)}</span>
              {p.asset_code && <span className="text-muted-foreground">{p.asset_code}</span>}
              <Link href={`/corridors/${encodeURIComponent(p.corridor_id)}`} className="min-w-0 flex-1 truncate font-mono text-[10px] text-sky-600 hover:underline dark:text-sky-400">
                {p.corridor_id}
              </Link>
              <time dateTime={p.timestamp} className="shrink-0 text-[10px] text-muted-foreground">
                {new Date(p.timestamp).toLocaleTimeString()}
              </time>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
