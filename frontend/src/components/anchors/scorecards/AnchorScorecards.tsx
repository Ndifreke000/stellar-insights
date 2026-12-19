"use client";

import React, { useMemo } from "react";
import { Award, Search, Share2, Check } from "lucide-react";
import { useAnchors, useAnchorScores } from "@/lib/react-query/queries";
import {
  rankScorecards,
  scoreTier,
  type ScorecardRow,
  type ScorecardSortKey,
} from "@/lib/api/anchor-scorecards";
import { useUrlState } from "@/hooks/useUrlState";
import { useCopyLink } from "@/hooks/useCopyLink";
import { SkeletonCard } from "@/components/ui/Skeleton";
import { ScorecardCard } from "./ScorecardCard";
import { ScorecardCompare } from "./ScorecardCompare";

export const MAX_COMPARE = 3;
/** Anchors fetched for ranking; scores are fetched for each of them. */
const ANCHOR_LIMIT = 50;

const SORT_OPTIONS: { value: ScorecardSortKey; label: string }[] = [
  { value: "composite", label: "Health score" },
  { value: "reliability", label: "Reliability" },
  { value: "failure_rate", label: "Lowest failure rate" },
  { value: "volume", label: "Transaction volume" },
  { value: "name", label: "Name" },
];

const TIER_FILTERS = ["all", "excellent", "good", "fair", "poor"] as const;

const URL_DEFAULTS = {
  sort: "composite",
  tier: "all",
  q: "",
  compare: [] as string[],
};

export function AnchorScorecards() {
  const [view, setView] = useUrlState(URL_DEFAULTS, {
    sort: SORT_OPTIONS.map((o) => o.value),
    tier: TIER_FILTERS,
  });
  const { copied, copy } = useCopyLink();

  const anchorsQuery = useAnchors({ limit: ANCHOR_LIMIT });
  const anchors = useMemo(() => anchorsQuery.data?.data ?? [], [anchorsQuery.data]);
  const ids = useMemo(() => anchors.map((a) => a.id), [anchors]);
  const { scores, errors, isLoading: scoresLoading } = useAnchorScores(ids);

  const rows: ScorecardRow[] = useMemo(
    () => anchors.map((anchor, i) => ({ anchor, score: scores[i] })),
    [anchors, scores],
  );

  const ranked = useMemo(
    () => rankScorecards(rows, view.sort as ScorecardSortKey),
    [rows, view.sort],
  );

  const visible = useMemo(() => {
    const q = view.q.trim().toLowerCase();
    return ranked.filter((r) => {
      if (q && !r.anchor.name.toLowerCase().includes(q) && !r.anchor.stellar_account.toLowerCase().includes(q)) {
        return false;
      }
      if (view.tier !== "all") {
        const composite = r.score?.composite_score ?? r.anchor.reliability_score;
        if (scoreTier(composite) !== view.tier) return false;
      }
      return true;
    });
  }, [ranked, view.q, view.tier]);

  const rankById = useMemo(() => new Map(ranked.map((r, i) => [r.anchor.id, i + 1])), [ranked]);
  const errorById = useMemo(() => new Map(ids.map((id, i) => [id, !!errors[i]])), [ids, errors]);

  const selected = view.compare.slice(0, MAX_COMPARE);
  const compareRows = selected
    .map((id) => rows.find((r) => r.anchor.id === id))
    .filter((r): r is ScorecardRow => !!r);

  const toggleSelect = (id: string) => {
    const next = selected.includes(id)
      ? selected.filter((x) => x !== id)
      : [...selected, id].slice(0, MAX_COMPARE);
    setView({ compare: next });
  };

  const summary = useMemo(() => {
    const scored = rows.filter((r) => r.score);
    if (scored.length === 0) return null;
    const avg = scored.reduce((s, r) => s + (r.score?.composite_score ?? 0), 0) / scored.length;
    const healthy = scored.filter((r) => (r.score?.composite_score ?? 0) >= 80).length;
    const methodology = scored[0].score?.methodology_version;
    const docUrl = scored[0].score?.methodology_doc_url;
    return { avg, healthy, total: scored.length, methodology, docUrl };
  }, [rows]);

  return (
    <div className="mx-auto max-w-7xl p-4 sm:p-6 lg:p-8">
      <div className="mb-6 flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div>
          <h1 className="flex items-center gap-2 text-3xl font-bold text-slate-900 dark:text-white">
            <Award className="h-8 w-8 text-amber-500" aria-hidden="true" />
            Anchor Scorecards
          </h1>
          <p className="mt-1 text-sm text-slate-600 dark:text-slate-400">
            Ranked health scores with the weighted breakdown behind each one.
            {summary?.methodology && (
              <>
                {" "}Methodology {summary.methodology}
                {summary.docUrl && /^https?:\/\//.test(summary.docUrl) && (
                  <>
                    {" "}(
                    <a href={summary.docUrl} target="_blank" rel="noopener noreferrer" className="underline">
                      how scores work
                    </a>
                    )
                  </>
                )}
                .
              </>
            )}
          </p>
        </div>
        <button
          type="button"
          onClick={() => void copy()}
          className="inline-flex items-center gap-1.5 self-start rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-medium hover:bg-slate-50 dark:border-slate-700 dark:hover:bg-slate-800"
        >
          {copied ? <Check className="h-3.5 w-3.5 text-emerald-500" aria-hidden="true" /> : <Share2 className="h-3.5 w-3.5" aria-hidden="true" />}
          {copied ? "Link copied" : "Share view"}
        </button>
      </div>

      {summary && (
        <dl className="mb-6 grid grid-cols-2 gap-3 sm:grid-cols-3">
          <div className="rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
            <dt className="text-xs text-slate-500 dark:text-slate-400">Average health score</dt>
            <dd className="mt-1 font-mono text-2xl font-bold tabular-nums">{summary.avg.toFixed(1)}</dd>
          </div>
          <div className="rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-800 dark:bg-slate-900">
            <dt className="text-xs text-slate-500 dark:text-slate-400">Healthy anchors (≥80)</dt>
            <dd className="mt-1 font-mono text-2xl font-bold tabular-nums">
              {summary.healthy}/{summary.total}
            </dd>
          </div>
          <div className="col-span-2 rounded-xl border border-slate-200 bg-white p-4 sm:col-span-1 dark:border-slate-800 dark:bg-slate-900">
            <dt className="text-xs text-slate-500 dark:text-slate-400">Anchors tracked</dt>
            <dd className="mt-1 font-mono text-2xl font-bold tabular-nums">{anchors.length}</dd>
          </div>
        </dl>
      )}

      <div className="mb-6 flex flex-col gap-3 sm:flex-row sm:items-center">
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-slate-400" aria-hidden="true" />
          <input
            type="search"
            value={view.q}
            onChange={(e) => setView({ q: e.target.value })}
            placeholder="Filter by name or account"
            aria-label="Filter anchors by name or account"
            className="w-full rounded-lg border border-slate-200 bg-white py-2 pl-9 pr-3 text-sm dark:border-slate-700 dark:bg-slate-900"
          />
        </div>
        <label className="flex items-center gap-2 text-sm">
          <span className="text-slate-500 dark:text-slate-400">Tier</span>
          <select
            value={view.tier}
            onChange={(e) => setView({ tier: e.target.value })}
            className="rounded-lg border border-slate-200 bg-white px-2 py-2 text-sm capitalize dark:border-slate-700 dark:bg-slate-900"
          >
            {TIER_FILTERS.map((t) => (
              <option key={t} value={t}>{t}</option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-2 text-sm">
          <span className="text-slate-500 dark:text-slate-400">Rank by</span>
          <select
            value={view.sort}
            onChange={(e) => setView({ sort: e.target.value })}
            className="rounded-lg border border-slate-200 bg-white px-2 py-2 text-sm dark:border-slate-700 dark:bg-slate-900"
          >
            {SORT_OPTIONS.map((o) => (
              <option key={o.value} value={o.value}>{o.label}</option>
            ))}
          </select>
        </label>
      </div>

      <ScorecardCompare
        rows={compareRows}
        onRemove={(id) => setView({ compare: selected.filter((x) => x !== id) })}
        onClear={() => setView({ compare: [] })}
      />

      {anchorsQuery.isPending ? (
        <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3" aria-busy="true" aria-label="Loading anchors">
          {Array.from({ length: 6 }, (_, i) => (
            <SkeletonCard key={i} className="h-72" />
          ))}
        </div>
      ) : anchorsQuery.isError ? (
        <div role="alert" className="rounded-xl border border-rose-200 bg-rose-50 p-6 text-sm text-rose-800 dark:border-rose-900 dark:bg-rose-950/30 dark:text-rose-300">
          Anchors could not be loaded.{" "}
          <button type="button" className="font-semibold underline" onClick={() => void anchorsQuery.refetch()}>
            Retry
          </button>
        </div>
      ) : visible.length === 0 ? (
        <div className="rounded-xl border border-dashed border-slate-300 p-10 text-center text-sm text-slate-500 dark:border-slate-700">
          {anchors.length === 0 ? "No anchors are being tracked yet." : "No anchors match these filters."}
        </div>
      ) : (
        <>
          <p className="sr-only" aria-live="polite">
            {visible.length} anchors shown{scoresLoading ? ", loading scores" : ""}.
          </p>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-3">
            {visible.map((row) => (
              <ScorecardCard
                key={row.anchor.id}
                row={row}
                rank={rankById.get(row.anchor.id) ?? 0}
                scoreLoading={scoresLoading}
                scoreFailed={errorById.get(row.anchor.id) ?? false}
                selected={selected.includes(row.anchor.id)}
                selectDisabled={selected.length >= MAX_COMPARE}
                onToggleSelect={toggleSelect}
              />
            ))}
          </div>
        </>
      )}
    </div>
  );
}
