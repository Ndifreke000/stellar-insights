'use client';

import { useRef } from 'react';
import {
  LineChart,
  Line,
  XAxis,
  YAxis,
  CartesianGrid,
  Tooltip,
  ResponsiveContainer,
  TooltipValueType,
} from 'recharts';
import { LiquidityDataPoint } from '@/lib/analytics-api';
import { ChartExportButton } from './ChartExportButton';

interface LiquidityChartProps {
  data: LiquidityDataPoint[];
}

export function LiquidityChart({ data }: LiquidityChartProps) {
  const chartRef = useRef<HTMLDivElement>(null);
  
  // Group data by corridor for better visualization
  const corridorData = new Map<
    string,
    { timestamp: string; liquidity_usd: number }[]
  >();

  data.forEach((point) => {
    if (!corridorData.has(point.corridor_key)) {
      corridorData.set(point.corridor_key, []);
    }
    corridorData.get(point.corridor_key)!.push({
      timestamp: point.timestamp,
      liquidity_usd: point.liquidity_usd,
    });
  });

  // Use aggregated data or show just top corridor for clarity
  const aggregatedData = new Map<string, number>();
  data.forEach((point) => {
    const timestamp = point.timestamp.split('T')[0]; // Date only
    const current = aggregatedData.get(timestamp) || 0;
    aggregatedData.set(timestamp, current + point.liquidity_usd);
  });

  const chartData = Array.from(aggregatedData.entries())
    .map(([timestamp, liquidity]) => ({
      timestamp: new Date(timestamp).toLocaleDateString('en-US', {
        month: 'short',
        day: 'numeric',
      }),
      liquidity_usd: Math.round(liquidity),
    }))
    .sort((a, b) => new Date(a.timestamp).getTime() - new Date(b.timestamp).getTime());

  const formatCurrency = (value: number) => {
    return new Intl.NumberFormat('en-US', {
      style: 'currency',
      currency: 'USD',
      notation: 'compact',
      maximumFractionDigits: 1,
    }).format(value);
  };

  const chartSummary =
    chartData.length > 0
      ? `Liquidity over time chart with ${chartData.length} data points. Latest global depth: ${formatCurrency(
          chartData[chartData.length - 1].liquidity_usd
        )} on ${chartData[chartData.length - 1].timestamp}.`
      : 'Liquidity over time chart with no data available.';

  return (
    <div ref={chartRef} className="glass-card rounded-2xl p-6 border border-border/50">
      <div className="flex items-start justify-between mb-2">
        <div className="flex-1">
          <div className="text-[10px] font-mono text-accent uppercase tracking-[0.2em] mb-2">Market Velocity // 05.A</div>
          <h2 className="text-xl font-black tracking-tighter uppercase italic mb-2">
            Liquidity Over Time
          </h2>
          <p className="text-[10px] font-mono text-muted-foreground uppercase tracking-wider mb-8">
            Global Depth Index across verified corridors
          </p>
        </div>
        <ChartExportButton chartRef={chartRef} chartName="Liquidity Over Time" />
      </div>

      <div
        className="h-[350px] w-full"
        role="img"
        aria-label={chartSummary}
        tabIndex={0}
      >
        <ResponsiveContainer width="100%" height="100%">
          <LineChart data={chartData}>
            <CartesianGrid strokeDasharray="3 3" stroke="rgba(255,255,255,0.05)" vertical={false} />
            <XAxis
              dataKey="timestamp"
              stroke="rgba(255,255,255,0.3)"
              tick={{ fontSize: 10, fontFamily: 'monospace' }}
              axisLine={false}
              tickLine={false}
              dy={10}
            />
            <YAxis
              stroke="rgba(255,255,255,0.3)"
              tickFormatter={formatCurrency}
              tick={{ fontSize: 10, fontFamily: 'monospace' }}
              axisLine={false}
              tickLine={false}
              dx={-10}
            />
            <Tooltip
              contentStyle={{
                backgroundColor: 'rgba(15, 23, 42, 0.9)',
                border: '1px solid rgba(255, 255, 255, 0.1)',
                borderRadius: '12px',
                backdropFilter: 'blur(12px)',
                fontSize: '10px',
                fontFamily: 'monospace',
                textTransform: 'uppercase'
              }}
              itemStyle={{ color: '#6366f1', fontWeight: 'bold' }}
              labelStyle={{ color: '#94a3b8', marginBottom: '4px' }}
              formatter={(value?: TooltipValueType): [string, string] => [
                formatCurrency(typeof value === 'number' ? value : Number(value ?? 0)),
                'GLOBAL_DEPTH',
              ]}
            />
            <Line
              type="monotone"
              dataKey="liquidity_usd"
              stroke="#6366f1"
              strokeWidth={3}
              dot={false}
              activeDot={{ r: 4, fill: '#6366f1', stroke: '#fff', strokeWidth: 2 }}
              name="Liquidity"
            />
          </LineChart>
        </ResponsiveContainer>
      </div>

      <table className="sr-only">
        <caption>Liquidity Over Time data</caption>
        <thead>
          <tr>
            <th scope="col">Date</th>
            <th scope="col">Global Depth (USD)</th>
          </tr>
        </thead>
        <tbody>
          {chartData.map((point) => (
            <tr key={point.timestamp}>
              <td>{point.timestamp}</td>
              <td>{formatCurrency(point.liquidity_usd)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
