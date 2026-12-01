"use client";

import React, { useId, useState } from "react";
import type { AlertRule, CreateAlertRuleRequest, UpdateAlertRuleRequest } from "@/lib/alerts-api";
import { ALERT_METRICS, describeRule, metricOption, validateRuleDraft, type RuleDraftErrors } from "@/lib/alerts-model";

interface AlertRuleFormProps {
  initialData?: AlertRule;
  /** Prefill the corridor (e.g. when creating a rule from a corridor page). */
  defaultCorridorId?: string;
  onSubmit: (data: CreateAlertRuleRequest | UpdateAlertRuleRequest) => void | Promise<void>;
  onCancel: () => void;
  isLoading?: boolean;
}

const inputClass =
  "w-full rounded-lg border border-slate-300 bg-slate-50 px-3 py-2 text-slate-900 focus:border-sky-500 focus:ring-2 focus:ring-sky-500/40 dark:border-slate-600 dark:bg-slate-700 dark:text-white aria-[invalid=true]:border-rose-500";

export function AlertRuleForm({ initialData, defaultCorridorId, onSubmit, onCancel, isLoading }: AlertRuleFormProps) {
  const id = useId();
  const [metricType, setMetricType] = useState(initialData?.metric_type ?? "success_rate");
  const [condition, setCondition] = useState<"above" | "below" | "equals">(initialData?.condition ?? "below");
  const [threshold, setThreshold] = useState(initialData ? String(initialData.threshold) : "95");
  const [corridorId, setCorridorId] = useState(initialData?.corridor_id ?? defaultCorridorId ?? "");
  const [notifyEmail, setNotifyEmail] = useState(initialData?.notify_email ?? false);
  const [notifyWebhook, setNotifyWebhook] = useState(initialData?.notify_webhook ?? false);
  const [notifyInApp, setNotifyInApp] = useState(initialData?.notify_in_app ?? true);
  const [isSubmitting, setIsSubmitting] = useState(false);
  const [touched, setTouched] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);

  const metric = metricOption(metricType);
  const draft: CreateAlertRuleRequest = {
    metric_type: metricType,
    condition,
    threshold: threshold.trim() === "" ? Number.NaN : Number(threshold),
    notify_email: notifyEmail,
    notify_webhook: notifyWebhook,
    notify_in_app: notifyInApp,
    ...(corridorId.trim() ? { corridor_id: corridorId.trim() } : {}),
  };
  const errors: RuleDraftErrors = touched ? validateRuleDraft(draft) : {};

  const changeMetric = (value: string) => {
    setMetricType(value);
    // Only swap in defaults for a new rule; never overwrite an edit.
    const m = metricOption(value);
    if (!initialData && m) {
      setCondition(m.defaultCondition);
      setThreshold(String(m.defaultThreshold));
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setTouched(true);
    setSubmitError(null);
    if (isSubmitting || Object.keys(validateRuleDraft(draft)).length > 0) return;
    setIsSubmitting(true);
    try {
      await onSubmit(draft);
    } catch (err) {
      setSubmitError(err instanceof Error && err.message ? err.message : "Could not save the rule.");
    } finally {
      setIsSubmitting(false);
    }
  };

  const busy = isLoading || isSubmitting;

  return (
    <form onSubmit={handleSubmit} noValidate className="space-y-6" aria-describedby={`${id}-preview`}>
      <div className="grid grid-cols-1 gap-6 md:grid-cols-2">
        <div>
          <label htmlFor={`${id}-metric`} className="mb-1 block text-sm font-medium text-slate-700 dark:text-slate-300">
            Metric
          </label>
          <select id={`${id}-metric`} value={metricType} onChange={(e) => changeMetric(e.target.value)} className={inputClass}>
            {ALERT_METRICS.map((m) => (
              <option key={m.value} value={m.value}>
                {m.label} ({m.unit})
              </option>
            ))}
            {!metric && <option value={metricType}>{metricType}</option>}
          </select>
        </div>

        <div>
          <label htmlFor={`${id}-corridor`} className="mb-1 block text-sm font-medium text-slate-700 dark:text-slate-300">
            Corridor <span className="font-normal text-slate-500">(optional, blank = any)</span>
          </label>
          <input
            id={`${id}-corridor`}
            type="text"
            placeholder="e.g. USDC->XLM"
            value={corridorId}
            maxLength={256}
            onChange={(e) => setCorridorId(e.target.value)}
            aria-invalid={!!errors.corridor_id}
            className={inputClass}
          />
        </div>

        <div>
          <label htmlFor={`${id}-condition`} className="mb-1 block text-sm font-medium text-slate-700 dark:text-slate-300">
            Condition
          </label>
          <select
            id={`${id}-condition`}
            value={condition}
            onChange={(e) => setCondition(e.target.value as "above" | "below" | "equals")}
            className={inputClass}
          >
            <option value="below">Drops below</option>
            <option value="above">Rises above</option>
            <option value="equals">Equals</option>
          </select>
        </div>

        <div>
          <label htmlFor={`${id}-threshold`} className="mb-1 block text-sm font-medium text-slate-700 dark:text-slate-300">
            Threshold {metric && <span className="font-normal text-slate-500">({metric.unit})</span>}
          </label>
          <input
            id={`${id}-threshold`}
            type="number"
            inputMode="decimal"
            step="any"
            min={0}
            max={metric?.max}
            value={threshold}
            onChange={(e) => setThreshold(e.target.value)}
            onBlur={() => setTouched(true)}
            aria-invalid={!!errors.threshold}
            aria-describedby={errors.threshold ? `${id}-threshold-error` : undefined}
            className={inputClass}
          />
          {errors.threshold && (
            <p id={`${id}-threshold-error`} className="mt-1 text-xs text-rose-600 dark:text-rose-400">
              {errors.threshold}
            </p>
          )}
        </div>
      </div>

      <fieldset aria-describedby={errors.channels ? `${id}-channels-error` : undefined}>
        <legend className="mb-2 text-sm font-medium text-slate-700 dark:text-slate-300">Notify me by</legend>
        <div className="flex flex-wrap gap-x-6 gap-y-2">
          {[
            { key: "in-app", label: "In-app", checked: notifyInApp, set: setNotifyInApp },
            { key: "email", label: "Email", checked: notifyEmail, set: setNotifyEmail },
            { key: "webhook", label: "Webhook", checked: notifyWebhook, set: setNotifyWebhook },
          ].map((c) => (
            <label key={c.key} className="flex items-center gap-2 text-sm text-slate-800 dark:text-slate-200">
              <input type="checkbox" className="h-4 w-4 accent-sky-600" checked={c.checked} onChange={(e) => c.set(e.target.checked)} />
              {c.label}
            </label>
          ))}
        </div>
        {errors.channels && (
          <p id={`${id}-channels-error`} className="mt-1 text-xs text-rose-600 dark:text-rose-400">
            {errors.channels}
          </p>
        )}
      </fieldset>

      <p id={`${id}-preview`} className="rounded-lg bg-slate-50 px-3 py-2 text-sm text-slate-700 dark:bg-slate-800 dark:text-slate-300">
        Alert when{" "}
        <strong>
          {Number.isFinite(draft.threshold)
            ? describeRule({ ...draft, threshold: draft.threshold })
            : `${metric?.label ?? metricType} ${condition} …`}
        </strong>
      </p>

      {submitError && (
        <p role="alert" className="text-sm text-rose-600 dark:text-rose-400">
          {submitError}
        </p>
      )}

      <div className="flex justify-end gap-3 border-t border-slate-200 pt-4 dark:border-slate-700">
        <button
          type="button"
          onClick={onCancel}
          disabled={busy}
          className="rounded-lg border border-slate-300 bg-white px-4 py-2 text-sm font-medium text-slate-700 hover:bg-slate-50 dark:border-slate-600 dark:bg-slate-800 dark:text-slate-300 dark:hover:bg-slate-700"
        >
          Cancel
        </button>
        <button
          type="submit"
          disabled={busy}
          className="rounded-lg bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-700 focus:outline-none focus:ring-2 focus:ring-sky-500 focus:ring-offset-2 disabled:opacity-50"
        >
          {busy ? "Saving..." : initialData ? "Update rule" : "Create rule"}
        </button>
      </div>
    </form>
  );
}
