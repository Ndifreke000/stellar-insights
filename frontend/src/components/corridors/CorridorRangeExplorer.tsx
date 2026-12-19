"use client";

import React from "react";
import { ArrowDownRight, ArrowUpRight, Check, Link2, Minus } from "lucide-react";
import {
  RANGE_LABEL,
  TIME_RANGES,
  deltaSentiment,
  type PeriodDelta,
  type TimeRange,
} from "@/lib/time-series";
import { useCopyLink } from "@/hooks/useCopyLink";

interface RangeBarProps {
  range: TimeRange;
  compare: boolean;
  onRangeChange: (r: TimeRange) => void;
  onCompareChange: (c: boolean) => void;
}

/** Range selector, compare toggle and share link for the corridor charts. */
export function CorridorRangeBar({ range, compare, onRangeChange, onCompareChange }: RangeBarProps) {
  const { copied, failed, copy } = useCopyLink();
  return (
    <div className="mb-6 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      <div role="radiogroup" aria-label="Time range" className="inline-flex self-start rounded-lg border border-slate-200 bg-white p-0.5 dark:border-slate-700 dark:bg-slate-800">
        {TIME_RANGES.map((r) => (
          <button
            key={r}
            type="button"
            role="radio"
            aria-checked={range === r}
            title={RANGE_LABEL[r]}
            onClick={() => onRangeChange(r)}
            className={`rounded-md px-3 py-1.5 text-xs font-semibold uppercase transition-colors ${
              range === r
                ? "bg-sky-600 text-white"
                : "text-slate-600 hover:bg-slate-100 dark:text-slate-300 dark:hover:bg-slate-700"
            }`}
          >
            {r}
          </button>
        ))}
      </div>
      <div className="flex items-center gap-3">
        <label className={`flex items-center gap-2 text-sm ${range === "all" ? "opacity-50" : "cursor-pointer"}`}>
          <input
            type="checkbox"
            className="h-4 w-4 accent-sky-600"
            checked={compare && range !== "all"}
            disabled={range === "all"}
            onChange={(e) => onCompareChange(e.target.checked)}
          />
          Compare with previous period
        </label>
        <button
          type="button"
          onClick={() => void copy()}
          className="inline-flex items-center gap-1.5 rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
        >
          {copied ? <Check className="h-3.5 w-3.5 text-emerald-500" aria-hidden="true" /> : <Link2 className="h-3.5 w-3.5" aria-hidden="true" />}
          {copied ? "Copied" : failed ? "Copy failed" : "Copy link"}
        </button>
      </div>
    </div>
  );
}

export interface ComparisonMetric {
  label: string;
  delta: PeriodDelta;
  higherIsBetter: boolean;
  format: (n: number) => string;
}

/** Current vs previous period for each headline metric. */
export function PeriodComparison({ metrics, range }: { metrics: ComparisonMetric[]; range: TimeRange }) {
  return (
    <section aria-labelledby="period-compare-title" className="mb-8">
      <h2 id="period-compare-title" className="mb-3 text-sm font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
        {RANGE_LABEL[range]} vs the {range} before
      </h2>
      <dl className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        {metrics.map((m) => {
          const sentiment = deltaSentiment(m.delta, m.higherIsBetter);
          const Icon = m.delta.change === undefined || m.delta.change === 0 ? Minus : m.delta.change > 0 ? ArrowUpRight : ArrowDownRight;
          const color =
            sentiment === "up"
              ? "text-emerald-600 dark:text-emerald-400"
              : sentiment === "down"
                ? "text-rose-600 dark:text-rose-400"
                : "text-slate-500";
          return (
            <div key={m.label} className="rounded-lg border border-slate-200 bg-white p-4 dark:border-slate-700 dark:bg-slate-800">
              <dt className="text-xs text-slate-500 dark:text-slate-400">{m.label}</dt>
              <dd className="mt-1">
                <span className="font-mono text-xl font-bold tabular-nums">
                  {m.delta.current === undefined ? "–" : m.format(m.delta.current)}
                </span>
                <span className={`ml-2 inline-flex items-center gap-0.5 text-xs font-semibold ${color}`}>
                  <Icon className="h-3.5 w-3.5" aria-hidden="true" />
                  {m.delta.changePct !== undefined
                    ? `${m.delta.changePct > 0 ? "+" : ""}${m.delta.changePct.toFixed(1)}%`
                    : m.delta.previous === undefined
                      ? "no prior data"
                      : "n/a"}
                  {sentiment !== "flat" && <span className="sr-only">({sentiment === "up" ? "better" : "worse"})</span>}
                </span>
                <span className="block text-[11px] text-slate-500 dark:text-slate-400">
                  before: {m.delta.previous === undefined ? "–" : m.format(m.delta.previous)}
                </span>
              </dd>
            </div>
          );
        })}
      </dl>
    </section>
  );
}
