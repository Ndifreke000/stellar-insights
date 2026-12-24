"use client";

import React, { useEffect, useState, useCallback } from "react";
import { useTranslations, useLocale } from "next-intl";
import * as Sentry from "@sentry/nextjs";
import { MetricCard } from "@/components/dashboard/MetricCard";
import { CorridorHealth } from "@/components/dashboard/CorridorHealth";
import { TopAssetsTable } from "@/components/dashboard/TopAssetsTable";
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
import dynamic from "next/dynamic";

// recharts-based charts load as their own chunks (route-level code splitting).
const LiquidityChart = dynamic(
  () => import("@/components/dashboard/LiquidityChart").then((m) => m.LiquidityChart),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);
const SettlementSpeedChart = dynamic(
  () => import("@/components/dashboard/SettlementSpeedChart").then((m) => m.SettlementSpeedChart),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);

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

interface WidgetErrorBoundaryProps {
  widgetId: string;
  children: React.ReactNode;
}

interface WidgetErrorBoundaryState {
  hasError: boolean;
}

class WidgetErrorBoundary extends React.Component<
  WidgetErrorBoundaryProps,
  WidgetErrorBoundaryState
> {
  constructor(props: WidgetErrorBoundaryProps) {
    super(props);
    this.state = { hasError: false };
  }

  static getDerivedStateFromError(): WidgetErrorBoundaryState {
    return { hasError: true };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo) {
    logger.error(`Widget "${this.props.widgetId}" crashed:`, error);
    Sentry.captureException(error, {
      tags: { widget: this.props.widgetId },
      extra: { componentStack: info.componentStack },
    });
  }

  handleRetry = () => {
    this.setState({ hasError: false });
  };

  render() {
    if (this.state.hasError) {
      return (
        <div className="flex h-full min-h-[200px] flex-col items-center justify-center gap-3 rounded-2xl border border-red-500/40 bg-red-500/5 p-6 text-center">
          <p className="text-sm font-medium text-red-500">
            This widget failed to render.
          </p>
          <button
            type="button"
            onClick={this.handleRetry}
            className="rounded-lg border border-red-500/40 px-3 py-1.5 text-xs text-red-500 transition-colors hover:bg-red-500/10"
          >
            Retry
          </button>
        </div>
      );
    }
    return this.props.children;
  }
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
    { id: "settlement-speed", title: "Settlement Speed", description: "Settlement speed over time.", defaultSize: "sm", minH: "min-h-[300px]", defaultVisible: true },
    { id: "live-payments", title: "Live Payments", description: "Incoming payments stream.", defaultSize: "sm", minH: "min-h-[300px]", defaultVisible: true },
    { id: "anomalies", title: "Anomalies", description: "Detected anomalies across corridors.", defaultSize: "sm", minH: "min-h-[300px]", defaultVisible: true },
    { id: "bookmarks", title: "Bookmarks", description: "Your saved corridors and assets.", defaultSize: "sm", minH: "min-h-[300px]", defaultVisible: true },
  ];

  const renderWidget = (id: string) => {
    switch (id) {
      case "liquidity-chart":
        return <LiquidityChart data={data.liquidity} />;
      case "assets-table":
        return <TopAssetsTable assets={data.assets} />;
      case "corridor-health":
        return <CorridorHealth corridors={data.corridors} />;
      case "settlement-speed":
        return <SettlementSpeedChart data={data.settlement} />;
      case "live-payments":
        return <LivePaymentsWidget payments={recentPayments} connected={corridorsConnected} />;
      case "anomalies":
        return <AnomaliesWidget />;
      case "bookmarks":
        return <BookmarksDashboardWidget />;
      default:
        return null;
    }
  };

  return (
    <div className="space-y-8">
      <div className="flex flex-col md:flex-row md:items-end justify-between gap-4 border-b border-border/50 pb-6">
        <div className="space-y-2">
          <p className="text-sm uppercase tracking-widest text-muted-foreground">
            {t("overview")}
          </p>
          <h1 className="text-3xl font-bold tracking-tight">{t("title")}</h1>
        </div>
        <div className="flex flex-wrap items-center gap-2">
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
            isRefreshing={isRefreshing}
            onRefresh={triggerRefresh}
          />
          <CustomiseButton onClick={() => setCustomizerOpen(true)} />
        </div>
      </div>

      <p className="text-xs text-muted-foreground">{SYNC_LABEL[layoutSync.status]}</p>

      <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
        <WidgetErrorBoundary widgetId="kpi-success-rate">
          <MetricCard
            label={t("successRate")}
            value={`${data.kpi.successRate.value}%`}
            trend={data.kpi.successRate.trend}
            trendDirection={data.kpi.successRate.trendDirection}
          />
        </WidgetErrorBoundary>
        <WidgetErrorBoundary widgetId="kpi-active-corridors">
          <MetricCard
            label={t("activeCorridors")}
            value={data.kpi.activeCorridors.value}
            trend={data.kpi.activeCorridors.trend}
            trendDirection={data.kpi.activeCorridors.trendDirection}
          />
        </WidgetErrorBoundary>
        <WidgetErrorBoundary widgetId="kpi-liquidity-depth">
          <MetricCard
            label={t("liquidityDepth")}
            value={formatVolume(data.kpi.liquidityDepth.value)}
            trend={data.kpi.liquidityDepth.trend}
            trendDirection={data.kpi.liquidityDepth.trendDirection}
          />
        </WidgetErrorBoundary>
        <WidgetErrorBoundary widgetId="kpi-settlement-speed">
          <MetricCard
            label={t("settlementSpeed")}
            value={`${data.kpi.settlementSpeed.value}s`}
            trend={data.kpi.settlementSpeed.trend}
            trendDirection={data.kpi.settlementSpeed.trendDirection}
          />
        </WidgetErrorBoundary>
      </div>

      <WidgetProvider definitions={WIDGET_DEFS} storageKey={LAYOUT_STORAGE_KEY}>
        <WidgetGrid
          definitions={WIDGET_DEFS}
          renderWidget={(id) => (
            <WidgetErrorBoundary widgetId={id}>{renderWidget(id)}</WidgetErrorBoundary>
          )}
        />
        <WidgetCustomizer
          definitions={WIDGET_DEFS}
          isOpen={customizerOpen}
          onClose={() => setCustomizerOpen(false)}
        />
      </WidgetProvider>
    </div>
  );
}
