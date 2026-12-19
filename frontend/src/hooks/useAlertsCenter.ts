"use client";

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { alertsApi, type AlertHistory, type AlertRule, type CreateAlertRuleRequest, type UpdateAlertRuleRequest } from "@/lib/alerts-api";
import { ApiError } from "@/lib/api/api";

export const alertKeys = {
  all: ["alerts"] as const,
  rules: ["alerts", "rules"] as const,
  history: ["alerts", "history"] as const,
};

export type AlertsAccess = "ok" | "signed-out" | "unavailable" | "error";

/** Classify a load failure so the page can show the right state. */
export function alertsAccess(error: unknown): AlertsAccess {
  if (!error) return "ok";
  if (error instanceof ApiError) {
    if (error.status === 401 || error.status === 403) return "signed-out";
    if (error.status === 404 || error.status === 501) return "unavailable";
  }
  return "error";
}

const noRetryOnClientError = (count: number, error: unknown) =>
  !(error instanceof ApiError && error.status >= 400 && error.status < 500) && count < 2;

export function useAlertsCenter() {
  const qc = useQueryClient();
  const rules = useQuery({ queryKey: alertKeys.rules, queryFn: alertsApi.getRules, retry: noRetryOnClientError });
  const history = useQuery({
    queryKey: alertKeys.history,
    queryFn: alertsApi.getHistory,
    retry: noRetryOnClientError,
    // Triggered alerts arrive in the background; keep the log fresh.
    refetchInterval: 60_000,
  });

  const invalidate = () => qc.invalidateQueries({ queryKey: alertKeys.all });

  /** Optimistically patch one history entry, rolling back on failure. */
  const patchHistory = (id: string, patch: Partial<AlertHistory>) => {
    const prev = qc.getQueryData<AlertHistory[]>(alertKeys.history);
    qc.setQueryData<AlertHistory[]>(alertKeys.history, (old) => old?.map((h) => (h.id === id ? { ...h, ...patch } : h)));
    return { prev };
  };

  const createRule = useMutation({
    mutationFn: (data: CreateAlertRuleRequest) => alertsApi.createRule(data),
    onSettled: invalidate,
  });
  const updateRule = useMutation({
    mutationFn: ({ id, data }: { id: string; data: UpdateAlertRuleRequest }) => alertsApi.updateRule(id, data),
    onMutate: ({ id, data }) => {
      const prev = qc.getQueryData<AlertRule[]>(alertKeys.rules);
      qc.setQueryData<AlertRule[]>(alertKeys.rules, (old) => old?.map((r) => (r.id === id ? ({ ...r, ...data } as AlertRule) : r)));
      return { prev };
    },
    onError: (_e, _v, ctx) => ctx?.prev && qc.setQueryData(alertKeys.rules, ctx.prev),
    onSettled: invalidate,
  });
  const deleteRule = useMutation({
    mutationFn: (id: string) => alertsApi.deleteRule(id),
    onMutate: (id) => {
      const prev = qc.getQueryData<AlertRule[]>(alertKeys.rules);
      qc.setQueryData<AlertRule[]>(alertKeys.rules, (old) => old?.filter((r) => r.id !== id));
      return { prev };
    },
    onError: (_e, _v, ctx) => ctx?.prev && qc.setQueryData(alertKeys.rules, ctx.prev),
    onSettled: invalidate,
  });
  const snoozeRule = useMutation({
    mutationFn: ({ ruleId, until }: { ruleId: string; until: string }) => alertsApi.snoozeRuleFromHistory(ruleId, { snoozed_until: until }),
    onSettled: invalidate,
  });
  const markRead = useMutation({
    mutationFn: (id: string) => alertsApi.markHistoryRead(id),
    onMutate: (id) => patchHistory(id, { is_read: true }),
    onError: (_e, _v, ctx) => ctx?.prev && qc.setQueryData(alertKeys.history, ctx.prev),
    onSettled: () => qc.invalidateQueries({ queryKey: alertKeys.history }),
  });
  const dismiss = useMutation({
    mutationFn: (id: string) => alertsApi.dismissHistory(id),
    onMutate: (id) => patchHistory(id, { is_dismissed: true }),
    onError: (_e, _v, ctx) => ctx?.prev && qc.setQueryData(alertKeys.history, ctx.prev),
    onSettled: () => qc.invalidateQueries({ queryKey: alertKeys.history }),
  });

  return {
    rules,
    history,
    access: alertsAccess(rules.error ?? history.error),
    createRule,
    updateRule,
    deleteRule,
    snoozeRule,
    markRead,
    dismiss,
  };
}
