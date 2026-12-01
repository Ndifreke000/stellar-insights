"use client";

import React, { useState } from "react";
import { Radar } from "lucide-react";
import { useNetworkAnomalies } from "@/lib/react-query/queries";
import { AnomalyList } from "@/components/corridors/AnomalyList";
import { Skeleton } from "@/components/ui/Skeleton";
import { isNoCorridorData } from "@/lib/api/corridor-insights";

/** Network-wide anomalies (GET /anomalies), adverse-only by default. */
export function AnomaliesWidget({ limit = 6 }: { limit?: number }) {
  const [adverseOnly, setAdverseOnly] = useState(true);
  const q = useNetworkAnomalies({ adverseOnly, limit: 25 });

  return (
    <div className="glass-card flex h-full flex-col rounded-2xl p-4">
      <div className="mb-3 flex items-center justify-between gap-2">
        <h3 className="flex items-center gap-2 text-sm font-bold uppercase tracking-widest">
          <Radar className="h-4 w-4 text-violet-500" aria-hidden="true" /> Anomalies
        </h3>
        <label className="flex items-center gap-1.5 text-[10px] text-muted-foreground">
          <input type="checkbox" className="h-3 w-3 accent-violet-600" checked={adverseOnly} onChange={(e) => setAdverseOnly(e.target.checked)} />
          Harmful only
        </label>
      </div>
      <div className="flex-1 overflow-y-auto">
        {q.isPending ? (
          <div className="space-y-2" aria-busy="true" aria-label="Loading anomalies">
            {[0, 1, 2].map((i) => <Skeleton key={i} className="h-10 w-full" />)}
          </div>
        ) : q.isError && !isNoCorridorData(q.error) ? (
          <p className="text-xs text-rose-500">
            Anomaly detection is unavailable.{" "}
            <button type="button" className="underline" onClick={() => void q.refetch()}>Retry</button>
          </p>
        ) : (
          <AnomalyList
            anomalies={q.data?.anomalies ?? []}
            showCorridor
            limit={limit}
            emptyText={q.data ? `No anomalies across ${q.data.corridors_scanned} corridors in the last 24h.` : "No anomalies detected."}
          />
        )}
      </div>
    </div>
  );
}
