"use client";

import React, { useState } from "react";
import { MainLayout } from "@/components/layout";
import { ArrowLeft, Download, FileText, Mail, Table } from "lucide-react";
import { PrintButton } from "@/components/PrintButton";
import { Link } from "@/i18n/navigation";
import { DateRangeSelector } from "./components/DateRangeSelector";
import { MetricSelector, MetricOption } from "./components/MetricSelector";
import { ExportPreview } from "./components/ExportPreview";
import { generatePDF } from "@/lib/export-utils";
import { API_BASE_URL } from "@/lib/api/api";
import {
  buildCorridorExportUrl,
  fetchCorridorExport,
  saveBlob,
  ExportError,
  type ExportCost,
  type ServerExportFormat,
} from "@/lib/analytics-export";
import { subDays, startOfDay, endOfDay } from "date-fns";

type ExportRow = Record<string, string | number | boolean | null>;

/** Columns of the backend corridor export (AggregatedCorridorMetrics). */
const EXPORT_COLUMNS: MetricOption[] = [
  { id: "corridor_key", label: "Corridor", checked: true },
  { id: "source_asset_code", label: "Source Asset", checked: true },
  { id: "destination_asset_code", label: "Destination Asset", checked: true },
  { id: "avg_success_rate", label: "Success Rate (%)", checked: true },
  { id: "total_transactions", label: "Total Transactions", checked: true },
  { id: "successful_transactions", label: "Successful Transactions", checked: false },
  { id: "failed_transactions", label: "Failed Transactions", checked: false },
  { id: "total_volume_usd", label: "Volume (USD)", checked: true },
  { id: "latest_date", label: "Latest Date", checked: false },
];

function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

export default function ExportPage() {
  const [startDate, setStartDate] = useState<Date | null>(
    subDays(new Date(), 30),
  );
  const [endDate, setEndDate] = useState<Date | null>(new Date());

  const [metrics, setMetrics] = useState<MetricOption[]>(EXPORT_COLUMNS);
  const [previewData, setPreviewData] = useState<ExportRow[]>([]);
  const [busy, setBusy] = useState<string | null>(null);
  const [progress, setProgress] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [cost, setCost] = useState<ExportCost | null>(null);

  const range = () => ({
    start: startDate ? startOfDay(startDate) : null,
    end: endDate ? endOfDay(endDate) : null,
  });

  const handleMetricChange = (id: string, checked: boolean) => {
    setMetrics((prev) =>
      prev.map((m) => (m.id === id ? { ...m, checked } : m)),
    );
  };

  const getActiveColumns = () =>
    metrics.filter((m) => m.checked).map((m) => ({ id: m.id, label: m.label }));

  /** Download one format from the backend, streaming with progress. */
  const runExport = async (format: ServerExportFormat) => {
    const url = buildCorridorExportUrl(API_BASE_URL, { format, ...range() });
    setError(null);
    setProgress("Starting…");
    try {
      const result = await fetchCorridorExport(url, format, (received, total) => {
        setProgress(
          total ? `${Math.round((received / total) * 100)}% (${formatBytes(received)})` : formatBytes(received),
        );
      });
      setCost(result.cost);
      return result;
    } catch (e) {
      if (e instanceof ExportError) {
        if (e.cost) setCost(e.cost);
        setError(e.message);
      } else {
        setError(e instanceof Error ? e.message : "Export failed");
      }
      return null;
    } finally {
      setProgress(null);
    }
  };

  const loadRows = async (): Promise<ExportRow[] | null> => {
    const result = await runExport("json");
    if (!result) return null;
    const rows = JSON.parse(await result.blob.text()) as ExportRow[];
    setPreviewData(rows);
    return rows;
  };

  const handlePreview = async () => {
    setBusy("preview");
    try {
      await loadRows();
    } finally {
      setBusy(null);
    }
  };

  const handleExport = async (format: "csv" | "json" | "pdf" | "excel") => {
    const columns = getActiveColumns();
    if (format === "pdf" && columns.length === 0) {
      setError("Please select at least one column for the PDF report.");
      return;
    }
    setBusy(format);
    try {
      if (format === "pdf") {
        const rows = await loadRows();
        if (rows) await generatePDF(rows, columns, { start: startDate, end: endDate });
        return;
      }
      const result = await runExport(format);
      if (result) saveBlob(result.blob, result.filename);
    } finally {
      setBusy(null);
    }
  };

  return (
    <MainLayout>
      <div className="p-4 sm:p-6 lg:p-8 max-w-7xl mx-auto min-h-screen flex flex-col">
        {/* Header */}
        <div className="mb-8 flex items-center gap-4">
          <Link
            href="/analytics"
            className="p-2 rounded-lg hover:bg-gray-100 dark:hover:bg-slate-800 transition-colors"
          >
            <ArrowLeft className="w-5 h-5 text-muted-foreground dark:text-muted-foreground" />
          </Link>
          <div>
            <h1 className="text-2xl font-bold text-gray-900 dark:text-white">
              Export Data
            </h1>
            <p className="text-sm text-muted-foreground dark:text-muted-foreground">
              Download custom reports
            </p>
          </div>
        </div>

        <div className="grid grid-cols-1 lg:grid-cols-12 gap-8 flex-1">
          {/* Left Column: Controls */}
          <div className="lg:col-span-4 space-y-8">
            <div className="bg-white dark:bg-slate-800 p-6 rounded-xl border border-gray-200 dark:border-slate-700 shadow-sm space-y-6">
              <DateRangeSelector
                startDate={startDate}
                endDate={endDate}
                onChange={(s, e) => {
                  setStartDate(s);
                  setEndDate(e);
                }}
              />

              <hr className="border-gray-100 dark:border-slate-700" />

              <MetricSelector metrics={metrics} onChange={handleMetricChange} />
            </div>

            {/* Export Actions */}
            <div className="bg-white dark:bg-slate-800 p-6 rounded-xl border border-gray-200 dark:border-slate-700 shadow-sm">
              <h3 className="text-sm font-medium text-gray-900 dark:text-white mb-1">
                Export As
              </h3>
              <p className="text-xs text-muted-foreground mb-4">
                CSV, JSON and Excel are the server export with all columns; the
                column selection applies to the preview and PDF.
              </p>
              {error && (
                <div role="alert" className="mb-3 rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700 dark:border-red-900 dark:bg-red-950/40 dark:text-red-300">
                  {error}
                </div>
              )}
              {progress && (
                <div role="status" aria-live="polite" className="mb-3 text-xs text-muted-foreground">
                  Downloading… {progress}
                </div>
              )}
              {cost && (
                <div className="mb-3 text-xs text-muted-foreground" data-testid="export-cost">
                  Cost {cost.estimate ?? "–"} · remaining budget {cost.remainingBudget ?? "–"}
                  {cost.totalBudget !== null && ` / ${cost.totalBudget}`}
                  {cost.tier && ` · ${cost.tier} tier`}
                </div>
              )}
              <div className="grid grid-cols-1 gap-3">
                <button
                  onClick={handlePreview}
                  disabled={!!busy}
                  className="flex items-center justify-center gap-2 w-full py-2.5 px-4 bg-white dark:bg-slate-800 border border-gray-300 dark:border-slate-600 rounded-lg hover:bg-gray-50 dark:hover:bg-slate-700 transition font-medium text-sm text-gray-700 dark:text-gray-200 disabled:opacity-50"
                >
                  <Table className="w-4 h-4 text-blue-600" />
                  {busy === "preview" ? "Loading…" : "Load Preview"}
                </button>
                <button
                  onClick={() => handleExport("csv")}
                  disabled={!!busy}
                  className="flex items-center justify-center gap-2 w-full py-2.5 px-4 bg-white dark:bg-slate-800 border border-gray-300 dark:border-slate-600 rounded-lg hover:bg-gray-50 dark:hover:bg-slate-700 transition font-medium text-sm text-gray-700 dark:text-gray-200"
                >
                  <FileText className="w-4 h-4 text-green-600" />
                  Download CSV
                </button>
                <button
                  onClick={() => handleExport("json")}
                  disabled={!!busy}
                  className="flex items-center justify-center gap-2 w-full py-2.5 px-4 bg-white dark:bg-slate-800 border border-gray-300 dark:border-slate-600 rounded-lg hover:bg-gray-50 dark:hover:bg-slate-700 transition font-medium text-sm text-gray-700 dark:text-gray-200"
                >
                  <FileText className="w-4 h-4 text-orange-500" />
                  Download JSON
                </button>
                <button
                  onClick={() => handleExport("excel")}
                  disabled={!!busy}
                  className="flex items-center justify-center gap-2 w-full py-2.5 px-4 bg-white dark:bg-slate-800 border border-gray-300 dark:border-slate-600 rounded-lg hover:bg-gray-50 dark:hover:bg-slate-700 transition font-medium text-sm text-gray-700 dark:text-gray-200"
                >
                  <Table className="w-4 h-4 text-emerald-600" />
                  Download Excel (.xlsx)
                </button>
                <button
                  onClick={() => handleExport("pdf")}
                  disabled={!!busy}
                  className="flex items-center justify-center gap-2 w-full py-2.5 px-4 bg-blue-600 text-white rounded-lg hover:bg-blue-700 transition font-medium text-sm shadow-sm"
                >
                  <Download className="w-4 h-4" />
                  Generate PDF Report
                </button>
              </div>

              <div className="mt-4 pt-4 border-t border-gray-100 dark:border-slate-700 flex flex-col gap-2">
                <PrintButton
                  label="Print Report"
                  className="w-full justify-center"
                />
                <button className="flex items-center justify-center gap-2 w-full py-2 text-sm text-muted-foreground hover:text-gray-700 dark:text-muted-foreground dark:hover:text-gray-200 transition">
                  <Mail className="w-4 h-4" />
                  Email Report
                </button>
              </div>
            </div>
          </div>

          {/* Right Column: Preview */}
          <div className="lg:col-span-8 h-full min-h-[500px]">
            <ExportPreview metrics={metrics} data={previewData} />
          </div>
        </div>
      </div>
    </MainLayout>
  );
}
