import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import { AlertsCenter } from "@/components/alerts/AlertsCenter";

const replace = vi.fn();
let query = "";
vi.mock("next/navigation", () => ({
  useRouter: () => ({ replace }),
  usePathname: () => "/en/alerts",
  useSearchParams: () => new URLSearchParams(query),
}));
vi.mock("@/i18n/navigation", () => ({
  Link: ({ href, children, ...rest }: { href: string; children: React.ReactNode }) => <a href={href} {...rest}>{children}</a>,
}));

const rule = {
  id: "r1", user_id: "u", corridor_id: "USDC->XLM", metric_type: "success_rate", condition: "below", threshold: 95,
  notify_email: true, notify_webhook: false, notify_in_app: true, is_active: true, created_at: "", updated_at: "",
};
const history = [
  { id: "h1", rule_id: "r1", user_id: "u", corridor_id: "USDC->XLM", metric_type: "success_rate", trigger_value: 90, threshold_value: 95, condition: "below", message: "Success rate fell to 90%", is_read: false, is_dismissed: false, triggered_at: "2026-05-02T10:00:00Z" },
  { id: "h2", rule_id: "r1", user_id: "u", metric_type: "success_rate", trigger_value: 93, threshold_value: 95, condition: "below", message: "Older alert", is_read: true, is_dismissed: false, triggered_at: "2026-05-01T10:00:00Z" },
];

const json = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
let fetchMock: ReturnType<typeof vi.fn>;

beforeEach(() => {
  query = "";
  replace.mockClear();
  localStorage.setItem("auth_token", "jwt");
  // Stateful fake server so refetches after a mutation see its effect.
  const state = history.map((h) => ({ ...h }));
  fetchMock = vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    const m = url.match(/\/alerts\/history\/([^/]+)\/(read|dismiss)$/);
    if (m && method === "POST") {
      const item = state.find((h) => h.id === m[1]);
      if (item) Object.assign(item, m[2] === "read" ? { is_read: true } : { is_dismissed: true });
      return new Response(null, { status: 204 });
    }
    if (url.endsWith("/alerts/rules") && method === "GET") return json([rule]);
    if (url.endsWith("/alerts/history") && method === "GET") return json(state);
    if (url.endsWith("/alerts/rules") && method === "POST") return json({ ...rule, id: "r2", ...JSON.parse(String(init?.body)) }, 201);
    if (method === "POST" || method === "PUT") return json(rule);
    if (method === "DELETE") return new Response(null, { status: 204 });
    return json({}, 404);
  });
  vi.stubGlobal("fetch", fetchMock);
});
afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
});

const calls = (method: string, suffix: string) =>
  fetchMock.mock.calls.filter((c) => ((c[1] as RequestInit)?.method ?? "GET") === method && String(c[0]).endsWith(suffix));

describe("AlertsCenter", () => {
  it("lists rules in plain language with trigger counts and the inbox", async () => {
    renderWithProviders(<AlertsCenter />);
    expect(await screen.findByText("Success rate below 95% on USDC->XLM")).toBeInTheDocument();
    expect(screen.getByText(/fired 2×/)).toBeInTheDocument();
    expect(screen.getByText("Success rate fell to 90%")).toBeInTheDocument();
    expect(screen.getByLabelText("1 unread")).toBeInTheDocument();
  });

  it("marks read and dismisses optimistically", async () => {
    renderWithProviders(<AlertsCenter />);
    fireEvent.click(await screen.findByRole("button", { name: "Mark as read: Success rate fell to 90%" }));
    await waitFor(() => expect(screen.queryByLabelText("1 unread")).not.toBeInTheDocument());
    expect(calls("POST", "/alerts/history/h1/read")).toHaveLength(1);

    fireEvent.click(screen.getByRole("button", { name: "Dismiss: Older alert" }));
    await waitFor(() => expect(screen.queryByText("Older alert")).not.toBeInTheDocument());
    expect(calls("POST", "/alerts/history/h2/dismiss")).toHaveLength(1);
  });

  it("snoozes the rule behind an alert", async () => {
    renderWithProviders(<AlertsCenter />);
    const select = (await screen.findAllByRole("combobox", { name: /Snooze rule/ }))[0];
    fireEvent.change(select, { target: { value: String(4 * 3600 * 1000) } });
    await waitFor(() => expect(calls("POST", "/alerts/history/r1/snooze")).toHaveLength(1));
    const body = JSON.parse(String((calls("POST", "/alerts/history/r1/snooze")[0][1] as RequestInit).body));
    expect(new Date(body.snoozed_until).getTime()).toBeGreaterThan(Date.now() + 3.9 * 3600 * 1000);
  });

  it("pauses and deletes rules", async () => {
    vi.spyOn(window, "confirm").mockReturnValue(true);
    renderWithProviders(<AlertsCenter />);
    fireEvent.click(await screen.findByRole("button", { name: /Pause rule:/ }));
    await waitFor(() => expect(calls("PUT", "/alerts/rules/r1")).toHaveLength(1));
    expect(JSON.parse(String((calls("PUT", "/alerts/rules/r1")[0][1] as RequestInit).body))).toEqual({ is_active: false });

    fireEvent.click(screen.getByRole("button", { name: /Delete rule:/ }));
    await waitFor(() => expect(calls("DELETE", "/alerts/rules/r1")).toHaveLength(1));
  });

  it("creates a rule through the form", async () => {
    renderWithProviders(<AlertsCenter />);
    fireEvent.click(await screen.findByRole("button", { name: /New rule/ }));
    const form = screen.getByRole("region", { name: "New rule" });
    fireEvent.change(within(form).getByLabelText("Metric"), { target: { value: "latency" } });
    fireEvent.click(within(form).getByRole("button", { name: "Create rule" }));
    await waitFor(() => expect(calls("POST", "/alerts/rules")).toHaveLength(1));
    expect(JSON.parse(String((calls("POST", "/alerts/rules")[0][1] as RequestInit).body))).toMatchObject({
      metric_type: "latency",
      condition: "above",
      threshold: 5000,
    });
    await waitFor(() => expect(screen.queryByRole("region", { name: "New rule" })).not.toBeInTheDocument());
  });

  it("filters by status from the URL", async () => {
    query = "status=dismissed";
    renderWithProviders(<AlertsCenter />);
    expect(await screen.findByText("Nothing matches these filters.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: /Unread/ }));
    expect(replace).toHaveBeenCalledWith("/en/alerts?status=unread", { scroll: false });
  });

  it("asks signed-out users to sign in", async () => {
    fetchMock.mockImplementation(async () => json({ message: "unauthorized" }, 401));
    renderWithProviders(<AlertsCenter />);
    expect(await screen.findByText("Sign in to manage alerts")).toBeInTheDocument();
  });

  it("explains when the server has no alerts API", async () => {
    fetchMock.mockImplementation(async () => json({ message: "nope" }, 404));
    renderWithProviders(<AlertsCenter />);
    expect(await screen.findByText("Alerts are not available")).toBeInTheDocument();
  });
});
