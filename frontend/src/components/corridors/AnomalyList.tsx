"use client";

import React from "react";
import { Activity, TrendingDown, TrendingUp } from "lucide-react";
import { insightLabel, sortAnomalies, type Anomaly } from "@/lib/api/corridor-insights";
import { Link } from "@/i18n/navigation";

const SEVERITY_STYLE: Record<string, string> = {
  critical: "bg-rose-100 text-rose-800 dark:bg-rose-900/40 dark:text-rose-300",
  high: "bg-amber-100 text-amber-800 dark:bg-amber-900/40 dark:text-amber-300",
  medium: "bg-sky-100 text-sky-800 dark:bg-sky-900/40 dark:text-sky-300",
};

function formatValue(metric: string, v: number): string {
  if (!Number.isFinite(v)) return "–";
  if (metric === "volume_usd") {
    return new Intl.NumberFormat(undefined, { style: "currency", currency: "USD", notation: "compact", minimumFractionDigits: 0, maximumFractionDigits: 1 }).format(v);
  }
  if (metric === "failure_rate") return `${(v <= 1 ? v * 100 : v).toFixed(1)}%`;
  if (metric === "latency") return `${Math.round(v)}ms`;
  return v.toFixed(2);
}

interface AnomalyListProps {
  anomalies: Anomaly[];
  /** Show the corridor key with a link (network-wide lists). */
  showCorridor?: boolean;
  limit?: number;
  emptyText?: string;
}

export function AnomalyList({ anomalies, showCorridor = false, limit, emptyText = "No anomalies detected." }: AnomalyListProps) {
  const sorted = sortAnomalies(anomalies).slice(0, limit ?? anomalies.length);
  if (sorted.length === 0) {
    return (
      <p className="flex items-center gap-2 text-sm text-slate-500 dark:text-slate-400">
        <Activity className="h-4 w-4 text-emerald-500" aria-hidden="true" />
        {emptyText}
      </p>
    );
  }
  return (
    <ul className="divide-y divide-slate-100 dark:divide-slate-800">
      {sorted.map((a) => {
        const Icon = a.direction === "spike" ? TrendingUp : TrendingDown;
        return (
          <li key={`${a.corridor_key}-${a.metric}-${a.hour}`} className="flex items-start gap-3 py-2.5">
            <Icon className={`mt-0.5 h-4 w-4 shrink-0 ${a.adverse ? "text-rose-500" : "text-slate-400"}`} aria-hidden="true" />
            <div className="min-w-0 flex-1">
              <div className="flex flex-wrap items-center gap-2 text-sm">
                <span className={`rounded px-1.5 py-0.5 text-[10px] font-bold uppercase ${SEVERITY_STYLE[a.severity] ?? SEVERITY_STYLE.medium}`}>
                  {a.severity}
                </span>
                <span className="font-medium">
                  {insightLabel(a.metric)} {a.direction}
                </span>
                {showCorridor && a.corridor_key && (
                  <Link href={`/corridors/${encodeURIComponent(a.corridor_key)}`} className="truncate font-mono text-xs text-sky-600 hover:underline dark:text-sky-400">
                    {a.corridor_key}
                  </Link>
                )}
                {!a.adverse && <span className="text-[11px] text-slate-500">(not harmful)</span>}
              </div>
              <p className="mt-0.5 text-xs text-slate-600 dark:text-slate-400">{a.explanation}</p>
              <p className="mt-0.5 font-mono text-[11px] text-slate-500 tabular-nums">
                {new Date(a.hour).toLocaleString()} · observed {formatValue(a.metric, a.observed)} vs expected{" "}
                {formatValue(a.metric, a.expected)} · z={a.robust_z.toFixed(1)}
              </p>
            </div>
          </li>
        );
      })}
    </ul>
  );
}
