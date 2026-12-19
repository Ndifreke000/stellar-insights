"use client";

import React, { useMemo, useState } from "react";
import { Bell, BellOff, CheckCheck, Clock, Edit2, LogIn, Pause, Play, Plus, Search, Trash2, XCircle } from "lucide-react";
import { AlertRuleForm } from "@/components/AlertRuleForm";
import { Skeleton } from "@/components/ui/Skeleton";
import { useAlertsCenter } from "@/hooks/useAlertsCenter";
import { useUrlState } from "@/hooks/useUrlState";
import type { AlertRule, CreateAlertRuleRequest, UpdateAlertRuleRequest } from "@/lib/alerts-api";
import {
  SNOOZE_OPTIONS,
  describeRule,
  filterHistory,
  isSnoozed,
  snoozeUntil,
  triggersByRule,
  unreadCount,
  type HistoryStatus,
} from "@/lib/alerts-model";
import { Link } from "@/i18n/navigation";

const STATUS_TABS: { value: HistoryStatus; label: string }[] = [
  { value: "unread", label: "Unread" },
  { value: "active", label: "Inbox" },
  { value: "dismissed", label: "Dismissed" },
  { value: "all", label: "All" },
];

const URL_DEFAULTS = { status: "active", rule: "", q: "" };

function errorMessage(err: unknown): string {
  return err instanceof Error && err.message ? err.message : "Something went wrong.";
}

function SnoozeMenu({ ruleLabel, onSnooze }: { ruleLabel: string; onSnooze: (ms: number) => void }) {
  return (
    <select
      aria-label={`Snooze rule: ${ruleLabel}`}
      value=""
      onChange={(e) => {
        if (e.target.value) onSnooze(Number(e.target.value));
      }}
      className="rounded border border-slate-200 bg-transparent px-1 py-0.5 text-xs dark:border-slate-600"
    >
      <option value="">Snooze…</option>
      {SNOOZE_OPTIONS.map((o) => (
        <option key={o.ms} value={o.ms}>
          {o.label}
        </option>
      ))}
    </select>
  );
}

export function AlertsCenter() {
  const center = useAlertsCenter();
  const [view, setView] = useUrlState(URL_DEFAULTS, { status: STATUS_TABS.map((t) => t.value) });
  const [formOpen, setFormOpen] = useState(false);
  const [editing, setEditing] = useState<AlertRule | undefined>();
  const [notice, setNotice] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const rules = useMemo(() => center.rules.data ?? [], [center.rules.data]);
  const history = useMemo(() => center.history.data ?? [], [center.history.data]);
  const ruleById = useMemo(() => new Map(rules.map((r) => [r.id, r])), [rules]);
  const triggers = useMemo(() => triggersByRule(history), [history]);
  const filtered = useMemo(
    () => filterHistory(history, { status: view.status as HistoryStatus, ruleId: view.rule || undefined, query: view.q }),
    [history, view.status, view.rule, view.q],
  );
  const unread = unreadCount(history);

  const run = async (fn: () => Promise<unknown>, success: string) => {
    setActionError(null);
    try {
      await fn();
      setNotice(success);
    } catch (err) {
      setActionError(errorMessage(err));
    }
  };

  const submitRule = async (data: CreateAlertRuleRequest | UpdateAlertRuleRequest) => {
    if (editing) {
      await center.updateRule.mutateAsync({ id: editing.id, data });
      setNotice("Rule updated.");
    } else {
      await center.createRule.mutateAsync(data as CreateAlertRuleRequest);
      setNotice("Rule created.");
    }
    setFormOpen(false);
    setEditing(undefined);
  };

  if (center.access === "signed-out") {
    return (
      <div className="mx-auto max-w-xl p-8 text-center">
        <LogIn className="mx-auto mb-3 h-10 w-10 text-slate-400" aria-hidden="true" />
        <h1 className="text-2xl font-bold">Sign in to manage alerts</h1>
        <p className="mt-2 text-sm text-slate-600 dark:text-slate-400">
          Alert rules and their history belong to your account. Sign in, then come back to create threshold alerts for any corridor.
        </p>
        <Link href="/corridor-alerts" className="mt-4 inline-block text-sm text-sky-600 underline dark:text-sky-400">
          See public corridor performance alerts instead
        </Link>
      </div>
    );
  }

  if (center.access === "unavailable") {
    return (
      <div className="mx-auto max-w-xl p-8 text-center">
        <BellOff className="mx-auto mb-3 h-10 w-10 text-slate-400" aria-hidden="true" />
        <h1 className="text-2xl font-bold">Alerts are not available</h1>
        <p className="mt-2 text-sm text-slate-600 dark:text-slate-400">This server does not have the alerts API enabled.</p>
      </div>
    );
  }

  const loading = center.rules.isPending || center.history.isPending;

  return (
    <div className="mx-auto max-w-7xl p-4 sm:p-6 lg:p-8">
      <div className="mb-6 flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div>
          <h1 className="flex items-center gap-2 text-3xl font-bold text-slate-900 dark:text-white">
            <Bell className="h-7 w-7 text-sky-500" aria-hidden="true" />
            Alerts
            {unread > 0 && (
              <span className="rounded-full bg-sky-600 px-2 py-0.5 text-xs font-semibold text-white" aria-label={`${unread} unread`}>
                {unread}
              </span>
            )}
          </h1>
          <p className="mt-1 text-sm text-slate-600 dark:text-slate-400">Threshold rules on corridor metrics, and every time they fired.</p>
        </div>
        {!formOpen && (
          <button
            type="button"
            onClick={() => {
              setEditing(undefined);
              setFormOpen(true);
            }}
            className="inline-flex items-center gap-1.5 self-start rounded-lg bg-sky-600 px-4 py-2 text-sm font-medium text-white hover:bg-sky-700"
          >
            <Plus className="h-4 w-4" aria-hidden="true" /> New rule
          </button>
        )}
      </div>

      <p className="sr-only" role="status" aria-live="polite">
        {notice}
      </p>
      {actionError && (
        <div role="alert" className="mb-4 flex items-center justify-between rounded-lg border border-rose-200 bg-rose-50 px-4 py-2 text-sm text-rose-800 dark:border-rose-900 dark:bg-rose-950/30 dark:text-rose-300">
          {actionError}
          <button type="button" onClick={() => setActionError(null)} aria-label="Dismiss error">
            <XCircle className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>
      )}

      {center.access === "error" && (
        <div role="alert" className="mb-4 rounded-lg border border-rose-200 bg-rose-50 px-4 py-3 text-sm text-rose-800 dark:border-rose-900 dark:bg-rose-950/30 dark:text-rose-300">
          Alerts could not be loaded.{" "}
          <button
            type="button"
            className="font-semibold underline"
            onClick={() => {
              void center.rules.refetch();
              void center.history.refetch();
            }}
          >
            Retry
          </button>
        </div>
      )}

      {formOpen && (
        <section aria-labelledby="rule-form-title" className="mb-8 rounded-xl border border-slate-200 bg-white p-6 shadow-sm dark:border-slate-700 dark:bg-slate-800">
          <h2 id="rule-form-title" className="mb-4 text-lg font-bold">
            {editing ? "Edit rule" : "New rule"}
          </h2>
          <AlertRuleForm
            key={editing?.id ?? "new"}
            initialData={editing}
            onSubmit={submitRule}
            onCancel={() => {
              setFormOpen(false);
              setEditing(undefined);
            }}
          />
        </section>
      )}

      <div className="grid grid-cols-1 gap-6 lg:grid-cols-5">
        <section aria-labelledby="rules-title" className="overflow-hidden rounded-xl border border-slate-200 bg-white lg:col-span-2 dark:border-slate-700 dark:bg-slate-800">
          <h2 id="rules-title" className="border-b border-slate-200 px-5 py-3 font-bold dark:border-slate-700">
            Rules <span className="text-sm font-normal text-slate-500">({rules.length})</span>
          </h2>
          {loading ? (
            <div className="space-y-3 p-5" aria-busy="true" aria-label="Loading rules">
              {[0, 1, 2].map((i) => <Skeleton key={i} className="h-14 w-full" />)}
            </div>
          ) : rules.length === 0 ? (
            <p className="p-6 text-center text-sm text-slate-500">No rules yet. Create one to get notified when a corridor crosses a threshold.</p>
          ) : (
            <ul className="divide-y divide-slate-100 dark:divide-slate-700">
              {rules.map((rule) => {
                const label = describeRule(rule);
                const snoozed = isSnoozed(rule);
                const t = triggers.get(rule.id);
                return (
                  <li key={rule.id} className="p-4">
                    <div className="flex items-start gap-3">
                      {rule.is_active && !snoozed ? (
                        <Bell className="mt-0.5 h-4 w-4 shrink-0 text-sky-500" aria-hidden="true" />
                      ) : (
                        <BellOff className="mt-0.5 h-4 w-4 shrink-0 text-slate-400" aria-hidden="true" />
                      )}
                      <div className="min-w-0 flex-1">
                        <p className={`text-sm font-medium ${rule.is_active ? "" : "text-slate-500 line-through"}`}>{label}</p>
                        <p className="mt-0.5 text-xs text-slate-500">
                          {[rule.notify_in_app && "In-app", rule.notify_email && "Email", rule.notify_webhook && "Webhook"].filter(Boolean).join(" · ")}
                          {t ? ` · fired ${t.count}×` : " · never fired"}
                          {!rule.is_active && " · paused"}
                        </p>
                        {snoozed && rule.snoozed_until && (
                          <p className="mt-0.5 flex items-center gap-1 text-xs text-amber-600 dark:text-amber-400">
                            <Clock className="h-3 w-3" aria-hidden="true" /> Snoozed until {new Date(rule.snoozed_until).toLocaleString()}
                          </p>
                        )}
                        {t && (
                          <button
                            type="button"
                            className="mt-1 text-xs text-sky-600 hover:underline dark:text-sky-400"
                            onClick={() => setView({ rule: rule.id, status: "all" })}
                          >
                            Show its history
                          </button>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-1">
                        <button
                          type="button"
                          onClick={() => void run(() => center.updateRule.mutateAsync({ id: rule.id, data: { is_active: !rule.is_active } }), rule.is_active ? "Rule paused." : "Rule resumed.")}
                          aria-label={`${rule.is_active ? "Pause" : "Resume"} rule: ${label}`}
                          className="rounded p-1.5 text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:hover:bg-slate-700 dark:hover:text-white"
                        >
                          {rule.is_active ? <Pause className="h-4 w-4" aria-hidden="true" /> : <Play className="h-4 w-4" aria-hidden="true" />}
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            setEditing(rule);
                            setFormOpen(true);
                          }}
                          aria-label={`Edit rule: ${label}`}
                          className="rounded p-1.5 text-slate-500 hover:bg-slate-100 hover:text-slate-900 dark:hover:bg-slate-700 dark:hover:text-white"
                        >
                          <Edit2 className="h-4 w-4" aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            if (window.confirm(`Delete the rule "${label}"?`)) void run(() => center.deleteRule.mutateAsync(rule.id), "Rule deleted.");
                          }}
                          aria-label={`Delete rule: ${label}`}
                          className="rounded p-1.5 text-slate-500 hover:bg-rose-50 hover:text-rose-600 dark:hover:bg-rose-950/40"
                        >
                          <Trash2 className="h-4 w-4" aria-hidden="true" />
                        </button>
                      </div>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </section>

        <section aria-labelledby="history-title" className="overflow-hidden rounded-xl border border-slate-200 bg-white lg:col-span-3 dark:border-slate-700 dark:bg-slate-800">
          <div className="flex flex-wrap items-center gap-3 border-b border-slate-200 px-5 py-3 dark:border-slate-700">
            <h2 id="history-title" className="mr-auto font-bold">
              History
            </h2>
            <div role="tablist" aria-label="Filter history" className="inline-flex rounded-lg bg-slate-100 p-0.5 dark:bg-slate-900">
              {STATUS_TABS.map((t) => (
                <button
                  key={t.value}
                  type="button"
                  role="tab"
                  aria-selected={view.status === t.value}
                  onClick={() => setView({ status: t.value })}
                  className={`rounded-md px-2.5 py-1 text-xs font-medium ${
                    view.status === t.value ? "bg-white shadow-sm dark:bg-slate-700" : "text-slate-600 dark:text-slate-400"
                  }`}
                >
                  {t.label}
                  {t.value === "unread" && unread > 0 ? ` (${unread})` : ""}
                </button>
              ))}
            </div>
            {unread > 0 && (
              <button
                type="button"
                onClick={() =>
                  void run(
                    () => Promise.all(history.filter((h) => !h.is_read && !h.is_dismissed).map((h) => center.markRead.mutateAsync(h.id))),
                    "All alerts marked as read.",
                  )
                }
                className="inline-flex items-center gap-1 text-xs text-sky-600 hover:underline dark:text-sky-400"
              >
                <CheckCheck className="h-3.5 w-3.5" aria-hidden="true" /> Mark all read
              </button>
            )}
          </div>

          <div className="flex flex-wrap items-center gap-2 border-b border-slate-100 px-5 py-2 dark:border-slate-700">
            <div className="relative min-w-[10rem] flex-1">
              <Search className="pointer-events-none absolute left-2 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-slate-400" aria-hidden="true" />
              <input
                type="search"
                value={view.q}
                onChange={(e) => setView({ q: e.target.value })}
                placeholder="Search messages or corridors"
                aria-label="Search alert history"
                className="w-full rounded border border-slate-200 bg-transparent py-1 pl-7 pr-2 text-xs dark:border-slate-600"
              />
            </div>
            {view.rule && (
              <span className="inline-flex items-center gap-1 rounded-full bg-sky-100 px-2 py-0.5 text-xs text-sky-800 dark:bg-sky-900/40 dark:text-sky-300">
                {ruleById.get(view.rule) ? describeRule(ruleById.get(view.rule)!) : "Deleted rule"}
                <button type="button" aria-label="Clear rule filter" onClick={() => setView({ rule: "" })}>
                  <XCircle className="h-3 w-3" aria-hidden="true" />
                </button>
              </span>
            )}
          </div>

          {loading ? (
            <div className="space-y-3 p-5" aria-busy="true" aria-label="Loading history">
              {[0, 1, 2, 3].map((i) => <Skeleton key={i} className="h-16 w-full" />)}
            </div>
          ) : filtered.length === 0 ? (
            <p className="p-8 text-center text-sm text-slate-500">
              {history.length === 0 ? "No alerts have fired yet." : "Nothing matches these filters."}
            </p>
          ) : (
            <ul className="max-h-[70vh] divide-y divide-slate-100 overflow-y-auto dark:divide-slate-700">
              {filtered.map((h) => {
                const rule = ruleById.get(h.rule_id);
                const unreadItem = !h.is_read && !h.is_dismissed;
                return (
                  <li key={h.id} className={`flex gap-3 px-5 py-3 ${unreadItem ? "bg-sky-50/60 dark:bg-sky-950/20" : ""} ${h.is_dismissed ? "opacity-60" : ""}`}>
                    <span className={`mt-1.5 h-2 w-2 shrink-0 rounded-full ${unreadItem ? "bg-sky-500" : "bg-transparent"}`} aria-hidden="true" />
                    <div className="min-w-0 flex-1">
                      <p className="text-sm font-medium">
                        {unreadItem && <span className="sr-only">Unread: </span>}
                        {h.message}
                      </p>
                      <p className="mt-0.5 font-mono text-[11px] text-slate-500 tabular-nums">
                        <time dateTime={h.triggered_at}>{new Date(h.triggered_at).toLocaleString()}</time> · value {h.trigger_value} ({h.condition} {h.threshold_value})
                      </p>
                      {h.corridor_id && (
                        <Link href={`/corridors/${encodeURIComponent(h.corridor_id)}`} className="mt-0.5 inline-block font-mono text-[11px] text-sky-600 hover:underline dark:text-sky-400">
                          {h.corridor_id}
                        </Link>
                      )}
                    </div>
                    <div className="flex shrink-0 flex-col items-end gap-1 sm:flex-row sm:items-center">
                      {unreadItem && (
                        <button
                          type="button"
                          onClick={() => void run(() => center.markRead.mutateAsync(h.id), "Marked as read.")}
                          className="text-xs text-sky-600 hover:underline dark:text-sky-400"
                          aria-label={`Mark as read: ${h.message}`}
                        >
                          Mark read
                        </button>
                      )}
                      {rule && (
                        <SnoozeMenu
                          ruleLabel={describeRule(rule)}
                          onSnooze={(ms) => void run(() => center.snoozeRule.mutateAsync({ ruleId: rule.id, until: snoozeUntil(ms) }), "Rule snoozed.")}
                        />
                      )}
                      {!h.is_dismissed && (
                        <button
                          type="button"
                          onClick={() => void run(() => center.dismiss.mutateAsync(h.id), "Alert dismissed.")}
                          aria-label={`Dismiss: ${h.message}`}
                          className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700 dark:hover:bg-slate-700"
                        >
                          <XCircle className="h-4 w-4" aria-hidden="true" />
                        </button>
                      )}
                    </div>
                  </li>
                );
              })}
            </ul>
          )}
        </section>
      </div>
    </div>
  );
}
