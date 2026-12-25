"use client";
import { use, Suspense } from "react";
import { getAddressValidationError } from "@/lib/address";
import { AnchorHeader } from "@/components/anchors/AnchorHeader";
import { AssetPortfolio } from "@/components/anchors/AssetPortfolio";
import { AlertCircle, Clock, RefreshCw, XCircle } from "lucide-react";
import { Link } from "@/i18n/navigation";
import { BackButton } from "@/components/ui/BackButton";
import { useAnchorDetail } from "@/lib/react-query/queries";
import { sanitizeText } from "@/lib/sanitize";
import dynamic from "next/dynamic";
import { SkeletonChart } from "@/components/ui/Skeleton";
import { LoadingState } from "@/components/ui/states";

// recharts-based charts load as their own chunks (route-level code splitting).
const ReliabilityTrend = dynamic(
  () => import("@/components/charts/ReliabilityTrend").then((m) => m.ReliabilityTrend),
  { ssr: false, loading: () => <SkeletonChart height={300} /> },
);

function AnchorDetailPageContent({
  params,
}: {
  params: Promise<{ address: string }>;
}) {
  const unwrappedParams = use(params);
  const { address } = unwrappedParams;
  // Validate Stellar address (G-address or M-address / muxed) before fetching.
  const validationError = address ? getAddressValidationError(address) : null;
  const query = useAnchorDetail(validationError ? undefined : address);

  const data = query.data ?? null;
  const loading = !validationError && query.isPending && !!address;
  const error =
    validationError ??
    (query.isError ? "Failed to load anchor data. Please try again later." : null);

  if (loading) {
    return (
      <div className="max-w-7xl mx-auto px-4 sm:px-6 lg:px-8 py-8">
        <div className="animate-pulse" role="status" aria-label="Loading anchor details">
          <div className="h-4 w-32 bg-slate-800 rounded mb-6"></div>
          <div className="h-32 bg-slate-800 rounded-xl mb-8"></div>
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-8 mb-8">
            <div className="h-80 bg-slate-800 rounded-xl"></div>
            <div className="h-80 bg-slate-800 rounded-xl"></div>
          </div>
        </div>
      </div>
    );
  }

  if (error || !data) {
    return (
      <div className="max-w-7xl mx-auto px-4 sm:px-6 lg:px-8 py-16 flex flex-col items-center justify-center text-center">
        <div className="w-16 h-16 bg-rose-500/10 rounded-full flex items-center justify-center mb-4">
          <AlertCircle className="w-8 h-8 text-rose-500" />
        </div>
        <h2 className="text-xl font-bold text-white mb-2">
          Error Loading Anchor
        </h2>
        <p className="text-slate-400 mb-6 max-w-md">
          {error || "Anchor not found."}
        </p>
        <div className="flex gap-3">
          {!validationError && (
            <button
              type="button"
              onClick={() => query.refetch()}
              disabled={query.isFetching}
              className="px-4 py-2 bg-indigo-600 hover:bg-indigo-500 disabled:opacity-50 text-white rounded-lg transition-colors font-medium text-sm flex items-center gap-2"
            >
              <RefreshCw className={`w-4 h-4 ${query.isFetching ? "animate-spin" : ""}`} />
              Retry
            </button>
          )}
          <Link
            href="/anchors"
            className="px-4 py-2 bg-slate-800 hover:bg-slate-700 text-white rounded-lg transition-colors font-medium text-sm"
          >
            Return to Anchors List
          </Link>
        </div>
      </div>
    );
  }

  return (
    <div className="max-w-7xl mx-auto px-4 sm:px-6 lg:px-8 py-8 space-y-8">
      {/* Breadcrumb / Back */}
      <div className="flex items-center gap-2 text-sm text-slate-400">
        <BackButton
          fallbackHref="/anchors"
          label="Anchors"
          className="hover:text-white transition-colors flex items-center gap-1 group"
        />
        <span className="text-slate-600">/</span>
        <span className="text-slate-200 truncate max-w-[200px]">
          {sanitizeText(data.anchor.name) || sanitizeText(address)}
        </span>
      </div>

      <AnchorHeader anchor={data.anchor} />

      {/* Main Grid */}
      <div className="grid grid-cols-1 lg:grid-cols-3 gap-8">
        {/* Left Column: Reliability Trend (Span 2) */}
        <div className="lg:col-span-2">
          <ReliabilityTrend data={data.reliability_history} />
        </div>

        {/* Right Column: Failure Diagnostics (Span 1) */}
        <div className="lg:col-span-1 bg-slate-900 border border-slate-800 rounded-xl p-6 shadow-sm">
          <h3 className="font-semibold text-white mb-4 flex items-center gap-2">
            <XCircle className="w-4 h-4 text-rose-400" />
            Failure Diagnostics
          </h3>

          <div className="space-y-6">
            {/* Top Failure Reasons */}
            <div>
              <h4 className="text-xs font-semibold text-slate-500 uppercase tracking-wider mb-3">
                Top Failure Reasons
              </h4>
              <div className="space-y-3">
                {data.top_failure_reasons?.map((item, i) => (
                  <div
                    key={i}
                    className="flex justify-between items-center text-sm"
                  >
                    <span
                      className="text-slate-300 truncate pr-4"
                      title={item.reason}
                    >
                      {item.reason}
                    </span>
                    <span className="font-mono text-rose-400 bg-rose-400/10 px-2 py-0.5 rounded text-xs">
                      {item.count}
                    </span>
                  </div>
                )) || (
                  <div className="text-sm text-slate-500 italic">
                    No failure data available
                  </div>
                )}
              </div>
            </div>

            <div className="h-px bg-slate-800"></div>

            {/* Recent Failed Corridors */}
            <div>
              <h4 className="text-xs font-semibold text-slate-500 uppercase tracking-wider mb-3">
                Recent Failed Corridors
              </h4>
              <div className="space-y-3">
                {data.recent_failed_corridors?.map((item, i) => (
                  <div
                    key={i}
                    className="flex justify-between items-start text-sm"
                  >
                    <span className="text-indigo-400 font-medium">
                      {item.corridor_id}
                    </span>
                    <span className="text-slate-500 text-xs flex items-center gap-1">
                      <Clock className="w-3 h-3" />
                      {new Date(item.timestamp).toLocaleTimeString([], {
                        hour: "2-digit",
                        minute: "2-digit",
                      })}
                    </span>
                  </div>
                )) || (
                  <div className="text-sm text-slate-500 italic">
                    No recent failures
                  </div>
                )}
              </div>
            </div>
          </div>
        </div>
      </div>

      {/* Issued Assets Portfolio (Full Width) */}
      <div>
        <AssetPortfolio assets={data.issued_assets} />
      </div>
    </div>
  );
}

export default function AnchorDetailPage(props: {
  params: Promise<{ address: string }>;
}) {
  return (
    <Suspense
      fallback={
        <div className="max-w-7xl mx-auto px-4 sm:px-6 lg:px-8 py-8 flex items-center justify-center min-h-[400px]">
          <LoadingState label="Loading anchor…" className="max-w-md" />
        </div>
      }
    >
      <AnchorDetailPageContent {...props} />
    </Suspense>
  );
}
