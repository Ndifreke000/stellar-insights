"use client";

import React, { useRef } from "react";
import {
  LineChart,
  Line,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
  Legend,
  ResponsiveContainer,
  BarChart,
  Bar,
} from "recharts";
import {
  SuccessRateDataPoint,
  LatencyDataPoint,
  LiquidityDataPoint,
  VolumeDataPoint,
  SlippageDataPoint,
} from "@/lib/api/types";
import { ChartExportButton } from "@/components/charts/ChartExportButton";
import type { CsvColumn } from "@/lib/csv";

/** Short axis label for an ISO timestamp: "Mar 4" or "14:00" for intraday data. */
export function formatTick(value: unknown, intraday: boolean): string {
  const d = new Date(String(value));
  if (Number.isNaN(d.getTime())) return String(value ?? "");
  return intraday
    ? d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })
    : d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

function formatTooltipLabel(value: unknown): string {
  const d = new Date(String(value));
  return Number.isNaN(d.getTime()) ? String(value ?? "") : d.toLocaleString();
}

/** True when the series spans two days or less, so hours are more useful than dates. */
export function isIntraday(points: { timestamp: string }[]): boolean {
  if (points.length < 2) return true;
  const first = new Date(points[0].timestamp).getTime();
  const last = new Date(points[points.length - 1].timestamp).getTime();
  return Math.abs(last - first) <= 2 * 24 * 60 * 60 * 1000;
}

const AXIS_TICK = { fontSize: 12, fill: "currentColor" };
const GRID_CLASS = "stroke-slate-200 dark:stroke-slate-700";

interface ChartFrameProps<Row extends object> {
  title: string;
  rangeLabel?: string;
  /** One-sentence summary read by screen readers in place of the SVG. */
  summary: string;
  data: Row[];
  columns: CsvColumn<Row>[];
  children: React.ReactNode;
}

function ChartFrame<Row extends object>({ title, rangeLabel, summary, data, columns, children }: ChartFrameProps<Row>) {
  const ref = useRef<HTMLDivElement>(null);
  const exportName = rangeLabel ? `${title} ${rangeLabel}` : title;
  return (
    <figure ref={ref} className="w-full h-full rounded-lg bg-white p-4 text-slate-600 sm:p-6 dark:bg-slate-800 dark:text-slate-300" aria-label={title}>
      <div className="mb-4 flex items-start justify-between gap-2">
        <figcaption>
          <h3 className="text-lg font-semibold text-slate-900 dark:text-white">{title}</h3>
          {rangeLabel && <p className="text-xs text-slate-500 dark:text-slate-400">{rangeLabel}</p>}
        </figcaption>
        <ChartExportButton chartRef={ref} chartName={exportName} data={data} columns={columns} />
      </div>
      {data.length === 0 ? (
        <div className="flex h-[300px] items-center justify-center rounded-md border border-dashed border-slate-200 text-sm text-slate-500 dark:border-slate-700">
          No data in this time range
        </div>
      ) : (
        <>
          <p className="sr-only">{summary}</p>
          <div aria-hidden="true">{children}</div>
        </>
      )}
    </figure>
  );
}

function range(values: number[]): string {
  if (values.length === 0) return "no data";
  return `from ${Math.min(...values).toFixed(2)} to ${Math.max(...values).toFixed(2)}`;
}

interface SeriesChartProps<T> {
  data: T[];
  /** e.g. "Last 7 days"; replaces the old hard-coded "(30 days)" titles. */
  rangeLabel?: string;
}

export function SuccessRateChart({ data, rangeLabel }: SeriesChartProps<SuccessRateDataPoint>) {
  const intraday = isIntraday(data);
  return (
    <ChartFrame
      title="Historical Success Rate"
      rangeLabel={rangeLabel}
      summary={`Success rate over ${data.length} points, ${range(data.map((d) => d.success_rate))} percent.`}
      data={data}
      columns={[
        { key: "timestamp", label: "Timestamp" },
        { key: "success_rate", label: "Success rate (%)" },
        { key: "attempts", label: "Attempts" },
      ]}
    >
      <ResponsiveContainer width="100%" height={300}>
        <LineChart data={data}>
          <CartesianGrid strokeDasharray="3 3" className={GRID_CLASS} />
          <XAxis dataKey="timestamp" tick={AXIS_TICK} tickFormatter={(v) => formatTick(v, intraday)} minTickGap={24} />
          <YAxis tick={AXIS_TICK} label={{ value: "Success Rate (%)", angle: -90, position: "insideLeft", fill: "currentColor" }} domain={[0, 100]} />
          <Tooltip
            formatter={(value) => (typeof value === "number" ? `${value.toFixed(2)}%` : value)}
            labelFormatter={formatTooltipLabel}
          />
          <Legend />
          <Line type="monotone" dataKey="success_rate" stroke="#3b82f6" dot={false} strokeWidth={2} name="Success Rate %" isAnimationActive={false} />
        </LineChart>
      </ResponsiveContainer>
    </ChartFrame>
  );
}

export function LatencyDistributionChart({ data }: { data: LatencyDataPoint[] }) {
  const chartData = data.map((item) => ({ ...item, label: `${item.latency_bucket_ms}ms` }));
  const peak = data.reduce<LatencyDataPoint | undefined>((best, d) => (!best || d.count > best.count ? d : best), undefined);
  return (
    <ChartFrame
      title="Latency Distribution"
      summary={`Payment counts across ${data.length} latency buckets${peak ? `; the most common bucket is ${peak.latency_bucket_ms} ms` : ""}.`}
      data={data}
      columns={[
        { key: "latency_bucket_ms", label: "Latency bucket (ms)" },
        { key: "count", label: "Count" },
        { key: "percentage", label: "Percentage" },
      ]}
    >
      <ResponsiveContainer width="100%" height={300}>
        <BarChart data={chartData}>
          <CartesianGrid strokeDasharray="3 3" className={GRID_CLASS} />
          <XAxis dataKey="label" tick={AXIS_TICK} />
          <YAxis tick={AXIS_TICK} label={{ value: "Payment Count", angle: -90, position: "insideLeft", fill: "currentColor" }} />
          <Tooltip formatter={(value) => (typeof value === "number" ? value.toLocaleString() : value)} />
          <Legend />
          <Bar dataKey="count" fill="#10b981" name="Count" isAnimationActive={false} />
        </BarChart>
      </ResponsiveContainer>
    </ChartFrame>
  );
}

const usdMillions = (value: unknown) => (typeof value === "number" ? `$${(value / 1_000_000).toFixed(2)}M` : String(value));

export function LiquidityTrendChart({ data, rangeLabel }: SeriesChartProps<LiquidityDataPoint>) {
  const intraday = isIntraday(data);
  return (
    <ChartFrame
      title="Liquidity Trends"
      rangeLabel={rangeLabel}
      summary={`Liquidity depth over ${data.length} points, ${range(data.map((d) => d.liquidity_usd / 1_000_000))} million USD.`}
      data={data}
      columns={[
        { key: "timestamp", label: "Timestamp" },
        { key: "liquidity_usd", label: "Liquidity (USD)" },
        { key: "volume_24h_usd", label: "24h volume (USD)" },
      ]}
    >
      <ResponsiveContainer width="100%" height={300}>
        <LineChart data={data}>
          <CartesianGrid strokeDasharray="3 3" className={GRID_CLASS} />
          <XAxis dataKey="timestamp" tick={AXIS_TICK} tickFormatter={(v) => formatTick(v, intraday)} minTickGap={24} />
          <YAxis yAxisId="left" tick={AXIS_TICK} tickFormatter={usdMillions} />
          <YAxis yAxisId="right" orientation="right" tick={AXIS_TICK} tickFormatter={usdMillions} />
          <Tooltip formatter={(value) => usdMillions(value)} labelFormatter={formatTooltipLabel} />
          <Legend />
          <Line yAxisId="left" type="monotone" dataKey="liquidity_usd" stroke="#8b5cf6" dot={false} strokeWidth={2} name="Liquidity Depth" isAnimationActive={false} />
          <Line yAxisId="right" type="monotone" dataKey="volume_24h_usd" stroke="#f59e0b" dot={false} strokeWidth={2} name="24h Volume" isAnimationActive={false} />
        </LineChart>
      </ResponsiveContainer>
    </ChartFrame>
  );
}

export function VolumeTrendChart({ data, rangeLabel }: SeriesChartProps<VolumeDataPoint>) {
  const intraday = isIntraday(data);
  const total = data.reduce((s, d) => s + (Number.isFinite(d.volume_usd) ? d.volume_usd : 0), 0);
  return (
    <ChartFrame
      title="Volume Trends"
      rangeLabel={rangeLabel}
      summary={`Volume over ${data.length} points totalling ${total.toLocaleString()} USD.`}
      data={data}
      columns={[
        { key: "timestamp", label: "Timestamp" },
        { key: "volume_usd", label: "Volume (USD)" },
      ]}
    >
      <ResponsiveContainer width="100%" height={300}>
        <BarChart data={data}>
          <CartesianGrid strokeDasharray="3 3" className={GRID_CLASS} />
          <XAxis dataKey="timestamp" tick={AXIS_TICK} tickFormatter={(v) => formatTick(v, intraday)} minTickGap={24} />
          <YAxis
            tick={AXIS_TICK}
            label={{ value: "Volume ($)", angle: -90, position: "insideLeft", fill: "currentColor" }}
            tickFormatter={(value: unknown) => `$${(Number(value || 0) / 1000).toFixed(0)}k`}
          />
          <Tooltip
            formatter={(value) => (typeof value === "number" ? `$${value.toLocaleString()}` : value)}
            labelFormatter={formatTooltipLabel}
          />
          <Legend />
          <Bar dataKey="volume_usd" fill="#f59e0b" name="Volume" isAnimationActive={false} />
        </BarChart>
      </ResponsiveContainer>
    </ChartFrame>
  );
}

export function SlippageTrendChart({ data, rangeLabel }: SeriesChartProps<SlippageDataPoint>) {
  const intraday = isIntraday(data);
  return (
    <ChartFrame
      title="Average Slippage"
      rangeLabel={rangeLabel}
      summary={`Average slippage over ${data.length} points, ${range(data.map((d) => d.average_slippage_bps))} basis points.`}
      data={data}
      columns={[
        { key: "timestamp", label: "Timestamp" },
        { key: "average_slippage_bps", label: "Average slippage (bps)" },
      ]}
    >
      <ResponsiveContainer width="100%" height={300}>
        <LineChart data={data}>
          <CartesianGrid strokeDasharray="3 3" className={GRID_CLASS} />
          <XAxis dataKey="timestamp" tick={AXIS_TICK} tickFormatter={(v) => formatTick(v, intraday)} minTickGap={24} />
          <YAxis
            tick={AXIS_TICK}
            label={{ value: "Slippage (bps)", angle: -90, position: "insideLeft", fill: "currentColor" }}
            domain={["auto", "auto"]}
          />
          <Tooltip
            formatter={(value) => (typeof value === "number" ? `${value.toFixed(2)} bps` : value)}
            labelFormatter={formatTooltipLabel}
          />
          <Legend />
          <Line type="monotone" dataKey="average_slippage_bps" stroke="#ef4444" dot={false} strokeWidth={2} name="Slippage (bps)" isAnimationActive={false} />
        </LineChart>
      </ResponsiveContainer>
    </ChartFrame>
  );
}
