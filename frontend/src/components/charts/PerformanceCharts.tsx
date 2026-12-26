"use client";

import React from "react";
import {
  BarChart,
  Bar,
  LineChart,
  Line,
  XAxis,
  YAxis,
  Tooltip,
  ResponsiveContainer,
  CartesianGrid,
  TooltipValueType,
} from "recharts";

export interface ApiLatencyEntry {
  endpoint: string;
  latency: number;
}

export interface ErrorTimelineEntry {
  time: string;
  count: number;
}

/** Average latency per API endpoint (horizontal bars). */
export function ApiLatencyChart({ data }: { data: ApiLatencyEntry[] }) {
  return (
    <ResponsiveContainer width="100%" height={220}>
      <BarChart data={data} layout="vertical" margin={{ left: 16, right: 16 }}>
        <CartesianGrid strokeDasharray="3 3" stroke="rgba(255,255,255,0.05)" />
        <XAxis type="number" unit="ms" tick={{ fontSize: 11 }} />
        <YAxis type="category" dataKey="endpoint" tick={{ fontSize: 11 }} width={140} />
        <Tooltip formatter={(v?: TooltipValueType): [string, string] => [`${typeof v === 'number' ? v : Number(v ?? 0)}ms`, "Avg latency"]} />
        <Bar dataKey="latency" fill="rgb(99,102,241)" radius={[0, 4, 4, 0]} />
      </BarChart>
    </ResponsiveContainer>
  );
}

/** Errors per minute bucket. */
export function ErrorTimelineChart({ data }: { data: ErrorTimelineEntry[] }) {
  return (
    <ResponsiveContainer width="100%" height={180}>
      <LineChart data={data}>
        <CartesianGrid strokeDasharray="3 3" stroke="rgba(255,255,255,0.05)" />
        <XAxis dataKey="time" tick={{ fontSize: 11 }} />
        <YAxis allowDecimals={false} tick={{ fontSize: 11 }} />
        <Tooltip />
        <Line type="monotone" dataKey="count" stroke="rgb(239,68,68)" dot={false} strokeWidth={2} />
      </LineChart>
    </ResponsiveContainer>
  );
}
