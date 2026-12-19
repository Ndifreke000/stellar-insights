"use client";

import { useMemo, useState, Suspense } from "react";
import { useSearchParams } from "next/navigation";
import { useRouter } from "@/i18n/navigation";
import { useTranslations } from "next-intl";
import {
  ArrowLeft,
  Share2,
  BarChart3,
  Check,
  Download,
  Plus,
  X,
  AlertTriangle,
} from "lucide-react";
import { Link } from "@/i18n/navigation";
import { MainLayout } from "@/components/layout";
import { CorridorDetailData } from "@/lib/api/corridors";
import { useCorridorDetails } from "@/lib/react-query/queries";
import {
  SuccessRateCompareChart,
  VolumeCompareChart,
  SlippageCompareChart,
} from "@/components/corridors/CorridorCompareCharts";
import {
  CorridorCompareCards,
  BestTimeToTransact,
} from "@/components/corridors/CorridorCompareCards";
import { CorridorComparisonTable } from "@/components/CorridorComparisonTable";

function ComparisonContent() {
  const t = useTranslations("corridors.compare");
  const searchParams = useSearchParams();
  const router = useRouter();
  const idsString = searchParams.get("ids") || "";
  const [selectedIds, setSelectedIds] = useState<string[]>(
    idsString ? idsString.split(",").filter(Boolean) : [],
  );
  const [copied, setCopied] = useState(false);
  const [showAddModal, setShowAddModal] = useState(false);
  const [newCorridorId, setNewCorridorId] = useState("");

  // Each corridor is cached individually, so adding one only fetches the new id.
  const {
    data: details,
    errors,
    isPending: loading,
  } = useCorridorDetails(selectedIds);
  // Only real backend data is compared; corridors that failed to load get a
  // per-corridor error card instead of fabricated numbers (#2997).
  const corridorData: CorridorDetailData[] = useMemo(
    () => details.filter((d): d is CorridorDetailData => d !== undefined),
    [details],
  );
  const failedCorridors = useMemo(
    () =>
      selectedIds
        .map((id, i) => ({ id, data: details[i], error: errors[i] }))
        .filter((c) => c.data === undefined)
        .map((c) => ({
          id: c.id,
          message:
            c.error instanceof Error
              ? c.error.message
              : t("noDataAvailable"),
        })),
    [details, errors, selectedIds, t],
  );

  const handleShare = () => {
    const url = window.location.href;
    navigator.clipboard.writeText(url);
    setCopied(true);
    setTimeout(() => setCopied(false), 2000);
  };

  const handleExportCSV = () => {
    if (corridorData.length === 0) return;

    // Create CSV content
    const headers = [
      t("csv.corridor"),
      t("csv.successRate"),
      t("csv.healthScore"),
      t("csv.avgLatency"),
      t("csv.liquidityDepth"),
      t("csv.volume24h"),
      t("csv.avgSlippage"),
      t("csv.totalAttempts"),
      t("csv.successful"),
      t("csv.failed"),
    ];

    const rows = corridorData.map((d) => [
      `${d.corridor.source_asset}-${d.corridor.destination_asset}`,
      d.corridor.success_rate.toFixed(2),
      d.corridor.health_score.toFixed(1),
      d.corridor.average_latency_ms.toFixed(0),
      d.corridor.liquidity_depth_usd.toFixed(2),
      d.corridor.liquidity_volume_24h_usd.toFixed(2),
      d.corridor.average_slippage_bps.toFixed(2),
      d.corridor.total_attempts,
      d.corridor.successful_payments,
      d.corridor.failed_payments,
    ]);

    const csvContent = [
      headers.join(","),
      ...rows.map((row) => row.join(",")),
    ].join("\n");

    // Download CSV
    const blob = new Blob([csvContent], { type: "text/csv" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `corridor-comparison-${new Date().toISOString().split("T")[0]}.csv`;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  };

  const handleAddCorridor = () => {
    if (!newCorridorId.trim()) return;
    if (selectedIds.includes(newCorridorId.trim())) {
      alert(t("alreadyInComparison"));
      return;
    }
    if (selectedIds.length >= 4) {
      alert(t("maxCorridors"));
      return;
    }

    const newIds = [...selectedIds, newCorridorId.trim()];
    setSelectedIds(newIds);
    router.push(`/corridors/compare?ids=${newIds.join(",")}`);
    setNewCorridorId("");
    setShowAddModal(false);
  };

  const handleRemoveCorridor = (idToRemove: string) => {
    const newIds = selectedIds.filter((id) => id !== idToRemove);
    setSelectedIds(newIds);
    if (newIds.length > 0) {
      router.push(`/corridors/compare?ids=${newIds.join(",")}`);
    } else {
      router.push("/corridors/compare");
    }
  };

  if (loading) {
    return (
      <div className="flex flex-col items-center justify-center min-h-[400px]">
        <div className="animate-spin rounded-full h-12 w-12 border-b-2 border-blue-500 mb-4"></div>
        <p className="text-gray-500 dark:text-gray-400">
          {t("comparing")}
        </p>
      </div>
    );
  }

  if (selectedIds.length === 0) {
    return (
      <div className="text-center py-20 bg-white dark:bg-slate-800 rounded-2xl shadow-sm border border-dashed border-gray-300 dark:border-slate-700">
        <BarChart3 className="w-16 h-16 text-gray-300 mx-auto mb-4" />
        <h2 className="text-xl font-bold text-gray-900 dark:text-white mb-2">
          {t("noCorridorsSelected")}
        </h2>
        <p className="text-gray-500 dark:text-gray-400 mb-6 px-4">
          {t("selectCorridorsHint")}
        </p>
        <Link
          href="/corridors"
          className="inline-flex items-center gap-2 bg-blue-600 hover:bg-blue-700 text-white px-6 py-2 rounded-lg font-semibold transition-colors"
        >
          {t("browseCorridors")}
        </Link>
      </div>
    );
  }

  return (
    <div className="space-y-8 animate-in fade-in slide-in-from-bottom-4 duration-500">
      {/* Header Actions */}
      <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
        <div className="flex items-center gap-4">
          <Link
            href="/corridors"
            className="p-2 hover:bg-gray-100 dark:hover:bg-slate-700 rounded-full transition-colors text-gray-500"
          >
            <ArrowLeft className="w-5 h-5" />
          </Link>
          <div>
            <h1 className="text-2xl font-bold text-gray-900 dark:text-white flex items-center gap-2">
              {t("title")}
              <span className="text-sm font-normal text-gray-500 dark:text-gray-400 bg-gray-100 dark:bg-slate-700 px-2 py-0.5 rounded-full">
                {t("selectedCount", { count: selectedIds.length })}
              </span>
            </h1>
            <p className="text-sm text-gray-500 dark:text-gray-400 mt-1">
              {t("subtitle")}
            </p>
          </div>
        </div>
        <div className="flex items-center gap-2">
          {selectedIds.length < 4 && (
            <button
              onClick={() => setShowAddModal(true)}
              className="flex items-center gap-2 bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 px-4 py-2 rounded-lg font-semibold text-gray-700 dark:text-gray-200 hover:border-blue-500 transition-all shadow-sm"
            >
              <Plus className="w-4 h-4" />
              {t("addCorridor")}
            </button>
          )}
          <button
            onClick={handleExportCSV}
            className="flex items-center gap-2 bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 px-4 py-2 rounded-lg font-semibold text-gray-700 dark:text-gray-200 hover:border-green-500 transition-all shadow-sm"
          >
            <Download className="w-4 h-4 text-green-500" />
            {t("exportCsv")}
          </button>
          <button
            onClick={handleShare}
            className="flex items-center gap-2 bg-white dark:bg-slate-800 border border-gray-200 dark:border-slate-700 px-4 py-2 rounded-lg font-semibold text-gray-700 dark:text-gray-200 hover:border-blue-500 t

/* … truncated 5389 chars — edit only what you need near the top … */
