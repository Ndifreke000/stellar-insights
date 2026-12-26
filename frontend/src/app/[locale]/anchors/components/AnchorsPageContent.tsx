"use client";
import {
  Search,
  Home as AnchorIcon,
  Award,
} from "lucide-react";
import { Link } from "@/i18n/navigation";
import { DataTablePagination } from "@/components/ui/DataTablePagination";
import { ExportDialog } from "@/components/ExportDialog";
import {
  formatNumber,
  Error,
  SearchAndControls
} from "./helpers";
import { SkeletonTable } from "@/components/ui/Skeleton";
import useAnchorPage from "./useAnchorPage";
import dynamic from "next/dynamic";

// Both views embed recharts sparklines: load them as separate chunks.
const AnchorList = dynamic(() => import("./AnchorTable"), {
  loading: () => <SkeletonTable rows={5} />,
});
const AnchorCards = dynamic(() => import("./AnchorCards"), {
  loading: () => <SkeletonTable rows={5} />,
});


const AnchorsPageContent = () => {
  const {
    anchors,
    loading,
    error,
    searchTerm,
    setSearchTerm,
    sortBy,
    setSortBy,
    sortOrder,
    setSortOrder,
    isExportOpen,
    setIsExportOpen,
    currentPage,
    pageSize,
    onPageChange,
    onPageSizeChange,
    paginatedAnchors, sortedAndFilteredAnchors
  } = useAnchorPage()


  return (
    <>
      <div className="p-4 sm:p-6 lg:p-8 max-w-7xl mx-auto">
        {/* Page Header */}
        <div className="mb-8">
          <h1 className="text-3xl font-bold text-gray-900 dark:text-white mb-2 flex items-center gap-2">
            <AnchorIcon className="w-8 h-8 text-blue-500" />
            Anchor Analytics
          </h1>
          <div className="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
            <p className="text-gray-600 dark:text-gray-400">
              Monitor anchor reliability, asset coverage, and transaction success
              rates
            </p>
            <Link
              href="/anchors/scorecards"
              className="inline-flex items-center gap-1.5 self-start rounded-lg border border-amber-300 px-3 py-1.5 text-sm font-medium text-amber-700 hover:bg-amber-50 dark:border-amber-700 dark:text-amber-400 dark:hover:bg-amber-950/30"
            >
              <Award className="h-4 w-4" aria-hidden="true" />
              Scorecards
            </Link>
          </div>
        </div>

        {/* Error Message */}
        {error && (
          <Error error={error} />
        )}

        <SearchAndControls
          searchTerm={searchTerm} setSearchTerm={setSearchTerm} sortBy={sortBy} setSortBy={setSortBy} setSortOrder={setSortOrder} sortOrder={sortOrder} setIsExportOpen={setIsExportOpen}
        />

        {!loading && !error && sortedAndFilteredAnchors.length > 0 && (
          <p className="text-xs text-gray-500 dark:text-gray-400 mt-2 mb-4">
            💡 Click on any row to view anchor details • Click column headers to
            sort
          </p>
        )}
        <div className="space-y-4">
          <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 overflow-hidden">
            {loading ? (
              <SkeletonTable rows={8} />
            ) : (
              <>
                <AnchorList sortBy={sortBy}
                  sortOrder={sortOrder}
                  setSortBy={setSortBy}
                  setSortOrder={setSortOrder}
                  paginatedAnchors={paginatedAnchors} />
                <AnchorCards paginatedAnchors={paginatedAnchors} />
              </>
            )}
          </div>

          {/* Pagination */}
          {!loading && !error && sortedAndFilteredAnchors.length > 0 && (
            <DataTablePagination
              totalItems={sortedAndFilteredAnchors.length}
              pageSize={pageSize}
              currentPage={currentPage}
              onPageChange={onPageChange}
              onPageSizeChange={onPageSizeChange}
            />
          )}
        </div>

        {/* Summary Stats */}
        {!loading && !error && sortedAndFilteredAnchors.length > 0 && (
          <div className="mt-8 grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-4">
            <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-4">
              <div className="text-sm text-muted-foreground dark:text-muted-foreground mb-1">
                Total Anchors
              </div>
              <div className="text-2xl font-bold text-gray-900 dark:text-white">
                {sortedAndFilteredAnchors.length}
              </div>
            </div>
            <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-4">
              <div className="text-sm text-muted-foreground dark:text-muted-foreground mb-1">
                Avg Reliability
              </div>
              <div className="text-2xl font-bold text-gray-900 dark:text-white">
                {sortedAndFilteredAnchors.length > 0
                  ? (
                    sortedAndFilteredAnchors.reduce(
                      (sum, a) => sum + a.reliability_score,
                      0,
                    ) / sortedAndFilteredAnchors.length
                  ).toFixed(1)
                  : "0.0"}
                %
              </div>
            </div>
            <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-4">
              <div className="text-sm text-muted-foreground dark:text-muted-foreground mb-1">
                Total Transactions
              </div>
              <div className="text-2xl font-bold text-gray-900 dark:text-white">
                {formatNumber(
                  sortedAndFilteredAnchors.reduce(
                    (sum, a) => sum + a.total_transactions,
                    0,
                  ),
                )}
              </div>
            </div>
            <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-4">
              <div className="text-sm text-muted-foreground dark:text-muted-foreground mb-1">
                Healthy Anchors
              </div>
              <div className="text-2xl font-bold text-green-600 dark:text-green-400">
                {
                  sortedAndFilteredAnchors.filter(
                    (a) =>
                      a.status.toLowerCase() === "green" ||
                      a.status === "Healthy",
                  ).length
                }
              </div>
            </div>
          </div>
        )}

        {/* Empty State (when no error but also no data) */}
        {!loading &&
          !error &&
          sortedAndFilteredAnchors.length === 0 &&
          anchors.length > 0 && (
            <div className="bg-white dark:bg-slate-800 rounded-lg border border-gray-200 dark:border-slate-700 p-12 text-center">
              <Search className="w-12 h-12 text-gray-400 mx-auto mb-4" />
              <p className="text-gray-600 dark:text-gray-400">
                No anchors found matching &quot;{searchTerm}&quot;
              </p>
            </div>
          )}
      </div>
      <ExportDialog
        isOpen={isExportOpen}
        onClose={() => setIsExportOpen(false)}
        type="anchors"
        title="Stellar Anchors"
      />
    </>
  );
};

export default AnchorsPageContent;