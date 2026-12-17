"use client";

import React, { useMemo, useState } from "react";
import dynamic from "next/dynamic";
import { TrendingDown, AlertTriangle, Activity } from "lucide-react";
import { CorridorMetrics } from "@/lib/api/corridors";
import {
  isNoCorridorData,
  trendsToHealthHistory,
  type TrendWindow,
} from "@/lib/api/corridor-insights";
import { useCorridorTrendsMany } from "@/lib/react-query/queries";
import {
  generateForecast,
  type CorridorForecast,
} from "@/components/charts/CorridorHealthForecastChart";

const CorridorHealthForecastChart = dynamic(
  () =>
    import("@/components/charts/CorridorHealthForecastChart").then(
      (m) => ({ default: m.CorridorHealthForecastChart })
    ),
  { ssr: false }
);

/** Fewer daily points than this cannot support a meaningful trend forecast. */
export const MIN_HISTORY_POINTS = 5;

const WINDOWS: { value: TrendWindow; label: string }[] = [
  { value: "7d", label: "7 days" },
  { value: "30d", label: "30 days" },
  { value: "90d", label: "90 days" },
];

interface CorridorForecastingPanelProps {
  corridors: CorridorMetrics[];
  /** Maximum number of corridors to show forecasts for */
  maxCorridors?: number;
  /** Initial history window (default 30d). */
  defaultWindow?: TrendWindow;
}

type CorridorForecastState =
  | { kind: "loading"; id: string; label: string }
  | { kind: "error"; id: string; label: string; message: string }
  | { kind: "insufficient"; id: string; label: string; points: number }
  | { kind: "ready"; id: string; label: string; forecast: CorridorForecast };

/**
 * Forecasts corridor health from the backend's stored daily time series
 * (`/corridors/{key}/trends`, success rate as health). Corridors without
 * enough history show an empty state instead of a forecast (#2999).
 */
export function CorridorForecastingPanel({
  corridors,
  maxCorridors = 3,
  defaultWindow = "30d",
}: CorridorForecastingPanelProps) {
  const [historyWindow, setHistoryWindow] = useState<TrendWindow>(defaultWindow);
  const shown = useMemo(() => corridors.slice(0, maxCorridors), [corridors, maxCorridors]);
  const results = useCorridorTrendsMany(
    shown.map((c) => c.id),
    historyWindow,
  );

  const states: CorridorForecastState[] = shown.map((c, i) => {
    const label = `${c.source_asset} → ${c.destination_asset}`;
    const r = results[i];
    if (!r || r.isPending) return { kind: "loading", id: c.id, label };
    if (r.isError) {
      if (isNoCorridorData(r.error)) {
        return { kind: "insufficient", id: c.id, label, points: 0 };
      }
      return {
        kind: "error",
        id: c.id,
        label,
        message: r.error instanceof Error ? r.error.message : "Failed to load history",
      };
    }
    const history = trendsToHealthHistory(r.data);
    if (history.length < MIN_HISTORY_POINTS) {
      return { kind: "insufficient", id: c.id, label, points: history.length };
    }
    return { kind: "ready", id: c.id, label, forecast: generateForecast(history, c.id, label, 7) };
  });

  const forecasts = states.flatMap((s) => (s.kind === "ready" ? [s.forecast] : []));

  const alertCount = forecasts.filter((f) => f.degradationAlert).length;

  return (
    <div className="space-y-6">
      {/* Section header */}
      <div className="flex flex-col sm:flex-row sm:items-end justify-between gap-4 border-b border-border/50 pb-6">
        <div>
          <div className="text-[10px] font-mono text-accent uppercase tracking-[0.2em] mb-2">
            Corridor Intelligence // ML Forecasting
          </div>
          <div className="flex items-center gap-3">
            <h2 className="text-3xl font-black tracking-tighter uppercase italic flex items-center gap-3">
              <Activity className="w-7 h-7 text-accent" aria-hidden="true" />
              Health Forecasting
            </h2>
          </div>
          <p className="text-sm text-muted-foreground mt-1 max-w-lg">
            Forecasts the next 7 days from each corridor&apos;s recorded daily
            success rate, with confidence bands. Alerts fire when predicted
            health drops below 70.
          </p>
        </div>

        <label className="flex items-center gap-2 text-xs font-mono text-muted-foreground">
          History
          <select
            value={historyWindow}
            onChange={(e) => setHistoryWindow(e.target.value as TrendWindow)}
            className="bg-transparent border border-border rounded-md px-2 py-1 text-foreground"
            aria-label="Forecast history window"
          >
            {WINDOWS.map((w) => (
              <option key={w.value} value={w.value}>
                {w.label}
              </option>
            ))}
          </select>
        </label>

        {alertCount > 0 && (
          <div className="flex items-center gap-2 px-4 py-2 bg-red-500/10 border border-red-500/30 rounded-xl text-sm font-mono text-red-400">
            <AlertTriangle className="w-4 h-4 shrink-0" aria-hidden="true" />
            {alertCount} corridor{alertCount !== 1 ? "s" : ""} at risk
          </div>
        )}
      </div>

      {/* Forecast cards */}
      {states.length === 0 ? (
        <div className="glass-card rounded-2xl p-8 text-center text-muted-foreground text-sm">
          No corridor data available to forecast.
        </div>
      ) : (
        <div className="grid grid-cols-1 xl:grid-cols-2 gap-6">
          {states.map((st) =>
            st.kind === "ready" ? (
              <CorridorHealthForecastChart key={st.id} forecast={st.forecast} />
            ) : (
              <div
                key={st.id}
                data-testid={`forecast-${st.kind}`}
                className="glass-card rounded-2xl p-8 text-center text-sm text-muted-foreground"
              >
                <div className="font-mono text-foreground mb-2">{st.label}</div>
                {st.kind === "loading" && "Loading history…"}
                {st.kind === "error" && `Couldn't load history: ${st.message}`}
                {st.kind === "insufficient" &&
                  `Not enough history to forecast (${st.points} of ${MIN_HISTORY_POINTS} daily points needed).`}
              </div>
            ),
          )}
        </div>
      )}

      {/* Degradation alerts summary */}
      {alertCount > 0 && (
        <div className="glass-card rounded-2xl p-4 border border-red-500/20 space-y-3">
          <div className="flex items-center gap-2 text-[10px] font-mono uppercase tracking-widest text-red-400">
            <TrendingDown className="w-3.5 h-3.5" aria-hidden="true" />
            Degradation Alerts
          </div>
          <ul role="list" className="space-y-2">
            {forecasts
              .filter((f) => f.degradationAlert)
              .map((f) => (
                <li
                  key={f.corridorId}
                  className="flex items-center justify-between text-sm"
                >
                  <span className="font-mono text-foreground">{f.corridorLabel}</span>
                  <span className="font-mono text-red-400 text-xs">
                    Predicted: {f.predictedHealth.toFixed(0)}/100
                  </span>
                </li>
              ))}
          </ul>
          <p className="text-[10px] font-mono text-muted-foreground">
            Review these corridors and consider adjusting routing rules or
            contacting anchor operators.
          </p>
        </div>
      )}
    </div>
  );
}
