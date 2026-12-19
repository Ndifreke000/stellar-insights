import { describe, expect, it } from "vitest";
import {
  describeRule,
  filterHistory,
  formatThreshold,
  isSnoozed,
  snoozeUntil,
  triggersByRule,
  unreadCount,
  validateRuleDraft,
} from "@/lib/alerts-model";
import type { AlertHistory, CreateAlertRuleRequest } from "@/lib/alerts-api";

const h = (over: Partial<AlertHistory>): AlertHistory => ({
  id: "h",
  rule_id: "r1",
  user_id: "u",
  metric_type: "success_rate",
  trigger_value: 80,
  threshold_value: 90,
  condition: "below",
  message: "Success rate fell",
  is_read: false,
  is_dismissed: false,
  triggered_at: "2026-01-01T00:00:00Z",
  ...over,
});

const draft = (over: Partial<CreateAlertRuleRequest>): CreateAlertRuleRequest => ({
  metric_type: "success_rate",
  condition: "below",
  threshold: 90,
  notify_email: false,
  notify_webhook: false,
  notify_in_app: true,
  ...over,
});

describe("describeRule / formatThreshold", () => {
  it("reads like a sentence with units and scope", () => {
    expect(describeRule({ metric_type: "success_rate", condition: "below", threshold: 95, corridor_id: "USDC->XLM" })).toBe(
      "Success rate below 95% on USDC->XLM",
    );
    expect(describeRule({ metric_type: "latency", condition: "above", threshold: 5000 })).toBe("Latency above 5,000 ms on any corridor");
    expect(formatThreshold("liquidity", 250000)).toBe("$250K");
    expect(describeRule({ metric_type: "custom_metric", condition: "equals", threshold: 1 })).toBe("custom metric equals 1 on any corridor");
  });
});

describe("isSnoozed", () => {
  it("compares against now and ignores junk", () => {
    const now = Date.parse("2026-01-01T00:00:00Z");
    expect(isSnoozed({ snoozed_until: "2026-01-01T01:00:00Z" }, now)).toBe(true);
    expect(isSnoozed({ snoozed_until: "2025-12-31T23:00:00Z" }, now)).toBe(false);
    expect(isSnoozed({ snoozed_until: "nope" }, now)).toBe(false);
    expect(isSnoozed({}, now)).toBe(false);
    expect(snoozeUntil(1000, now)).toBe("2026-01-01T00:00:01.000Z");
  });
});

describe("validateRuleDraft", () => {
  it("accepts a valid draft", () => {
    expect(validateRuleDraft(draft({}))).toEqual({});
  });
  it("flags bad thresholds, percentages over 100 and no channels", () => {
    expect(validateRuleDraft(draft({ threshold: Number.NaN })).threshold).toMatch(/number/);
    expect(validateRuleDraft(draft({ threshold: -1 })).threshold).toMatch(/negative/);
    expect(validateRuleDraft(draft({ threshold: 101 })).threshold).toMatch(/cannot exceed 100%/);
    expect(validateRuleDraft(draft({ metric_type: "latency", threshold: 99999 }))).toEqual({});
    expect(validateRuleDraft(draft({ notify_in_app: false })).channels).toBeDefined();
    expect(validateRuleDraft(draft({ corridor_id: "x".repeat(257) })).corridor_id).toBeDefined();
  });
});

describe("history helpers", () => {
  const list = [
    h({ id: "1", triggered_at: "2026-01-01T00:00:00Z" }),
    h({ id: "2", is_read: true, triggered_at: "2026-01-03T00:00:00Z", corridor_id: "EURC->XLM" }),
    h({ id: "3", is_dismissed: true, rule_id: "r2", triggered_at: "2026-01-02T00:00:00Z" }),
  ];

  it("filters by status, rule and text, newest first", () => {
    expect(filterHistory(list, { status: "unread" }).map((x) => x.id)).toEqual(["1"]);
    expect(filterHistory(list, { status: "active" }).map((x) => x.id)).toEqual(["2", "1"]);
    expect(filterHistory(list, { status: "dismissed" }).map((x) => x.id)).toEqual(["3"]);
    expect(filterHistory(list, { status: "all", ruleId: "r2" }).map((x) => x.id)).toEqual(["3"]);
    expect(filterHistory(list, { status: "all", query: "eurc" }).map((x) => x.id)).toEqual(["2"]);
  });

  it("counts unread and triggers per rule", () => {
    expect(unreadCount(list)).toBe(1);
    const per = triggersByRule(list);
    expect(per.get("r1")).toEqual({ count: 2, last: "2026-01-03T00:00:00Z" });
    expect(per.get("r2")?.count).toBe(1);
  });
});
