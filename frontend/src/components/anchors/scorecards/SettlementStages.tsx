"use client";

import React from "react";
import { useAnchorSettlementStages } from "@/lib/react-query/queries";
import { formatLatency, stageLabel } from "@/lib/api/anchor-scorecards";
import { Skeleton } from "@/components/ui/Skeleton";

const STAGE_COLORS = ["bg-sky-500", "bg-violet-500", "bg-amber-500", "bg-slate-500"];

/**
 * Where an anchor's settlement time goes: a stacked bar of median latency per
 * stage plus a p50/p95 table. Fetched only when rendered (on expand).
 */
export function SettlementStages({ anchorId }: { anchorId: string }) {
  const { data, isPending, isError, refetch } = useAnchorSettlementStages(anchorId);

  if (isPending) {
    return (
      <div className="space-y-2" aria-busy="true" aria-label="Loading settlement stages">
        <Skeleton className="h-3 w-full" />
        <Skeleton className="h-16 w-full" />
      </div>
    );
  }

  if (isError) {
    return (
      <p className="text-xs text-rose-600 dark:text-rose-400">
        Settlement stages are unavailable.{" "}
        <button type="button" className="underline" onClick={() => void refetch()}>
          Retry
        </button>
      </p>
    );
  }

  if (!data || data.total_sample_count === 0 || data.stages.length === 0) {
    return (
      <p className="text-xs text-slate-500 dark:text-slate-400">
        No settlement stage samples recorded yet for this anchor.
      </p>
    );
  }

  const total = data.stages.reduce((sum, s) => sum + Math.max(0, s.p50_ms), 0) || 1;

  return (
    <div className="space-y-3">
      <div
        className="flex h-3 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800"
        role="img"
        aria-label={`Median settlement time split: ${data.stages
          .map((s) => `${stageLabel(s.stage)} ${formatLatency(s.p50_ms)}`)
          .join(", ")}`}
      >
        {data.stages.map((s, i) => (
          <div
            key={s.stage}
            className={STAGE_COLORS[i % STAGE_COLORS.length]}
            style={{ width: `${(Math.max(0, s.p50_ms) / total) * 100}%` }}
          />
        ))}
      </div>
      <table className="w-full text-xs">
        <caption className="sr-only">Settlement stage latency</caption>
        <thead>
          <tr className="text-left text-slate-500 dark:text-slate-400">
            <th scope="col" className="font-medium py-1">Stage</th>
            <th scope="col" className="font-medium py-1 text-right">p50</th>
            <th scope="col" className="font-medium py-1 text-right">p95</th>
            <th scope="col" className="font-medium py-1 text-right">Samples</th>
          </tr>
        </thead>
        <tbody>
          {data.stages.map((s, i) => (
            <tr key={s.stage} className="border-t border-slate-100 dark:border-slate-800">
              <th scope="row" className="py-1 text-left font-normal">
                <span
                  className={`mr-1.5 inline-block h-2 w-2 rounded-full ${STAGE_COLORS[i % STAGE_COLORS.length]}`}
                  aria-hidden="true"
                />
                {stageLabel(s.stage)}
              </th>
              <td className="py-1 text-right font-mono tabular-nums">{formatLatency(s.p50_ms)}</td>
              <td className="py-1 text-right font-mono tabular-nums">{formatLatency(s.p95_ms)}</td>
              <td className="py-1 text-right font-mono tabular-nums">{s.sample_count}</td>
            </tr>
          ))}
          <tr className="border-t border-slate-200 dark:border-slate-700 font-semibold">
            <th scope="row" className="py-1 text-left">End to end</th>
            <td className="py-1 text-right font-mono tabular-nums">{formatLatency(data.overall_p50_ms)}</td>
            <td className="py-1 text-right font-mono tabular-nums">{formatLatency(data.overall_p95_ms)}</td>
            <td className="py-1 text-right font-mono tabular-nums">{data.total_sample_count}</td>
          </tr>
        </tbody>
      </table>
    </div>
  );
}
