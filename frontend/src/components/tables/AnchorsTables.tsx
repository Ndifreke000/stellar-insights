"use client";

import React, { useState, useMemo, useRef, useEffect, useCallback } from "react";
import { useRouter } from "@/i18n/navigation";
import {
  Anchor,
  CheckCircle,
  AlertCircle,
  Activity,
  ExternalLink,
  BarChart3,
  ArrowUpDown,
  ArrowUp,
  ArrowDown,
} from "lucide-react";
import { formatAddressShort } from "@/lib/address";
import { sanitizeText } from "@/lib/sanitize";
import { LineChart, Line, ResponsiveContainer } from "recharts";
import { AnchorMetrics } from "@/lib/api/types";

interface AnchorTableProps {
  anchors: AnchorMetrics[];
  loading?: boolean;
}

type SortField = "name" | "reliability_score" | "failure_rate" | "total_transactions";
type SortOrder = "asc" | "desc";

// Virtualization constants
const ROW_HEIGHT = 64;
const OVERSCAN = 5;
const VIRTUALIZE_THRESHOLD = 50;

// Map backend status to display status
const mapBackendStatus = (backendStatus: string): string => {
  const status = backendStatus.toLowerCase();
  switch (status) {
    case "green":
      return "Healthy";
    case "yellow":
      return "Warning";
    case "red":
      return "Critical";
    default:
      return backendStatus; // Return as-is if already in display format
  }
};

// Generate mock historical data for mini charts
const generateMockHistoricalData = (baseScore: number) => {
  const data = [];
  const now = new Date();

  for (let i = 6; i >= 0; i--) {
    const date = new Date(now.getTime() - i * 24 * 60 * 60 * 1000);
    const variation = ((date.getTime() / 1000) % 20) - 10;
    data.push({
      date: date.toISOString().split("T")[0],
      score: Math.max(0, Math.min(100, baseScore + variation)),
    });
  }

  return data;
};

const AnchorTable: React.FC<AnchorTableProps> = ({ anchors, loading = false }) => {
  const router = useRouter();
  const [sortField, setSortField] = useState<SortField>("reliability_score");
  const [sortOrder, setSortOrder] = useState<SortOrder>("desc");

  // Virtualization state
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(600);

  // Handle sorting
  const handleSort = (field: SortField) => {
    if (sortField === field) {
      setSortOrder(sortOrder === "asc" ? "desc" : "asc");
    } else {
      setSortField(field);
      setSortOrder("desc");
    }
  };

  // Sort anchors
  const sortedAnchors = useMemo(() => {
    return [...anchors].sort((a, b) => {
      let aValue: number | string;
      let bValue: number | string;

      switch (sortField) {
        case "name":
          aValue = a.name.toLowerCase();
          bValue = b.name.toLowerCase();
          break;
        case "reliability_score":
          aValue = a.reliability_score;
          bValue = b.reliability_score;
          break;
        case "failure_rate":
          aValue = a.failure_rate;
          bValue = b.failure_rate;
          break;
        case "total_transactions":
          aValue = a.total_transactions;
          bValue = b.total_transactions;
          break;
        default:
          aValue = a.reliability_score;
          bValue = b.reliability_score;
      }

      if (typeof aValue === "string" && typeof bValue === "string") {
        return sortOrder === "asc"
          ? aValue.localeCompare(bValue)
          : bValue.localeCompare(aValue);
      }

      return sortOrder === "asc"
        ? (aValue as number) - (bValue as number)
        : (bValue as number) - (aValue as number);
    });
  }, [anchors, sortField, sortOrder]);

  const shouldVirtualize = sortedAnchors.length > VIRTUALIZE_THRESHOLD;

  // Track scroll position and viewport height for virtualization
  const handleScroll = useCallback((e: React.UIEvent<HTMLDivElement>) => {
    setScrollTop(e.currentTarget.scrollTop);
  }, []);

  useEffect(() => {
    const el = scrollContainerRef.current;
    if (!el) return;
    const updateHeight = () => setViewportHeight(el.clientHeight || 600);
    updateHeight();
    if (typeof ResizeObserver !== "undefined") {
      const observer = new ResizeObserver(updateHeight);
      observer.observe(el);
      return () => observer.disconnect();
    }
    window.addEventListener("resize", updateHeight);
    return () => window.removeEventListener("resize", updateHeight);
  }, [shouldVirtualize]);

  // Compute visible window
  const { startIndex, endIndex } = useMemo(() => {
    if (!shouldVirtualize) {
      return { startIndex: 0, endIndex: sortedAnchors.length };
    }
    const visibleCount = Math.ceil(viewportHeight / ROW_HEIGHT);
    const start = Math.max(0, Math.floor(scrollTop / ROW_HEIGHT) - OVERSCAN);
    const end = Math.min(sortedAnchors.length, start + visibleCount + OVERSCAN * 2);
    return { startIndex: start, endIndex: end };
  }, [shouldVirtualize, scrollTop, viewportHeight, sortedAnchors.length]);

  const visibleAnchors = useMemo(
    () => sortedAnchors.slice(startIndex, endIndex),
    [sortedAnchors, startIndex, endIndex]
  );

  // Handle row click
  const handleRowClick = (anchorId: string) => {
    router.push(`/anchors/${anchorId}`);
  };

  // Helper functions
  const getHealthStatusColor = (status: string) => {
    const displayStatus = mapBackendStatus(status);
    switch (displayStatus.toLowerCase()) {
      case "healthy":
        return "bg-green-100 text-green-800 dark:bg-green-900/30 dark:text-green-300";
      case "warning":
        return "bg-yellow-100 text-yellow-800 dark:bg-yellow-900/30 dark:text-yellow-300";
      case "critical":
        return "bg-red-100 text-red-800 dark:bg-red-900/30 dark:text-red-300";
      default:
        return "bg-gray-100 text-gray-800 dark:bg-gray-900/30 dark:text-gray-300";
    }
  };

  const getHealthStatusIcon = (status: string) => {
    const displayStatus = mapBackendStatus(status);
    switch (displayStatus.toLowerCase()) {
      case "healthy":
        return <CheckCircle className="w-4 h-4" />;
      case "warning":
        return <AlertCircle className="w-4 h-4" />;
      case "critical":
        return <AlertCircle className="w-4 h-4" />;
      default:
        return <Activity className="w-4 h-4" />;
    }
  };

  const formatNumber = (num: number) => {
    if (num >= 1000000) return `${(num / 1000000).toFixed(1)}M`;
    if (num >= 1000) return `${(num / 1000).toFixed(1)}K`;
    return num.toString();
  };

  const truncateAddress = (address: string) =>
    formatAddressShort(address, 8, 8);

  const getSortIcon = (field: SortField) => {
    if (sortField !== field) {
      return <ArrowUpDown className="w-4 h-4 text-muted-foreground" />;
    }
    return sortOrder === "asc" ? (
      <ArrowUp className="w-4 h-4 text-blue-500" />
    ) : (
      <ArrowDown className="w-4 h-4 text-blue-500" />
    );
  };

  const getSortDirection = (field: SortField): "none" | "ascending" | "descending" => {
    if (sortField !== field) return "none";
    return sortOrder === "asc" ? "ascending" : "descending";
  };

  if (loading) {
    return (
      <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 overflow-hidden">
        <div className="animate-pulse p-6 space-y-4">
          {[...Array(5)].map((_, i) => (
            <div key={i} className="h-16 bg-gray-200 dark:bg-slate-700 rounded"></div>
          ))}
        </div>
      </div>
    );
  }

  if (anchors.length === 0) {
    return (
      <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-12 text-center">
        <Anchor className="w-12 h-12 text-muted-foreground mx-auto mb-4" />
        <p className="text-muted-foreground dark:text-muted-foreground">No anchors available</p>
      </div>
    );
  }

  return (
    <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 overflow-hidden">
      {/* Desktop Table */}
      <div
        ref={scrollContainerRef}
        onScroll={shouldVirtualize ? handleScroll : undefined}
        className="hidden lg:block overflow-x-auto overflow-y-auto"
        style={shouldVirtualize ? { maxHeight: viewportHeight } : undefined}
      >
        <table className="w-full">
          <thead className="bg-gray-50 dark:bg-slate-700/50 sticky top-0 z-10">
            <tr>
              <th
                onClick={() => handleSort("name")}
                className="px-6 py-3 text-left text-xs font-medium text-muted-foreground dark:text-gray-300 uppercase tracking-wider cursor-pointer hover:bg-gray-100 dark:hover:bg-slate-700 transition-colors"
                aria-label="Sort by anchor name"
                aria-sort={getSortDirection("name")}
              >
                <div className="flex items-center gap-2">
                  Anchor / Address
                  {getSortIcon("name")}
                </div>
              </th>
              <th className="px-6 py-3 text-left text-xs font-medium text-muted-foreground dark:text-gray-300 uppercase tracking-wider">
                Status
              </th>
              <th
                onClick={() => handleSort("reliability_score")}
                className="px-6 py-3 text-left text-xs font-medium text-muted-foreground dark:text-gray-300 uppercase tracking-wider cursor-pointer hover:bg-gray-100 dark:hover:bg-slate-700 transition-colors"
                aria-label="Sort by reliability score"
                aria-sort={getSortDirection("reliability_score")}
              >
                <div className="flex items-center gap-2">
                  Reliability Score
                  {getSortIcon("reliability_score")}
                </div>
              </th>
              <th
                onClick={() => handleSort("failure_rate")}
                className="px-6 py-3 text-left text-xs font-medium text-muted-foreground dark:text-gray-300 uppercase tracking-wider cursor-pointer hover:bg-gray-100 dark:hover:bg-slate-700 transition-colors"
                aria-label="Sort by failure rate"
                aria-sort={getSortDirection("failure_rate")}
              >
                <div className="flex items-center gap-2">
                  Failure Rate
                  {getSortIcon("failure_rate")}
                </div>
              </th>
              <th
                onClick={() => handleSort("total_transactions")}
                className="px-6 py-3 text-left text-xs font-medium text-muted-foreground dark:text-gray-300 uppercase tracking-wider cursor-pointer hover:bg-gray-100 dark:hover:bg-slate-700 transition-colors"
                aria-label="Sort by total transactions"
                aria-sort={getSortDirection("total_transactions")}
              >
                <div className="flex items-center gap-2">
                  Total Transactions
                  {getSortIcon("total_transactions")}
                </div>
              </th>
              <th className="px-6 py-3 text-left text-xs font-medium text-muted-foreground dark:text-gray-300 uppercase tracking-wider">
                Trend
              </th>
              <th className="px-6 py-3 text-left text-xs font-medium text-muted-foreground dark:text-gray-300 uppercase tracking-wider">
                Actions
              </th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-200 dark:divide-slate-700">
            {shouldVirtualize && startIndex > 0 && (
              <tr aria-hidden="true" style={{ height: startIndex * ROW_HEIGHT }}>
                <td colSpan={6} />
              </tr>
            )}
            {visibleAnchors.map((anchor, idx) => {
              const rowIndex = startIndex + idx;
              return (
                <tr
                  key={anchor.id ?? anchor.name ?? rowIndex}
                  tabIndex={0}
                  role="row"
                  aria-rowindex={rowIndex + 2}
                  onClick={() => handleRowClick(anchor.id)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      handleRowClick(anchor.id);
                    }
                  }}
                  className="hover:bg-gray-50 dark:hover:bg-slate-700/50 transition-colors cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
                  style={shouldVirtualize ? { height: ROW_HEIGHT } : undefined}
                >
                  <td className="px-6 py-4 whitespace-nowrap">
                    <div className="flex items-center gap-3">
                      <div className="w-10 h-10 rounded-full bg-blue-100 dark:bg-blue-900/30 flex items-center justify-center">
                        <Anchor className="w-5 h-5 text-blue-600 dark:text-blue-400" />
                      </div>
                      <div>
                        <div className="font-medium text-gray-900 dark:text-white">
                          {sanitizeText(anchor.name)}
                        </div>
                        <div className="text-sm text-muted-foreground">
                          {truncateAddress(anchor.id)}
                        </div>
                      </div>
                    </div>
                  </td>
                  <td className="px-6 py-4 whitespace-nowrap">
                    <span
                      className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs font-medium ${getHealthStatusColor(
                        anchor.status
                      )}`}
                    >
                      {getHealthStatusIcon(anchor.status)}
                      {mapBackendStatus(anchor.status)}
                    </span>
                  </td>
                  <td className="px-6 py-4 whitespace-nowrap">
                    <div className="flex items-center gap-2">
                      <span className="text-lg font-semibold text-gray-900 dark:text-white">
                        {anchor.reliability_score.toFixed(1)}
                      </span>
                      <span className="text-sm text-muted-foreground">/ 100</span>
                    </div>
                  </td>
                  <td className="px-6 py-4 whitespace-nowrap">
                    <span
                      className={`text-sm font-medium ${
                        anchor.failure_rate > 5
                          ? "text-red-600 dark:text-red-400"
                          : anchor.failure_rate > 2
                          ? "text-yellow-600 dark:text-yellow-400"
                          : "text-green-600 dark:text-green-400"
                      }`}
                    >
                      {anchor.failure_rate.toFixed(2)}%
                    </span>
                  </td>
                  <td className="px-6 py-4 whitespace-nowrap">
                    <span className="text-sm font-medium text-gray-900 dark:text-white">
                      {formatNumber(anchor.total_transactions)}
                    </span>
                  </td>
                  <td className="px-6 py-4 whitespace-nowrap">
                    <div className="w-24 h-10">
                      <ResponsiveContainer width="100%" height="100%">
                        <LineChart data={generateMockHistoricalData(anchor.reliability_score)}>
                          <Line
                            type="monotone"
                            dataKey="score"
                            stroke="#3b82f6"
                            strokeWidth={2}
                            dot={false}
                          />
                        </LineChart>
                      </ResponsiveContainer>
                    </div>
                  </td>
                  <td className="px-6 py-4 whitespace-nowrap">
                    <button
                      onClick={(e) => {
                        e.stopPropagation();
                        handleRowClick(anchor.id);
                      }}
                      className="inline-flex items-center gap-1 text-sm text-blue-600 dark:text-blue-400 hover:text-blue-700 dark:hover:text-blue-300"
                      aria-label={`View details for ${anchor.name}`}
                    >
                      View
                      <ExternalLink className="w-4 h-4" />
                    </button>
                  </td>
                </tr>
              );
            })}
            {shouldVirtualize && endIndex < sortedAnchors.length && (
              <tr
                aria-hidden="true"
                style={{ height: (sortedAnchors.length - endIndex) * ROW_HEIGHT }}
              >
                <td colSpan={6} />
              </tr>
            )}
          </tbody>
        </table>
      </div>

      {/* Mobile Cards */}
      <div className="lg:hidden divide-y divide-gray-200 dark:divide-slate-700">
        {sortedAnchors.map((anchor, idx) => (
          <div
            key={anchor.id ?? anchor.name ?? idx}
            tabIndex={0}
            role="button"
            onClick={() => handleRowClick(anchor.id)}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                handleRowClick(anchor.id);
              }
            }}
            className="p-4 hover:bg-gray-50 dark:hover:bg-slate-700/50 transition-colors cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-blue-500"
          >
            <div className="flex items-start justify-between gap-3">
              <div className="flex items-center gap-3 min-w-0">
                <div className="w-10 h-10 rounded-full bg-blue-100 dark:bg-blue-900/30 flex items-center justify-center shrink-0">
                  <Anchor className="w-5 h-5 text-blue-600 dark:text-blue-400" />
                </div>
                <div className="min-w-0">
                  <div className="font-medium text-gray-900 dark:text-white truncate">
                    {sanitizeText(anchor.name)}
                  </div>
                  <div className="text-sm text-muted-foreground truncate">
                    {truncateAddress(anchor.id)}
                  </div>
                </div>
              </div>
              <span
                className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full text-xs font-medium shrink-0 ${getHealthStatusColor(
                  anchor.status
                )}`}
              >
                {getHealthStatusIcon(anchor.status)}
                {mapBackendStatus(anchor.status)}
              </span>
            </div>
            <div className="mt-3 grid grid-cols-3 gap-3 text-sm">
              <div>
                <div className="text-muted-foreground">Reliability</div>
                <div className="font-semibold text-gray-900 dark:text-white">
                  {anchor.reliability_score.toFixed(1)}
                </div>
              </div>
              <div>
                <div className="text-muted-foreground">Failure Rate</div>
                <div className="font-semibold text-gray-900 dark:text-white">
                  {anchor.failure_rate.toFixed(2)}%
                </div>
              </div>
              <div>
                <div className="text-muted-foreground">Transactions</div>
                <div className="font-semibold text-gray-900 dark:text-white">
                  {formatNumber(anchor.total_transactions)}
                </div>
              </div>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
};

export default AnchorTable;
