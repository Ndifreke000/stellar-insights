"use client";

import { useState, Suspense } from "react";
import { useParams } from "next/navigation";
import {
  TrendingUp,
  TrendingDown,
  Zap,
  Droplets,
  CheckCircle2,
  AlertCircle,
  BarChart3,
  ChevronRight,
  Home,
  Bell,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { CorridorMetrics } from "@/lib/api/corridors";
import { formatLatency } from "@/lib/corridor-metrics";
import { ObservedDataNotice } from "@/components/corridors/ObservedDataError";
import { useCorridorDetail, useRealtimeCacheSync } from "@/lib/react-query/queries";
import { logger } from "@/lib/logger";
import { WebSocketStatus } from "@/components/WebSocketStatus";
import { useRealtimeCorridors } from "@/hooks/useRealtimeCorridors";
import { Link } from "@/i18n/navigation";
import { Skeleton, SkeletonText, SkeletonCard } from "@/components/ui/Skeleton";
import { BackButton } from "@/components/ui/BackButton";
import { CorridorRecentFailures } from "@/components/corridors/CorridorRecentFailures";
import { SubscribeCorridorAlertModal } from "@/components/corridors/SubscribeCorridorAlertModal";
import { CorridorRangeBar, PeriodComparison } from "@/components/corridors/CorridorRangeExplorer";
import { useCorridorRangeView } from "@/hooks/useCorridorRangeView";
import { RANGE_LABEL } from "@/lib/time-series";
import { CorridorInsightsPanel } from "@/components/corridors/CorridorInsightsPanel";
import { insightWindowFor } from "@/lib/api/corridor-insights";
import dynamic from "next/dynamic";
import { SkeletonChart } from "@/components/ui/Skeleton";

// recharts-based charts load as their own chunk (route-level code splitting).
const SuccessRateChart = dynamic(
  () => import("@/components/corridor-charts").then((m) => m.SuccessRateChart),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);
const LatencyDistributionChart = dynamic(
  () => import("@/components/corridor-charts").then((m) => m.LatencyDistributionChart),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);
const LiquidityTrendChart = dynamic(
  () => import("@/components/corridor-charts").then((m) => m.LiquidityTrendChart),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);
const VolumeTrendChart = dynamic(
  () => import("@/components/corridor-charts").then((m) => m.VolumeTrendChart),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);
const SlippageTrendChart = dynamic(
  () => import("@/components/corridor-charts").then((m) => m.SlippageTrendChart),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);

function CorridorDetailContent() {
  const params = useParams();
  const corridorPair = params.pair as string;

  const [lastUpdate, setLastUpdate] = useState<Date>(new Date());
  const [isAlertModalOpen, setIsAlertModalOpen] = useState(false);
  const cacheSync = useRealtimeCacheSync();

  const detailQuery = useCorridorDetail(corridorPair);
  const data = detailQuery.data ?? null;
  const loading = detailQuery.isPending && !detailQuery.isError;
  const rangeView = useCorridorRangeView(data);

  const {
    isConnected,
    isConnecting,
    connectionAttempts,
    healthAlerts,
    recentPayments,
    reconnect,
  } = useRealtimeCorridors({
    corridorKeys: corridorPair ? [corridorPair] : [],
    enablePaymentStream: true,
    onCorridorUpdate: (update) => {
      logger.debug("Received real-time corridor update:", update as unknown as Record<string, unknown>);
      setLastUpdate(new Date());
      // Patches the cached corridor so every view of it updates together.
      cacheSync.onCorridorUpdate(update);
    },
    onHealthAlert: (alert) => {
      logger.debug("Health alert for corridor:", alert as unknown as Record<string, unknown>);
    },
    onNewPayment: (payment) => {
      logger.debug("New payment in corridor:", payment as unknown as Record<string, unknown>);
    },
  });

  if (loading) {
    return (
      <>
        <div className="p-4 sm:p-6 lg:p-8 max-w-7xl mx-auto">
          <div className="mb-6">
            <Skeleton className="h-8 w-48 mb-4" />
            <SkeletonText lines={2} className="max-w-2xl" />
          </div>
          <div className="grid grid-cols-1 md:grid-cols-2 lg:grid-cols-4 gap-6 mb-8">
            <SkeletonCard />
            <SkeletonCard />
            <SkeletonCard />
            <SkeletonCard />
          </div>
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
            <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-6">
              <Skeleton className="h-6 w-40 mb-4" />
              <Skeleton className="h-64 w-full" />
            </div>
            <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-6">
              <Skeleton className="h-6 w-40 mb-4" />
              <Skeleton className="h-64 w-full" />
            </div>
          </div>
        </div>
      </>
    );
  }

  if (!data) {
    return (
      <>
        <div className="p-4 sm:p-6 lg:p-8 max-w-7xl mx-auto">
          <BackButton fallbackHref="/corridors" label="Back to Corridors" className="flex items-center gap-2 text-blue-600 dark:text-link-primary hover:text-blue-700 dark:hover:text-blue-300 transition-colors font-medium mb-6 group" />
          <ObservedDataNotice
            message={`Corridor ${corridorPair} is unavailable. Retry the request, or check the status page.`}
            onRetry={() => {
              void detailQuery.refetch();
            }}
            retrying={detailQuery.isFetching}
          />
        </div>
      </>
    );
  }

  const corridor = data.corridor;
  const healthColor =
    corridor.health_score >= 90
      ? "text-green-500"
      : corridor.health_score >= 75
        ? "text-yellow-500"
        : "text-red-500";

  const trendIcon =
    corridor.liquidity_trend === "increasing" ? (
      <TrendingUp className="w-5 h-5 text-green-500" />
    ) : corridor.liquidity_trend === "decreasing" ? (
      <TrendingDown className="w-5 h-5 text-red-500" />
    ) : (
      <TrendingUp className="w-5 h-5 text-muted-foreground" />
    );

  return (
    <>
      <div className="p-4 sm:p-6 lg:p-8 max-w-7xl mx-auto">
        <nav className="flex items-center gap-2 text-sm text-muted-foreground dark:text-muted-foreground mb-6 overflow-x-auto whitespace-nowrap pb-2">
          <Link
            href="/dashboard"
            className="flex items-center gap-1 hover:text-blue-600 dark:hover:text-link-primary transition-colors"
          >
            <Home className="w-4 h-4" />
            Dashboard
          </Link>
          <ChevronRight className="w-4 h-4 text-muted-foreground shrink-0" />
          <Link
            href="/corridors"
            className="hover:text-blue-600 dark:hover:text-link-primary transition-colors"
          >
            Corridors
          </Link>
          <ChevronRight className="w-4 h-4 text-muted-foreground shrink-0" />
          <span className="font-semibold text-gray-900 dark:text-white">
            {corridor.source_asset} → {corridor.destination_asset}
          </span>
        </nav>

        <div className="mb-8">
          <BackButton fallbackHref="/corridors" label="Back to Corridors" className="flex items-center gap-2 text-blue-600 dark:text-link-primary hover:text-blue-700 dark:hover:text-blue-300 transition-colors font-medium mb-4 group" />
          <div className="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-4">
            <div className="min-w-0">
              <h1 className="text-3xl font-bold text-gray-900 dark:text-white">
                {corridor.source_asset} → {corridor.destination_asset}
              </h1>
              <p className="text-muted-foreground dark:text-muted-foreground mt-1 text-sm font-mono">
                Pair: {corridorPair}
              </p>
            </div>
            <div className="flex items-center gap-3">
              <Button
                variant="outline"
                size="sm"
                onClick={() => setIsAlertModalOpen(true)}
                className="flex items-center gap-1.5 text-xs font-medium"
              >
                <Bell className="w-3.5 h-3.5 text-blue-500" />
                Subscribe to Alerts
              </Button>
              <WebSocketStatus
                isConnected={isConnected}
                isConnecting={isConnecting}
                connectionAttempts={connectionAttempts}
                onReconnect={reconnect}
                className="mr-2"
              />
              <div className="bg-gray-50 dark:bg-slate-800 p-4 rounded-xl border border-gray-200 dark:border-slate-700">
                <div className="text-right">
                  <div className={`text-3xl font-bold ${healthColor}`}>
                    {corridor.health_score.toFixed(1)}
                  </div>
                  <p className="text-muted-foreground dark:text-muted-foreground text-xs font-medium uppercase tracking-wider">
                    Health Score
                  </p>
                </div>
              </div>
            </div>
          </div>
        </div>

        {healthAlerts.length > 0 && (
          <div className="mb-8">
            <h2 className="text-xl font-bold mb-4 flex items-center gap-2">
              <AlertCircle className="w-5 h-5 text-amber-500" />
              Recent Alerts
            </h2>
            <div className="space-y-2">
              {healthAlerts.slice(0, 3).map((alert, index) => (
                <div
                  key={index}
                  className={`p-3 rounded-lg border ${
                    alert.severity === "critical"
                      ? "bg-red-50 border-red-200 text-red-800"
                      : alert.severity === "error"
                        ? "bg-red-50 border-red-200 text-red-700"
                        : alert.severity === "warning"
                          ? "bg-yellow-50 border-yellow-200 text-yellow-800"
                          : "bg-blue-50 border-blue-200 text-blue-800"
                  }`}
                >
                  <div className="flex justify-between items-start">
                    <p className="text-sm font-medium">{alert.message}</p>
                    <span className="text-xs opacity-75">
                      {new Date(alert.timestamp).toLocaleTimeString()}
                    </span>
                  </div>
                </div>
              ))}
            </div>
          </div>
        )}

        {recentPayments.length > 0 && (
          <div className="mb-8">
            <h2 className="text-xl font-bold mb-4 flex items-center gap-2">
              <Zap className="w-5 h-5 text-green-500" />
              Live Payment Stream
            </h2>
            <div className="bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 rounded-lg overflow-hidden">
              <div className="max-h-48 overflow-y-auto">
                {recentPayments.slice(0, 10).map((payment, index) => (
                  <div
                    key={index}
                    className="flex justify-between items-center p-3 border-b border-gray-100 dark:border-slate-700 last:border-b-0"
                  >
                    <div className="flex items-center gap-3">
                      <div
                        className={`w-2 h-2 rounded-full ${payment.successful ? "bg-green-500" : "bg-red-500"}`}
                      />
                      <span className="text-sm font-mono">
                        ${payment.amount.toFixed(2)}
                      </span>
                    </div>
                    <span className="text-xs text-muted-foreground">
                      {new Date(payment.timestamp).toLocaleTimeString()}
                    </span>
                  </div>
                ))}
              </div>
            </div>
          </div>
        )}

        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-6 mb-8">
          <div className="bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 rounded-lg p-6 hover:border-blue-500 transition-colors">
            <div className="flex items-center justify-between mb-4">
              <span className="text-muted-foreground dark:text-muted-foreground text-sm font-medium">
                Success Rate
              </span>
              <CheckCircle2 className="w-5 h-5 text-green-500" />
            </div>
            <div className="text-3xl font-bold text-green-500">
              {corridor.success_rate.toFixed(1)}%
            </div>
            <p className="text-muted-foreground dark:text-muted-foreground text-xs mt-2">
              {corridor.successful_payments} of {corridor.total_attempts}
            </p>
          </div>

          <div className="bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 rounded-lg p-6 hover:border-blue-500 transition-colors">
            <div className="flex items-center justify-between mb-4">
              <span className="text-muted-foreground dark:text-muted-foreground text-sm font-medium">
                Failed Payments
              </span>
              <AlertCircle className="w-5 h-5 text-blue-500" />
            </div>
            <div className="text-3xl font-bold text-blue-500">
              {corridor.failed_payments.toLocaleString()}
            </div>
            <p className="text-muted-foreground dark:text-muted-foreground text-xs mt-2">
              Settlement time: {formatLatency(corridor.average_latency_ms).toLowerCase()}
            </p>
          </div>

          <div className="bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 rounded-lg p-6 hover:border-blue-500 transition-colors">
            <div className="flex items-center justify-between mb-4">
              <span className="text-muted-foreground dark:text-muted-foreground text-sm font-medium">
                Liquidity Depth
              </span>
              <Droplets className="w-5 h-5 text-purple-500" />
            </div>
            <div className="text-3xl font-bold text-purple-500">
              ${(corridor.liquidity_depth_usd / 1000000).toFixed(2)}M
            </div>
            <div className="flex items-center gap-2 mt-2">
              {trendIcon}
              <p className="text-muted-foreground dark:text-muted-foreground text-xs capitalize">
                {corridor.liquidity_trend}
              </p>
            </div>
          </div>

          <div className="bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 rounded-lg p-6 hover:border-blue-500 transition-colors">
            <div className="flex items-center justify-between mb-4">
              <span className="text-muted-foreground dark:text-muted-foreground text-sm font-medium">
                24h Volume
              </span>
              <Zap className="w-5 h-5 text-amber-500" />
            </div>
            <div className="text-3xl font-bold text-amber-500">
              ${(corridor.liquidity_volume_24h_usd / 1000000).toFixed(2)}M
            </div>
            <p className="text-muted-foreground dark:text-muted-foreground text-xs mt-2">
              {new Date(corridor.last_updated).toLocaleTimeString()}
            </p>
          </div>
        </div>

        <CorridorRangeBar
          range={rangeView.range}
          compare={rangeView.compare}
          onRangeChange={rangeView.setRange}
          onCompareChange={rangeView.setCompare}
        />

        {rangeView.compare && rangeView.sliced && (
          <PeriodComparison metrics={rangeView.sliced.metrics} range={rangeView.range} />
        )}

        <CorridorInsightsPanel corridorKey={corridorPair} window={insightWindowFor(rangeView.range)} />

        <div className="grid grid-cols-1 lg:grid-cols-2 gap-6 mb-8">
          <div className="border border-gray-200 dark:border-slate-700 rounded-lg shadow-sm overflow-hidden">
            <SuccessRateChart data={rangeView.sliced?.successRate ?? []} rangeLabel={RANGE_LABEL[rangeView.range]} />
          </div>
          <div className="border border-gray-200 dark:border-slate-700 rounded-lg shadow-sm overflow-hidden">
            <VolumeTrendChart data={rangeView.sliced?.volume ?? []} rangeLabel={RANGE_LABEL[rangeView.range]} />
          </div>
          {/* The backend does not measure these yet; show each chart only when it has data. */}
          {(data.historical_slippage?.length ?? 0) > 0 && (
            <div className="border border-gray-200 dark:border-slate-700 rounded-lg shadow-sm overflow-hidden">
              <SlippageTrendChart data={rangeView.sliced?.slippage ?? []} rangeLabel={RANGE_LABEL[rangeView.range]} />
            </div>
          )}
          {data.latency_distribution.length > 0 && (
            <div className="border border-gray-200 dark:border-slate-700 rounded-lg shadow-sm overflow-hidden">
              <LatencyDistributionChart data={data.latency_distribution} />
            </div>
          )}
          {data.liquidity_trends.length > 0 && (
            <div className="border border-gray-200 dark:border-slate-700 rounded-lg shadow-sm overflow-hidden lg:col-span-2">
              <LiquidityTrendChart data={rangeView.sliced?.liquidity ?? []} rangeLabel={RANGE_LABEL[rangeView.range]} />
            </div>
          )}
        </div>

        <CorridorRecentFailures corridorKey={corridorPair} />

        {data.related_corridors && data.related_corridors.length > 0 && (
          <div className="mt-8">
            <h2 className="text-2xl font-bold mb-6 flex items-center gap-3">
              <BarChart3 className="w-6 h-6 text-blue-500" />
              Related Corridors
            </h2>
            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-4">
              {data.related_corridors.map((related: CorridorMetrics) => (
                <Link
                  key={related.id}
                  href={`/corridors/${related.id}`}
                  className="bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 rounded-lg p-4 hover:border-blue-500 hover:shadow-lg transition-all duration-200 transform hover:-translate-y-1 text-left cursor-pointer"
                >
                  <div className="flex justify-between items-start mb-3 gap-2">
                    <div className="min-w-0">
                      <h3 className="font-semibold text-gray-900 dark:text-white">
                        {related.source_asset} → {related.destination_asset}
                      </h3>
                      <p className="text-muted-foreground dark:text-muted-foreground text-xs truncate">
                        {related.id}
                      </p>
                    </div>
                    <span className="text-green-600 dark:text-green-400 text-sm font-bold shrink-0">
                      {related.success_rate.toFixed(1)}%
                    </span>
                  </div>
                  <div className="grid grid-cols-2 gap-2 text-sm">
                    <div>
                      <p className="text-muted-foreground dark:text-muted-foreground text-xs">
                        Health
                      </p>
                      <p className="font-semibold text-gray-900 dark:text-white">
                        {related.health_score.toFixed(0)}
                      </p>
                    </div>
                    <div>
                      <p className="text-muted-foreground dark:text-muted-foreground text-xs">
                        Liquidity
                      </p>
                      <p className="font-semibold text-gray-900 dark:text-white">
                        ${(related.liquidity_depth_usd / 1000000).toFixed(1)}M
                      </p>
                    </div>
                  </div>
                </Link>
              ))}
            </div>
          </div>
        )}

        <div className="mt-8 p-4 bg-gray-50 dark:bg-slate-800 border border-gray-200 dark:border-slate-700 rounded-lg text-gray-600 dark:text-gray-400 text-sm">
          <p>Last updated: {lastUpdate.toLocaleString()}</p>
          <p className="mt-2 text-xs">
            Figures come from the most recent payments on the network, refreshed
            every 5 minutes. Live updates arrive over WebSocket.
          </p>
        </div>

        <SubscribeCorridorAlertModal
          corridorKey={corridorPair}
          isOpen={isAlertModalOpen}
          onClose={() => setIsAlertModalOpen(false)}
        />
      </div>
    </>
  );
}
export default function CorridorDetailPage() {
  // The range explorer reads ?range=&compare= through useSearchParams,
  // which needs a Suspense boundary for static rendering.
  return (
    <Suspense fallback={null}>
      <CorridorDetailContent />
    </Suspense>
  );
}
