"use client";

import {
  CheckCircle2,
  AlertCircle,
  Droplets,
  Zap,
  Clock,
  ArrowRight
} from "lucide-react";
import { CorridorMetrics } from "@/lib/api/corridors";
import { formatLatency, formatSlippage } from "@/lib/corridor-metrics";

interface CompareCardsProps {
    corridors: CorridorMetrics[];
}

export function CorridorCompareCards({ corridors }: CompareCardsProps) {
    const getHealthColor = (score: number) => {
        if (score >= 90) return "text-green-500 bg-green-500/10";
        if (score >= 75) return "text-yellow-500 bg-yellow-500/10";
        return "text-red-500 bg-red-500/10";
    };

    const getHealthLabel = (score: number) => {
        if (score >= 90) return "Excellent";
        if (score >= 75) return "Good";
        return "Needs attention";
    };

    return (
        <div
            className={`grid grid-cols-1 md:grid-cols-${corridors.length} gap-6 mb-8`}
            role="region"
            aria-label="Corridor comparison cards"
        >
            {corridors.map((corridor) => (
                <article
                    key={corridor.id}
                    className="bg-white dark:bg-slate-800 rounded-xl p-6 shadow-lg border border-gray-100 dark:border-slate-700 hover:border-blue-500/50 transition-all"
                    aria-labelledby={`corridor-${corridor.id}-title`}
                >
                    <div className="flex items-center justify-between mb-4">
                        <h3
                            id={`corridor-${corridor.id}-title`}
                            className="text-xl font-bold text-gray-900 dark:text-white truncate"
                        >
                            <span className="sr-only">Corridor: </span>
                            {corridor.source_asset} <ArrowRight className="inline w-4 h-4 mx-1" aria-hidden="true" /> {corridor.destination_asset}
                        </h3>
                        <div
                            className={`px-2 py-1 rounded text-xs font-bold ${getHealthColor(corridor.health_score)}`}
                            role="status"
                            aria-live="polite"
                            aria-label={`Health score is ${corridor.health_score} percent, which is considered ${getHealthLabel(corridor.health_score)}`}
                        >
                            {corridor.health_score} Score
                        </div>
                    </div>

                    <div className="space-y-4">
                        {/* Success Rate */}
                        <div className="flex justify-between items-end">
                            <div>
                                <p className="text-xs text-muted-foreground dark:text-muted-foreground" id={`success-label-${corridor.id}`}>Success Rate</p>
                                <div className="flex items-center gap-1" aria-labelledby={`success-label-${corridor.id}`}>
                                    {corridor.success_rate >= 90 ? (
                                        <CheckCircle2 className="w-4 h-4 text-green-500" aria-hidden="true" />
                                    ) : (
                                        <AlertCircle className="w-4 h-4 text-yellow-500" aria-hidden="true" />
                                    )}
                                    <span
                                        className="text-2xl font-bold text-gray-900 dark:text-white"
                                        aria-label={`${corridor.success_rate.toFixed(1)} percent`}
                                    >
                                        {corridor.success_rate.toFixed(1)}%
                                    </span>
                                </div>
                            </div>
                        </div>

                        {/* Volume & Liquidity */}
                        <div className="grid grid-cols-2 gap-4">
                            <div>
                                <p className="text-xs text-gray-500 dark:text-gray-400" id={`volume-${corridor.id}`}>
                                    24h Volume
                                </p>
                                <div
                                    className="flex items-center gap-1 text-amber-500"
                                    aria-labelledby={`volume-${corridor.id}`}
                                >
                                    <Zap className="w-3 h-3" aria-hidden="true" />
                                    <span className="font-bold" aria-label={`Total 24 hour volume: ${(corridor.liquidity_volume_24h_usd / 1000).toFixed(0)} thousand dollars`}>
                                        ${(corridor.liquidity_volume_24h_usd / 1000).toFixed(0)}k
                                    </span>
                                </div>
                            </div>
                            <div>
                                <p className="text-xs text-gray-500 dark:text-gray-400" id={`liquidity-${corridor.id}`}>
                                    Liquidity
                                </p>
                                <div
                                    className="flex items-center gap-1 text-purple-500"
                                    aria-labelledby={`liquidity-${corridor.id}`}
                                >
                                    <Droplets className="w-3 h-3" aria-hidden="true" />
                                    <span className="font-bold" aria-label={`Total liquidity depth: ${(corridor.liquidity_depth_usd / 1000000).toFixed(1)} million dollars`}>
                                        ${(corridor.liquidity_depth_usd / 1000000).toFixed(1)}M
                                    </span>
                                </div>
                            </div>
                        </div>

                        {/* Latency */}
                        <div className="pt-4 border-t border-gray-100 dark:border-slate-700">
                            <div className="flex justify-between items-center text-sm">
                                <span className="text-gray-500 dark:text-gray-400 flex items-center gap-1" id={`latency-label-${corridor.id}`}>
                                    <Clock className="w-4 h-4" aria-hidden="true" /> Avg Latency
                                </span>
                                <span
                                    className="font-semibold text-gray-900 dark:text-white"
                                    aria-labelledby={`latency-label-${corridor.id}`}
                                >
                                    {formatLatency(corridor.average_latency_ms)}
                                </span>
                            </div>
                            <div className="flex justify-between items-center text-sm mt-1">
                                <span className="text-gray-500 dark:text-gray-400" id={`slippage-label-${corridor.id}`}>Avg Slippage</span>
                                <span
                                    className="font-semibold text-gray-900 dark:text-white"
                                    aria-labelledby={`slippage-label-${corridor.id}`}
                                >
                                    {formatSlippage(corridor.average_slippage_bps)}
                                </span>
                            </div>
                        </div>
                    </div>
                </article>
            ))}
        </div>
    );
}
