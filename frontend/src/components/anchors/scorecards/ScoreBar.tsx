import React from "react";
import { scoreTier, type ScoreTier } from "@/lib/api/anchor-scorecards";

export const TIER_BAR: Record<ScoreTier, string> = {
  excellent: "bg-emerald-500",
  good: "bg-sky-500",
  fair: "bg-amber-500",
  poor: "bg-rose-500",
};

export const TIER_TEXT: Record<ScoreTier, string> = {
  excellent: "text-emerald-600 dark:text-emerald-400",
  good: "text-sky-600 dark:text-sky-400",
  fair: "text-amber-600 dark:text-amber-400",
  poor: "text-rose-600 dark:text-rose-400",
};

interface ScoreBarProps {
  label: string;
  score: number;
  /** Weight 0–1, shown next to the label when given. */
  weight?: number;
  description?: string;
  highlight?: boolean;
}

/** A labelled 0–100 meter. Exposed to assistive tech as a meter. */
export function ScoreBar({ label, score, weight, description, highlight }: ScoreBarProps) {
  const clamped = Math.max(0, Math.min(100, score));
  const tier = scoreTier(score);
  return (
    <div className={highlight ? "rounded-md ring-1 ring-amber-400/60 p-1 -m-1" : undefined}>
      <div className="flex items-baseline justify-between gap-2 text-xs">
        <span className="font-medium text-slate-700 dark:text-slate-300" title={description}>
          {label}
          {weight !== undefined && (
            <span className="ml-1 text-slate-400 dark:text-slate-500">
              ×{Math.round(weight * 100)}%
            </span>
          )}
        </span>
        <span className={`font-mono tabular-nums ${TIER_TEXT[tier]}`}>{clamped.toFixed(0)}</span>
      </div>
      <div
        className="mt-1 h-1.5 w-full overflow-hidden rounded-full bg-slate-200 dark:bg-slate-800"
        role="meter"
        aria-label={label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(clamped)}
      >
        <div className={`h-full rounded-full ${TIER_BAR[tier]}`} style={{ width: `${clamped}%` }} />
      </div>
    </div>
  );
}
