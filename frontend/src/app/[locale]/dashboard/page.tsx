"use client";

import React, { useEffect, useState, useCallback } from "react";
import { useTranslations, useLocale } from "next-intl";
import { MetricCard } from "@/components/dashboard/MetricCard";
import { CorridorHealth } from "@/components/dashboard/CorridorHealth";
import { LiquidityChart } from "@/components/dashboard/LiquidityChart";
import { TopAssetsTable } from "@/components/dashboard/TopAssetsTable";
import { SettlementSpeedChart } from "@/components/dashboard/SettlementSpeedChart";
import { WebSocketStatus } from "@/components/WebSocketStatus";
import { DataRefreshIndicator } from "@/components/DataRefreshIndicator";
import { useRealtimeCorridors, type CorridorUpdate, type HealthAlert } from "@/hooks/useRealtimeCorridors";
import { useRealtimeAnchors, type AnchorUpdate } from "@/hooks/useRealtimeAnchors";
import { useDataRefresh } from "@/hooks/useDataRefresh";
import { logger } from "@/lib/logger";
import { BookmarksDashboardWidget } from "@/components/BookmarksDashboardWidget";
import {
  Skeleton,
  SkeletonChart,
  SkeletonCorridorCard,
  SkeletonTable
} from "@/components/ui/Skeleton";
import {
  WidgetProvider,
  WidgetGrid,
  WidgetCustomizer,
  CustomiseButton,
  type WidgetDefinition,
} from "@/components/DashboardWidgets";
import { LivePaymentsWidget } from "@/components/dashboard/widgets/LivePaymentsWidget";
import { AnomaliesWidget } from "@/components/dashboard/widgets/AnomaliesWidget";
import { applyCorridorUpdate } from "@/lib/dashboard-realtime";
import { useDashboardLayoutSync, type SyncStatus } from "@/hooks/useDashboardLayoutSync";

const LAYOUT_STORAGE_KEY = "dashboard_widget_layout";

const SYNC_LABEL: Record<SyncStatus, string> = {
  local: "Layout saved on this device",
  loading: "Loading your layout…",
  synced: "Layout synced to your account",
  saving: "Saving layout…",
  error: "Layout sync failed; saved on this device",
};

interface CorridorData {
  id: string;
  name: string;
  status: "optimal" | "degraded" | "down";
  uptime: number;
  volume24h: number;
}

interface LiquidityData {
  date: string;
  value: number;
}

interface AssetData {
  symbol: string;
  name: string;
  volume24h: number;
  price: number;
  change24h: number;
}

interface SettlementData {
  time: string;
  speed: number;
}

interface DashboardData {
  kpi: {
    successRate: {
      value: number;
      trend: number | null;
      trendDirection: "up" | "down" | "flat" | null;
    };
    activeCorridors: {
      value: number;
      trend: number | null;
      trendDirection: "up" | "down" | "flat" | null;
    };
    liquidityDepth: {
      value: number;
      trend: number | null;
      trendDirection: "up" | "down" | "flat" | null;
    };
    settlementSpeed: {
      value: number;
      trend: number | null;
      trendDirection: "up" | "down" | "flat" | null;
    };
  };
  corridors: CorridorData[];
  liquidity: LiquidityData[];
  assets: AssetData[];
  settlement: SettlementData[];
}

export default function DashboardPage() {
  const t = useTranslations("dashboard");
  const locale = useLocale();
  const [data, setData] = useState<DashboardData | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  // ── Data refresh hook (auto-refresh every 30 s + manual trigger) ──────────
  const fetchDashboard = useCallback(async () => {
    const response = await fetch("/api/dashboard");
    if (!response.ok) throw new Error(t("failedToFetch"));
    const result = await response.json();
    setData(result);
  }, [t]);

  const {
    lastUpdated,
    secondsUntilRefresh,
    isRefreshing,
    triggerRefresh,
    markUpdated,
  } = useDataRefresh({
    refreshIntervalMs: 30_000,
    onRefresh: fetchDashboard,
  });

  // ── WebSocket connections for real-time updates ─────────────────────────
  const onCorridorUpdate = useCallback((update: CorridorUpdate) => {
    logger.debug("Received corridor update:", { update: JSON.stringify(update) });
    markUpdated();
    setData((prevData) => applyCorridorUpdate(prevData, update));
  }, [markUpdated]);

  const onHealthAlert = useCallback((alert: HealthAlert) => {
    logger.debug("Health alert:", { alert: JSON.stringify(alert) });
  }, []);

  const {
    isConnected: corridorsConnected,
    isConnecting: corridorsConnecting,
    connectionAttempts: corridorAttempts,
    reconnect: reconnectCorridors,
    recentPayments,
  } = useRealtimeCorridors({
    enablePaymentStream: true,
    onCorridorUpdate,
    onHealthAlert,
  });

  const onAnchorUpdate = useCallback((update: AnchorUpdate) => {
    logger.debug("Received anchor update:", { update: JSON.stringify(update) });
    markUpdated();
  }, [markUpdated]);

  const { isConnected: anchorsConnected, reconnect: reconnectAnchors } =
    useRealtimeAnchors({
      onAnchorUpdate,
    });

  // Initial load on mount
  useEffect(() => {
    (async () => {
      try {
        await fetchDashboard();
      } catch (err) {
        const isNetworkError =
          err instanceof TypeError &&
          (err.message.includes("Failed to fetch") ||
            err.message.includes("fetch is not defined") ||
            err.message.includes("Network request failed"));
        const errorMessage =
          err instanceof Error ? err.message : "An error occurred";
        setError(errorMessage);
        if (!isNetworkError) logger.error("Dashboard API error:", err);
      } finally {
        setLoading(false);
      }
    })();
  }, [fetchDashboard]);

  const [customizerOpen, setCustomizerOpen] = useState(false);
  const layoutSync = useDashboardLayoutSync(LAYOUT_STORAGE_KEY);

  if (loading) {
    return (
      <div className="space-y-8">
        <div className="flex flex-col md:flex-row md:items-end justify-between gap-4 border-b border-border/50 pb-6">
          <div className="space-y-2">
            <Skeleton className="h-4 w-24" />
            <Skeleton className="h-10 w-64" />
          </div>
          <div className="flex items-center gap-2">
            <Skeleton className="h-8 w-32" />
            <Skeleton className="h-8 w-40" />
          </div>
        </div>

        <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
          {[...Array(4)].map((_, i) => (
            <Skeleton className="h-32 w-full rounded-2xl" key={i} />
          ))}
        </div>

        <div className="grid gap-6 md:grid-cols-2 lg:grid-cols-12">
          <div className="lg:col-span-8 space-y-6">
            <SkeletonChart height={300} />
            <SkeletonTable rows={5} />
          </div>
          <div className="lg:col-span-4 space-y-6">
            <SkeletonCorridorCard />
            <SkeletonChart height={300} />
          </div>
        </div>
      </div>
    );
  }

  if (error) {
    return (
      <div className="flex h-[80vh] items-center justify-center">
        <div className="px-6 py-4 glass border-red-500/50 text-red-500 font-mono text-sm uppercase tracking-widest">
          {t("error")}: {error}
        </div>
      </div>
    );
  }

  if (!data) return null;

  const formatVolume = (val: number) => {
    return new Intl.NumberFormat(locale, {
      style: "currency",
      currency: "USD",
      notation: "compact",
      maximumFractionDigits: 1,
    }).format(val);
  };

  // ── Widget definitions (#2109) ───────────────────────────────────────────
  const WIDGET_DEFS: WidgetDefinition[] = [
    { id: "liquidity-chart", title: "Liquidity Chart", description: "24-hour liquidity flow across corridors.", defaultSize: "lg", minH: "min-h-[300px]", defaultVisible: true },
    { id: "assets-table", title: "Top Assets", description: "Top performing assets by volume.", defaultSize: "lg", minH: "min-h-[300px]", defaultVisible: true },
    { id: "corridor-health", title: "Corridor Health", description: "Real-time status for active corridors.", defaultSize: "sm", minH: "min-h-[300px]", defaultVisible: true },
    { id: "settlement-speed", title: "Settlement Speed", description: "Average payment settlement times.", defaultSize: "sm", minH: "min-h-[300px]", defaultVisible: true },
    { id: "anomalies", title: "Anomalies", description: "Unusual volume, failure and latency moves across corridors.", defaultSize: "md", minH: "min-h-[300px]", defaultVisible: true },
    { id: "live-payments", title: "Live Payments", description: "Payments streaming in over the WebSocket.", defaultSize: "md", minH: "min-h-[300px]", defaultVisible: true },
  ];

  const renderWidget = (id: string) => {
    switch (id) {
      case "liquidity-chart":
        return (
          <div className="glass-card rounded-2xl p-1 h-full transition-all duration-300 flex flex-col">
            {data.liquidity.length > 0 ? (
              <LiquidityChart data={data.liquidity} />
            ) : (
              <div className="flex-1 flex items-center justify-center text-muted-foreground font-mono text-xs uppercase tracking-widest">
                {t("waitingLiquidity")}
              </div>
            )}
          </div>
        );
      case "assets-table":
        return (
          <div className="glass-card rounded-2xl p-1 h-full transition-all duration-300 flex flex-col">
            {data.assets.length > 0 ? (
              <TopAssetsTable assets={data.assets} />
            ) : (
              <div className="flex-1 flex items-center justify-center text-muted-foreground font-mono text-xs uppercase tracking-widest">
                {t("waitingAsset")}
              </div>
            )}
          </div>
        );
      case "corridor-health":
        return (
          <div className="glass-card rounded-2xl p-1 h-full transition-all duration-300 flex flex-col">
            {data.corridors.length > 0 ? (
              <CorridorHealth corridors={data.corridors} />
            ) : (
              <div className="flex-1 flex items-center justify-center text-muted-foreground font-mono text-xs uppercase tracking-widest">
                {t("waitingCorridor")}
              </div>
            )}
          </div>
        );
      case "settlement-speed":
        return (
          <div className="glass-card rounded-2xl p-1 h-full transition-all duration-300 flex flex-col">
            {data.settlement.length > 0 ? (
              <SettlementSpeedChart data={data.settlement} />
            ) : (
              <div className="flex-1 flex items-center justify-center text-muted-foreground font-mono text-xs uppercase tracking-widest">
                {t("waitingSettlement")}
              </div>
            )}
          </div>
        );
      case "anomalies":
        return <AnomaliesWidget />;
      case "live-payments":
        return <LivePaymentsWidget payments={recentPayments} connected={corridorsConnected} />;
      default:
        return null;
    }
  };

  return (
    <WidgetProvider
      definitions={WIDGET_DEFS}
      storageKey={LAYOUT_STORAGE_KEY}
      remoteLayout={layoutSync.remoteLayout}
      onLayoutChange={layoutSync.onLayoutChange}
    >
      <div className="space-y-8 animate-in fade-in slide-in-from-bottom-4 duration-700">
        <div className="flex flex-col md:flex-row md:items-end justify-between gap-4 border-b border-border/50 pb-6">
          <div>
            <div className="text-[10px] font-mono text-accent uppercase tracking-[0.2em] mb-2">
              {t("intelligenceTerminal")}
            </div>
            <h2 className="text-4xl font-black tracking-tighter uppercase italic">
              {t("networkOverview")}
            </h2>
          </div>
          <div className="flex items-center gap-2 flex-wrap">
            <CustomiseButton onClick={() => setCustomizerOpen(true)} totalCount={WIDGET_DEFS.length} />
            <span
              role="status"
              className={`font-mono text-[10px] ${layoutSync.status === "error" ? "text-amber-500" : "text-muted-foreground"}`}
            >
              {SYNC_LABEL[layoutSync.status]}
            </span>
            <WebSocketStatus
              isConnected={corridorsConnected && anchorsConnected}
              isConnecting={corridorsConnecting}
              connectionAttempts={corridorAttempts}
              onReconnect={() => {
                reconnectCorridors();
                reconnectAnchors();
              }}
            />
            <DataRefreshIndicator
              lastUpdated={lastUpdated}
              secondsUntilRefresh={secondsUntilRefresh}
              refreshIntervalSec={30}
              isRefreshing={isRefreshing}
              onRefresh={triggerRefresh}
            />
          </div>
        </div>

        {/* KPI Cards */}
        <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
          <MetricCard
            label={t("paymentSuccessRate")}
            value={`${data.kpi.successRate.value}%`}
            trend={data.kpi.successRate.trend}
            trendDirection={data.kpi.successRate.trendDirection}
            dataAsOf={lastUpdated}
          />
          <MetricCard
            label={t("activeCorridors")}
            value={data.kpi.activeCorridors.value}
            trend={data.kpi.activeCorridors.trend}
            trendDirection={data.kpi.activeCorridors.trendDirection}
            dataAsOf={lastUpdated}
          />
          <MetricCard
            label={t("liquidityDepth")}
            value={formatVolume(data.kpi.liquidityDepth.value)}
            trend={data.kpi.liquidityDepth.trend}
            trendDirection={data.kpi.liquidityDepth.trendDirection}
            dataAsOf={lastUpdated}
          />
          <MetricCard
            label={t("avgSettlementSpeed")}
            value={`${data.kpi.settlementSpeed.value}s`}
            trend={
              data.kpi.settlementSpeed.trend === null
                ? null
                : Math.abs(data.kpi.settlementSpeed.trend)
            }
            trendDirection={data.kpi.settlementSpeed.trendDirection}
            inverse={true}
            dataAsOf={lastUpdated}
          />
          <BookmarksDashboardWidget />
        </div>

        {/* Customizable widget grid (#2109) */}
        <WidgetGrid definitions={WIDGET_DEFS} renderWidget={renderWidget} />

        {/* Widget customizer modal */}
        <WidgetCustomizer
          definitions={WIDGET_DEFS}
          isOpen={customizerOpen}
          onClose={() => setCustomizerOpen(false)}
        />
      </div>
    </WidgetProvider>
  );
}
