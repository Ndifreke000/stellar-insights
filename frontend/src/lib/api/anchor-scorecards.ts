/**
 * Anchor scorecards — client for the transparent health-score endpoints and
 * the pure helpers the scorecards page uses to rank and compare anchors.
 *
 *   GET /anchors/{id}/score              → AnchorHealthScoreExplanation
 *   GET /anchors/{id}/settlement-stages  → AnchorSettlementStagesResponse
 */
import { api } from "./api";
import type { AnchorMetrics } from "./types";

export interface ScoreComponentDetail {
  /** availability | success_rate | latency | toml_validity | asset_verification */
  name: string;
  raw_metric: number;
  /** 0–100 */
  normalized_score: number;
  /** 0–1; the weights of all components add up to 1. */
  weight: number;
  weighted_score: number;
  description: string;
}

export interface AnchorHealthScoreExplanation {
  anchor_id: string;
  methodology_version: string;
  composite_score: number;
  /** "Green" | "Yellow" | "Red" */
  status: string;
  components: ScoreComponentDetail[];
  methodology_doc_url: string;
  computed_at: string;
}

export interface StageLatencyStat {
  /** on_chain | anchor_processing | external_payout */
  stage: string;
  p50_ms: number;
  p95_ms: number;
  avg_ms: number;
  sample_count: number;
}

export interface AnchorSettlementStagesResponse {
  anchor_id: string;
  total_sample_count: number;
  stages: StageLatencyStat[];
  overall_p50_ms: number;
  overall_p95_ms: number;
}

export function getAnchorScore(
  anchorId: string,
): Promise<AnchorHealthScoreExplanation> {
  return api.get<AnchorHealthScoreExplanation>(
    `/anchors/${encodeURIComponent(anchorId)}/score`,
  );
}

export function getAnchorSettlementStages(
  anchorId: string,
): Promise<AnchorSettlementStagesResponse> {
  return api.get<AnchorSettlementStagesResponse>(
    `/anchors/${encodeURIComponent(anchorId)}/settlement-stages`,
  );
}

// ── Pure helpers ─────────────────────────────────────────────────────────────

export type ScoreTier = "excellent" | "good" | "fair" | "poor";

/** Map a 0–100 score to a display tier. */
export function scoreTier(score: number): ScoreTier {
  if (!Number.isFinite(score)) return "poor";
  if (score >= 90) return "excellent";
  if (score >= 80) return "good";
  if (score >= 60) return "fair";
  return "poor";
}

/** Letter grade for a 0–100 score, used on the scorecard badge. */
export function scoreGrade(score: number): string {
  if (!Number.isFinite(score)) return "–";
  if (score >= 97) return "A+";
  if (score >= 90) return "A";
  if (score >= 80) return "B";
  if (score >= 70) return "C";
  if (score >= 60) return "D";
  return "F";
}

const COMPONENT_LABELS: Record<string, string> = {
  availability: "Availability",
  success_rate: "Success rate",
  latency: "Latency",
  toml_validity: "stellar.toml",
  asset_verification: "Asset verification",
};

export function componentLabel(name: string): string {
  return (
    COMPONENT_LABELS[name] ??
    name.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase())
  );
}

const STAGE_LABELS: Record<string, string> = {
  on_chain: "On-chain",
  anchor_processing: "Anchor processing",
  external_payout: "External payout",
};

export function stageLabel(stage: string): string {
  return (
    STAGE_LABELS[stage] ??
    stage.replace(/_/g, " ").replace(/^\w/, (c) => c.toUpperCase())
  );
}

export type ScorecardSortKey =
  | "composite"
  | "reliability"
  | "failure_rate"
  | "volume"
  | "name";

export interface ScorecardRow {
  anchor: AnchorMetrics;
  score?: AnchorHealthScoreExplanation;
}

/**
 * The value a row is ranked by. Anchors whose score has not loaded yet fall
 * back to their list-level reliability score so the order stays stable.
 */
function sortValue(row: ScorecardRow, key: ScorecardSortKey): number | string {
  switch (key) {
    case "composite":
      return row.score?.composite_score ?? row.anchor.reliability_score;
    case "reliability":
      return row.anchor.reliability_score;
    case "failure_rate":
      return row.anchor.failure_rate;
    case "volume":
      return row.anchor.total_transactions;
    case "name":
      return row.anchor.name.toLowerCase();
  }
}

/**
 * Rank scorecard rows. Higher is better for every key except failure rate
 * (lower is better) and name (alphabetical). Ties break on name.
 */
export function rankScorecards(
  rows: ScorecardRow[],
  key: ScorecardSortKey,
): ScorecardRow[] {
  const ascending = key === "failure_rate" || key === "name";
  return [...rows].sort((a, b) => {
    const va = sortValue(a, key);
    const vb = sortValue(b, key);
    let cmp: number;
    if (typeof va === "string" && typeof vb === "string") {
      cmp = va.localeCompare(vb);
    } else {
      cmp = (va as number) - (vb as number);
    }
    if (!ascending) cmp = -cmp;
    if (cmp !== 0) return cmp;
    return a.anchor.name.localeCompare(b.anchor.name);
  });
}

export interface ComponentComparison {
  name: string;
  label: string;
  /** One normalized score per compared anchor, in input order (undefined = missing). */
  scores: (number | undefined)[];
  /** Index of the best anchor for this component, or -1 if no data. */
  leader: number;
}

/**
 * Line up the score components of several anchors for a side-by-side view.
 * Component order follows the first explanation that lists it.
 */
export function compareComponents(
  explanations: (AnchorHealthScoreExplanation | undefined)[],
): ComponentComparison[] {
  const names: string[] = [];
  for (const exp of explanations) {
    for (const c of exp?.components ?? []) {
      if (!names.includes(c.name)) names.push(c.name);
    }
  }
  return names.map((name) => {
    const scores = explanations.map(
      (exp) => exp?.components.find((c) => c.name === name)?.normalized_score,
    );
    let leader = -1;
    scores.forEach((s, i) => {
      if (s === undefined) return;
      if (leader === -1 || s > (scores[leader] as number)) leader = i;
    });
    return { name, label: componentLabel(name), scores, leader };
  });
}

/** The component dragging an anchor's score down the most (largest weighted gap). */
export function weakestComponent(
  explanation: AnchorHealthScoreExplanation | undefined,
): ScoreComponentDetail | undefined {
  if (!explanation || explanation.components.length === 0) return undefined;
  return explanation.components.reduce((worst, c) => {
    const gap = (100 - c.normalized_score) * c.weight;
    const worstGap = (100 - worst.normalized_score) * worst.weight;
    return gap > worstGap ? c : worst;
  });
}

/** Format a millisecond latency compactly: 850ms, 3.4s, 2.1m. */
export function formatLatency(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return "–";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  if (ms < 60_000) return `${(ms / 1000).toFixed(1)}s`;
  return `${(ms / 60_000).toFixed(1)}m`;
}
