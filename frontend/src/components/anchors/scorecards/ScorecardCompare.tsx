"use client";

import React from "react";
import { X } from "lucide-react";
import {
  compareComponents,
  scoreGrade,
  type ScorecardRow,
} from "@/lib/api/anchor-scorecards";

interface ScorecardCompareProps {
  rows: ScorecardRow[];
  onRemove: (id: string) => void;
  onClear: () => void;
}

/** Side-by-side table of score components for the selected anchors. */
export function ScorecardCompare({ rows, onRemove, onClear }: ScorecardCompareProps) {
  if (rows.length === 0) return null;
  const comparison = compareComponents(rows.map((r) => r.score));
  const composites = rows.map((r) => r.score?.composite_score ?? r.anchor.reliability_score);
  const bestComposite = Math.max(...composites);

  return (
    <section
      aria-labelledby="scorecard-compare-title"
      className="mb-6 overflow-hidden rounded-xl border border-sky-200 bg-sky-50/50 dark:border-sky-900 dark:bg-sky-950/20"
    >
      <div className="flex items-center justify-between gap-2 border-b border-sky-200 px-4 py-2 dark:border-sky-900">
        <h2 id="scorecard-compare-title" className="text-sm font-semibold">
          Comparing {rows.length} anchor{rows.length === 1 ? "" : "s"}
        </h2>
        <button type="button" onClick={onClear} className="text-xs text-sky-700 hover:underline dark:text-sky-400">
          Clear
        </button>
      </div>
      <div className="overflow-x-auto">
        <table className="w-full min-w-[480px] text-sm">
          <thead>
            <tr>
              <th scope="col" className="px-4 py-2 text-left text-xs font-medium text-slate-500">Component</th>
              {rows.map((r) => (
                <th key={r.anchor.id} scope="col" className="px-4 py-2 text-right font-semibold">
                  <span className="inline-flex items-center gap-1">
                    <span className="max-w-[10rem] truncate">{r.anchor.name}</span>
                    <button
                      type="button"
                      aria-label={`Remove ${r.anchor.name} from comparison`}
                      onClick={() => onRemove(r.anchor.id)}
                      className="rounded p-0.5 text-slate-400 hover:bg-slate-200 hover:text-slate-700 dark:hover:bg-slate-800"
                    >
                      <X className="h-3 w-3" aria-hidden="true" />
                    </button>
                  </span>
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            <tr className="border-t border-sky-100 dark:border-sky-900/60">
              <th scope="row" className="px-4 py-2 text-left font-semibold">Composite</th>
              {composites.map((c, i) => (
                <td
                  key={rows[i].anchor.id}
                  className={`px-4 py-2 text-right font-mono tabular-nums ${
                    c === bestComposite && rows.length > 1 ? "font-bold text-emerald-600 dark:text-emerald-400" : ""
                  }`}
                >
                  {c.toFixed(1)} <span className="text-xs text-slate-500">({scoreGrade(c)})</span>
                </td>
              ))}
            </tr>
            {comparison.map((row) => (
              <tr key={row.name} className="border-t border-sky-100 dark:border-sky-900/60">
                <th scope="row" className="px-4 py-2 text-left font-normal">{row.label}</th>
                {row.scores.map((s, i) => (
                  <td
                    key={rows[i].anchor.id}
                    className={`px-4 py-2 text-right font-mono tabular-nums ${
                      i === row.leader && rows.length > 1 ? "font-bold text-emerald-600 dark:text-emerald-400" : ""
                    }`}
                  >
                    {s === undefined ? "–" : s.toFixed(0)}
                    {i === row.leader && rows.length > 1 && <span className="sr-only"> (best)</span>}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}
