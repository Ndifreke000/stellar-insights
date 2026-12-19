"use client";

import React from "react";
import { Download, HeartPulse, Radar } from "lucide-react";
import { useCorridorAnomalies, useCorridorHealthScore } from "@/lib/react-query/queries";
import {
  corridorReportUrl,
  insightLabel,
  isNoCorridorData,
  type InsightWindow,
} from "@/lib/api/corridor-insights";
import { Skeleton } from "@/components/ui/Skeleton";
import { ScoreBar } from "@/components/anchors/scorecards/ScoreBar";
import { AnomalyList } from "./AnomalyList";

const STATUS_STYLE: Record<string, string> = {
  healthy: "text-emerald-600 dark:text-emerald-400",
  degraded: "text-amber-600 dark:text-amber-400",
  critical: "text-rose-600 dark:text-rose-400",
};

function PanelError({ onRetry }: { onRetry: () => void }) {
  return (
    <p className="text-sm text-rose-600 dark:text-rose-400">
      Could not load this panel.{" "}
      <button type="button" className="underline" onClick={onRetry}>
        Retry
      </button>
    </p>
  );
}

const NO_DATA = "No hourly data is stored for this corridor yet.";

/** Explained health score, recent anomalies and report downloads for one corridor. */
export function CorridorInsightsPanel({ corridorKey, window }: { corridorKey: string; window: InsightWindow }) {
  const health = useCorridorHealthScore(corridorKey, window);
  const anomalies = useCorridorAnomalies(corridorKey, window);

  return (
    <section aria-labelledby="corridor-insights-title" className="mb-8 grid gap-6 lg:grid-cols-5">
      <h2 id="corridor-insights-title" className="sr-only">Corridor insights</h2>

      <div className="rounded-lg border border-slate-200 bg-white p-5 lg:col-span-2 dark:border-slate-700 dark:bg-slate-800">
        <div className="mb-3 flex items-center justify-between gap-2">
          <h3 className="flex items-center gap-2 font-semibold">
            <HeartPulse className="h-4 w-4 text-rose-500" aria-hidden="true" />
            Health score <span className="text-xs font-normal text-slate-500">({window})</span>
          </h3>
          {health.data && (
            <span className={`text-sm font-semibold capitalize ${STATUS_STYLE[health.data.status] ?? ""}`}>{health.data.status}</span>
          )}
        </div>
        {health.isPending ? (
          <div className="space-y-3" aria-busy="true" aria-label="Loading health score">
            <Skeleton className="h-10 w-24" />
            {[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-5 w-full" />)}
          </div>
        ) : health.isError ? (
          isNoCorridorData(health.error) ? (
            <p className="text-sm text-slate-500">{NO_DATA}</p>
          ) : (
            <PanelError onRetry={() => void health.refetch()} />
          )
        ) : health.data ? (
          <>
            <div className="mb-4 flex items-baseline gap-3">
              <span className="text-4xl font-black">{health.data.grade}</span>
              <span className="font-mono text-lg tabular-nums text-slate-500">{health.data.score.toFixed(1)}/100</span>
              <span className="ml-auto text-[11px] text-slate-500">{health.data.data_points} data points</span>
            </div>
            <div className="space-y-2.5">
              {health.data.components.map((c) =>
                c.score === null ? (
                  <p key={c.name} className="text-xs text-slate-500">
                    {insightLabel(c.name)}: not enough data
                  </p>
                ) : (
                  <ScoreBar key={c.name} label={insightLabel(c.name)} score={c.score} weight={c.weight} description={c.explanation} />
                ),
              )}
            </div>
            {(health.data.reasons.length > 0 || health.data.penalties.length > 0) && (
              <ul className="mt-4 space-y-1 border-t border-slate-100 pt-3 text-xs text-slate-600 dark:border-slate-700 dark:text-slate-400">
                {health.data.reasons.map((r) => (
                  <li key={r}>• {r}</li>
                ))}
                {health.data.penalties.map((p) => (
                  <li key={p.reason} className="text-rose-600 dark:text-rose-400">
                    −{p.points.toFixed(1)} pts: {p.reason}
                  </li>
                ))}
              </ul>
            )}
          </>
        ) : null}
      </div>

      <div className="rounded-lg border border-slate-200 bg-white p-5 lg:col-span-3 dark:border-slate-700 dark:bg-slate-800">
        <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <h3 className="flex items-center gap-2 font-semibold">
            <Radar className="h-4 w-4 text-violet-500" aria-hidden="true" />
            Anomalies <span className="text-xs font-normal text-slate-500">({window} baseline)</span>
          </h3>
          <div className="flex items-center gap-2 text-xs">
            <span className="text-slate-500">Report:</span>
            {(["csv", "json"] as const).map((fmt) => (
              <a
                key={fmt}
                href={corridorReportUrl(corridorKey, fmt, window)}
                download
                aria-label={`Download ${fmt.toUpperCase()} report for ${window}`}
                className="inline-flex items-center gap-1 rounded border border-slate-200 px-2 py-1 font-medium uppercase hover:bg-slate-50 dark:border-slate-600 dark:hover:bg-slate-700"
              >
                <Download className="h-3 w-3" aria-hidden="true" />
                {fmt}
              </a>
            ))}
          </div>
        </div>
        {anomalies.isPending ? (
          <div className="space-y-2" aria-busy="true" aria-label="Loading anomalies">
            {[0, 1, 2].map((i) => <Skeleton key={i} className="h-12 w-full" />)}
          </div>
        ) : anomalies.isError ? (
          isNoCorridorData(anomalies.error) ? (
            <p className="text-sm text-slate-500">{NO_DATA}</p>
          ) : (
            <PanelError onRetry={() => void anomalies.refetch()} />
          )
        ) : (
          <AnomalyList anomalies={anomalies.data?.anomalies ?? []} limit={8} emptyText={`No anomalies in the last ${window}.`} />
        )}
      </div>
    </section>
  );
}
