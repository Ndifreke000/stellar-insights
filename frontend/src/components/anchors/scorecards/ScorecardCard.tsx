"use client";

import React, { useId, useState } from "react";
import { ChevronDown, ExternalLink, TriangleAlert } from "lucide-react";
import { Link } from "@/i18n/navigation";
import {
  componentLabel,
  scoreGrade,
  scoreTier,
  weakestComponent,
  type ScorecardRow,
} from "@/lib/api/anchor-scorecards";
import { Skeleton } from "@/components/ui/Skeleton";
import { ScoreBar, TIER_TEXT } from "./ScoreBar";
import { SettlementStages } from "./SettlementStages";

interface ScorecardCardProps {
  row: ScorecardRow;
  rank: number;
  scoreLoading: boolean;
  scoreFailed: boolean;
  selected: boolean;
  selectDisabled: boolean;
  onToggleSelect: (id: string) => void;
}

export function ScorecardCard({
  row,
  rank,
  scoreLoading,
  scoreFailed,
  selected,
  selectDisabled,
  onToggleSelect,
}: ScorecardCardProps) {
  const { anchor, score } = row;
  const [expanded, setExpanded] = useState(false);
  const detailsId = useId();
  const composite = score?.composite_score ?? anchor.reliability_score;
  const tier = scoreTier(composite);
  const weakest = weakestComponent(score);
  const successRate =
    anchor.total_transactions > 0
      ? (anchor.successful_transactions / anchor.total_transactions) * 100
      : undefined;

  return (
    <article
      className={`flex flex-col rounded-xl border bg-white p-4 shadow-sm transition-colors dark:bg-slate-900 ${
        selected
          ? "border-sky-500 ring-1 ring-sky-500/50"
          : "border-slate-200 dark:border-slate-800"
      }`}
      aria-labelledby={`${detailsId}-title`}
    >
      <header className="flex items-start gap-3">
        <span className="mt-0.5 font-mono text-xs text-slate-400" aria-label={`Rank ${rank}`}>
          #{rank}
        </span>
        <div className="min-w-0 flex-1">
          <h3 id={`${detailsId}-title`} className="truncate font-semibold text-slate-900 dark:text-white">
            {anchor.name}
          </h3>
          <p className="truncate font-mono text-[11px] text-slate-500 dark:text-slate-400" title={anchor.stellar_account}>
            {anchor.stellar_account}
          </p>
        </div>
        <div className="text-right">
          <div className={`text-2xl font-black leading-none ${TIER_TEXT[tier]}`} aria-label={`Grade ${scoreGrade(composite)}`}>
            {scoreGrade(composite)}
          </div>
          <div className="mt-1 font-mono text-xs tabular-nums text-slate-500 dark:text-slate-400">
            {composite.toFixed(1)}
          </div>
        </div>
      </header>

      <dl className="mt-3 grid grid-cols-3 gap-2 text-center text-xs">
        <div className="rounded-md bg-slate-50 p-2 dark:bg-slate-800/60">
          <dt className="text-slate-500 dark:text-slate-400">Success</dt>
          <dd className="font-mono font-semibold tabular-nums">
            {successRate === undefined ? "–" : `${successRate.toFixed(1)}%`}
          </dd>
        </div>
        <div className="rounded-md bg-slate-50 p-2 dark:bg-slate-800/60">
          <dt className="text-slate-500 dark:text-slate-400">Txns</dt>
          <dd className="font-mono font-semibold tabular-nums">
            {new Intl.NumberFormat(undefined, { notation: "compact" }).format(anchor.total_transactions)}
          </dd>
        </div>
        <div className="rounded-md bg-slate-50 p-2 dark:bg-slate-800/60">
          <dt className="text-slate-500 dark:text-slate-400">Assets</dt>
          <dd className="font-mono font-semibold tabular-nums">{anchor.asset_coverage}</dd>
        </div>
      </dl>

      <div className="mt-4 flex-1 space-y-2.5">
        {scoreLoading && !score ? (
          <div className="space-y-3" aria-busy="true" aria-label="Loading score breakdown">
            {[0, 1, 2, 3, 4].map((i) => (
              <Skeleton key={i} className="h-5 w-full" />
            ))}
          </div>
        ) : score ? (
          score.components.map((c) => (
            <ScoreBar
              key={c.name}
              label={componentLabel(c.name)}
              score={c.normalized_score}
              weight={c.weight}
              description={c.description}
              highlight={weakest?.name === c.name && c.normalized_score < 90}
            />
          ))
        ) : (
          <p className="text-xs text-slate-500 dark:text-slate-400">
            {scoreFailed
              ? "The score breakdown is unavailable; ranking uses the reliability score."
              : "No score breakdown yet."}
          </p>
        )}
      </div>

      {weakest && weakest.normalized_score < 90 && (
        <p className="mt-3 flex items-start gap-1.5 text-xs text-amber-700 dark:text-amber-400">
          <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          Biggest drag: {componentLabel(weakest.name)} ({weakest.normalized_score.toFixed(0)}/100)
        </p>
      )}

      {expanded && (
        <div id={`${detailsId}-stages`} className="mt-4 border-t border-slate-100 pt-3 dark:border-slate-800">
          <h4 className="mb-2 text-xs font-semibold uppercase tracking-wide text-slate-500 dark:text-slate-400">
            Settlement stages
          </h4>
          <SettlementStages anchorId={anchor.id} />
        </div>
      )}

      <footer className="mt-4 flex flex-wrap items-center gap-3 border-t border-slate-100 pt-3 text-xs dark:border-slate-800">
        <label className="flex cursor-pointer items-center gap-1.5">
          <input
            type="checkbox"
            className="h-3.5 w-3.5 accent-sky-600"
            checked={selected}
            disabled={selectDisabled && !selected}
            onChange={() => onToggleSelect(anchor.id)}
          />
          Compare
        </label>
        <button
          type="button"
          className="flex items-center gap-1 text-slate-600 hover:text-slate-900 dark:text-slate-300 dark:hover:text-white"
          aria-expanded={expanded}
          aria-controls={`${detailsId}-stages`}
          onClick={() => setExpanded((v) => !v)}
        >
          <ChevronDown className={`h-3.5 w-3.5 transition-transform ${expanded ? "rotate-180" : ""}`} aria-hidden="true" />
          {expanded ? "Hide" : "Show"} settlement stages
        </button>
        <Link
          href={`/anchors/${encodeURIComponent(anchor.stellar_account)}`}
          className="ml-auto flex items-center gap-1 text-sky-600 hover:underline dark:text-sky-400"
        >
          Details <ExternalLink className="h-3 w-3" aria-hidden="true" />
        </Link>
      </footer>
    </article>
  );
}
