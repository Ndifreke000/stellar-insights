import { Suspense } from "react";
import { MainLayout } from "@/components/layout";
import { ErrorBoundary } from "@/components/ErrorBoundary";
import { SkeletonTable } from "@/components/ui/Skeleton";
import { AlertsCenter } from "@/components/alerts/AlertsCenter";

export const metadata = {
  title: "Alerts",
  description: "Threshold alert rules for corridor metrics and their history.",
};

export default function AlertsPage() {
  return (
    <MainLayout>
      <ErrorBoundary>
        {/* useSearchParams (history filters) needs a Suspense boundary. */}
        <Suspense fallback={<div className="mx-auto max-w-7xl p-8"><SkeletonTable rows={6} /></div>}>
          <AlertsCenter />
        </Suspense>
      </ErrorBoundary>
    </MainLayout>
  );
}
