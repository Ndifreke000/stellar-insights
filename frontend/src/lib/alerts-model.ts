/**
 * Pure helpers for the alerts center: metric metadata, rule descriptions,
 * draft validation and history filtering.
 */
import type { AlertHistory, AlertRule, CreateAlertRuleRequest } from "./alerts-api";

export interface MetricOption {
  value: string;
  label: string;
  unit: "%" | "ms" | "USD";
  /** Inclusive upper bound, if the metric has one. */
  max?: number;
  defaultCondition: "above" | "below";
  defaultThreshold: number;
}

export const ALERT_METRICS: MetricOption[] = [
  { value: "success_rate", label: "Success rate", unit: "%", max: 100, defaultCondition: "below", defaultThreshold: 95 },
  { value: "latency", label: "Latency", unit: "ms", defaultCondition: "above", defaultThreshold: 5000 },
  { value: "liquidity", label: "Liquidity depth", unit: "USD", defaultCondition: "below", defaultThreshold: 100_000 },
  { value: "volume", label: "Volume", unit: "USD", defaultCondition: "below", defaultThreshold: 10_000 },
];

export function metricOption(value: string): MetricOption | undefined {
  return ALERT_METRICS.find((m) => m.value === value);
}

export function formatThreshold(metric: string, value: number): string {
  const unit = metricOption(metric)?.unit;
  if (unit === "%") return `${value}%`;
  if (unit === "ms") return `${value.toLocaleString()} ms`;
  if (unit === "USD") {
    return new Intl.NumberFormat("en-US", { style: "currency", currency: "USD", notation: "compact", minimumFractionDigits: 0, maximumFractionDigits: 1 }).format(value);
  }
  return String(value);
}

/** "Success rate below 95% on USDC->XLM" */
export function describeRule(rule: Pick<AlertRule, "metric_type" | "condition" | "threshold" | "corridor_id">): string {
  const label = metricOption(rule.metric_type)?.label ?? rule.metric_type.replace(/_/g, " ");
  const cond = rule.condition === "equals" ? "equals" : rule.condition;
  const scope = rule.corridor_id ? ` on ${rule.corridor_id}` : " on any corridor";
  return `${label} ${cond} ${formatThreshold(rule.metric_type, rule.threshold)}${scope}`;
}

export function isSnoozed(rule: Pick<AlertRule, "snoozed_until">, now = Date.now()): boolean {
  if (!rule.snoozed_until) return false;
  const t = new Date(rule.snoozed_until).getTime();
  return Number.isFinite(t) && t > now;
}

export type RuleDraftErrors = Partial<Record<"metric_type" | "threshold" | "channels" | "corridor_id", string>>;

/** Mirror the backend's validation so problems show before submitting. */
export function validateRuleDraft(draft: CreateAlertRuleRequest): RuleDraftErrors {
  const errors: RuleDraftErrors = {};
  const metric = metricOption(draft.metric_type);
  if (!draft.metric_type || draft.metric_type.length > 64) errors.metric_type = "Choose a metric.";
  if (!Number.isFinite(draft.threshold)) errors.threshold = "Enter a number.";
  else if (draft.threshold < 0) errors.threshold = "The threshold cannot be negative.";
  else if (metric?.max !== undefined && draft.threshold > metric.max) {
    errors.threshold = `${metric.label} cannot exceed ${metric.max}${metric.unit === "%" ? "%" : ""}.`;
  }
  if (!draft.notify_email && !draft.notify_webhook && !draft.notify_in_app) {
    errors.channels = "Pick at least one way to be notified.";
  }
  if (draft.corridor_id && draft.corridor_id.length > 256) errors.corridor_id = "Corridor id is too long.";
  return errors;
}

export type HistoryStatus = "unread" | "active" | "dismissed" | "all";

export interface HistoryFilter {
  status: HistoryStatus;
  ruleId?: string;
  query?: string;
}

export function filterHistory(history: AlertHistory[], f: HistoryFilter): AlertHistory[] {
  const q = f.query?.trim().toLowerCase();
  return history
    .filter((h) => {
      if (f.status === "unread" && (h.is_read || h.is_dismissed)) return false;
      if (f.status === "active" && h.is_dismissed) return false;
      if (f.status === "dismissed" && !h.is_dismissed) return false;
      if (f.ruleId && h.rule_id !== f.ruleId) return false;
      if (q && !h.message.toLowerCase().includes(q) && !(h.corridor_id ?? "").toLowerCase().includes(q)) return false;
      return true;
    })
    .sort((a, b) => new Date(b.triggered_at).getTime() - new Date(a.triggered_at).getTime());
}

export function unreadCount(history: AlertHistory[]): number {
  return history.filter((h) => !h.is_read && !h.is_dismissed).length;
}

/** Trigger counts per rule, for the rules list. */
export function triggersByRule(history: AlertHistory[]): Map<string, { count: number; last?: string }> {
  const out = new Map<string, { count: number; last?: string }>();
  for (const h of history) {
    const cur = out.get(h.rule_id) ?? { count: 0 };
    cur.count += 1;
    if (!cur.last || new Date(h.triggered_at) > new Date(cur.last)) cur.last = h.triggered_at;
    out.set(h.rule_id, cur);
  }
  return out;
}

export const SNOOZE_OPTIONS = [
  { label: "1 hour", ms: 60 * 60 * 1000 },
  { label: "4 hours", ms: 4 * 60 * 60 * 1000 },
  { label: "24 hours", ms: 24 * 60 * 60 * 1000 },
];

export function snoozeUntil(ms: number, now = Date.now()): string {
  return new Date(now + ms).toISOString();
}
