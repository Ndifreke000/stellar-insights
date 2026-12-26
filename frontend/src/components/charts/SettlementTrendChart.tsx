"use client";

import React from "react";
import {
  ResponsiveContainer,
  LineChart,
  Line,
  XAxis,
  YAxis,
  Tooltip,
  Legend,
  CartesianGrid,
  TooltipValueType,
} from "recharts";

export interface SettlementTrendDatum {
  bucket: string;
  p50: number;
  p95: number;
  p99: number;
}

function formatMs(ms: number): string {
  if (ms >= 1000) return `${(ms / 1000).toFixed(1)}s`;
  return `${ms.toFixed(0)}ms`;
}

/** p50/p95/p99 settlement latency over time. */
export function SettlementTrendChart({ data }: { data: SettlementTrendDatum[] }) {
  const chartData = data;
  return (
    <ResponsiveContainer width="100%" height={280}>
      <LineChart data={chartData} margin={{ top: 4, right: 12, bottom: 4, left: 0 }}>
        <CartesianGrid strokeDasharray="3 3" stroke="rgba(255,255,255,0.05)" />
        <XAxis
          dataKey="bucket"
          tick={{ fontSize: 9, fontFamily: "monospace", fill: "#64748b" }}
          interval="preserveStartEnd"
        />
        <YAxis
          tick={{ fontSize: 9, fontFamily: "monospace", fill: "#64748b" }}
          tickFormatter={(v) => formatMs(v)}
        />
        <Tooltip
          contentStyle={{
            background: "rgba(15,23,42,0.9)",
            border: "1px solid rgba(255,255,255,0.1)",
            borderRadius: 8,
            fontSize: 10,
            fontFamily: "monospace",
          }}
          formatter={(v?: TooltipValueType) => [formatMs(typeof v === 'number' ? v : Number(v ?? 0)), ""]}
        />
        <Legend
          wrapperStyle={{ fontSize: 10, fontFamily: "monospace" }}
        />
        <Line
          type="monotone"
          dataKey="p50"
          stroke="#22c55e"
          strokeWidth={2}
          dot={false}
          name="p50"
        />
        <Line
          type="monotone"
          dataKey="p95"
          stroke="#f97316"
          strokeWidth={2}
          dot={false}
          name="p95"
        />
        <Line
          type="monotone"
          dataKey="p99"
          stroke="#ef4444"
          strokeWidth={2}
          dot={false}
          name="p99"
        />
      </LineChart>
    </ResponsiveContainer>
  );
}
