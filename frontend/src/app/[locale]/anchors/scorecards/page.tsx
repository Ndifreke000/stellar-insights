import { Suspense } from "react";
import { MainLayout } from "@/components/layout";
import { ErrorBoundary } from "@/components/ErrorBoundary";
import { SkeletonCard } from "@/components/ui/Skeleton";
import { AnchorScorecards } from "@/components/anchors/scorecards/AnchorScorecards";

export const metadata = {
  title: "Anchor Scorecards",
  description: "Ranked anchor health scores with a transparent, weighted breakdown.",
};

export default function AnchorScorecardsPage() {
  return (
    <MainLayout>
      <ErrorBoundary>
        {/* useSearchParams needs a Suspense boundary for static rendering. */}
        <Suspense
          fallback={
            <div className="mx-auto grid max-w-7xl gap-4 p-4 sm:grid-cols-2 sm:p-6 lg:grid-cols-3 lg:p-8">
              {Array.from({ length: 6 }, (_, i) => (
                <SkeletonCard key={i} className="h-72" />
              ))}
            </div>
          }
        >
          <AnchorScorecards />
        </Suspense>
      </ErrorBoundary>
    </MainLayout>
  );
}
