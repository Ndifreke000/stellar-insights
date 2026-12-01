import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import { ApiKeyUsagePanel } from "@/components/developer/ApiKeyUsagePanel";
import { apiOrigin, type ApiKeyInfo } from "@/lib/api-keys";

const key = (id: string, over: Partial<ApiKeyInfo> = {}): ApiKeyInfo => ({
  id, name: `Key ${id}`, key_prefix: `si_${id}`, wallet_address: "G", scopes: "read", status: "active",
  created_at: "", last_used_at: null, expires_at: null, revoked_at: null, ...over,
});

const usage = {
  key_id: "k1", window: "7d", from: "", to: "", total_requests: 1200, error_requests: 24, error_rate: 2, rate_limited_requests: 3,
  avg_latency_ms: 120.4, p95_latency_ms: 480, last_used_at: null,
  by_day: [{ date: "2026-05-01", requests: 600, errors: 12 }, { date: "2026-05-02", requests: 600, errors: 12 }],
  top_routes: [{ method: "GET", route: "/api/corridors", requests: 900, errors: 4, avg_latency_ms: 90 }],
  status_codes: [{ status_code: 200, requests: 1176 }, { status_code: 429, requests: 3 }],
  recent: [{ method: "GET", route: "/api/anchors", status_code: 500, latency_ms: 30, created_at: "2026-05-02T10:00:00Z" }],
};

let fetchMock: ReturnType<typeof vi.fn>;
beforeEach(() => {
  fetchMock = vi.fn(async () => new Response(JSON.stringify(usage)));
  vi.stubGlobal("fetch", fetchMock);
});
afterEach(() => vi.unstubAllGlobals());

describe("apiOrigin", () => {
  it("strips a trailing /api and slashes", () => {
    expect(apiOrigin("http://h/api")).toBe("http://h");
    expect(apiOrigin("http://h/api/")).toBe("http://h");
    expect(apiOrigin("http://h")).toBe("http://h");
    expect(apiOrigin("http://h/apis")).toBe("http://h/apis");
  });
});

describe("ApiKeyUsagePanel", () => {
  it("loads usage for the first active key with the session token", async () => {
    renderWithProviders(<ApiKeyUsagePanel authToken="sess" keys={[key("k0", { revoked_at: "x" }), key("k1"), key("k2")]} />);
    expect(await screen.findByText("1,200")).toBeInTheDocument();
    expect(screen.getByText("2.0%")).toBeInTheDocument();
    expect(screen.getByText("120ms / 480ms")).toBeInTheDocument();
    expect(screen.getByText("2026-05-01: 600 requests, 12 errors")).toBeInTheDocument();
    const [url, init] = fetchMock.mock.calls[0];
    expect(url).toBe("http://localhost:8080/api/api-keys/k1/usage?window=7d");
    expect((init as RequestInit).headers).toMatchObject({ Authorization: "Bearer sess" });
    expect(screen.queryByRole("option", { name: /Key k0/ })).not.toBeInTheDocument();
  });

  it("switches key and window", async () => {
    renderWithProviders(<ApiKeyUsagePanel authToken="sess" keys={[key("k1"), key("k2")]} />);
    await screen.findByText("1,200");
    fireEvent.change(screen.getByRole("combobox"), { target: { value: "k2" } });
    fireEvent.click(screen.getByRole("radio", { name: "30d" }));
    await waitFor(() =>
      expect(fetchMock.mock.calls.map((c) => c[0])).toContain("http://localhost:8080/api/api-keys/k2/usage?window=30d"),
    );
  });

  it("shows empty and error states, and nothing without usable keys", async () => {
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ ...usage, total_requests: 0 })));
    const { unmount } = renderWithProviders(<ApiKeyUsagePanel authToken="s" keys={[key("k1")]} />);
    expect(await screen.findByText(/No requests with this key/)).toBeInTheDocument();
    unmount();

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({ message: "Not found" }), { status: 404 }));
    const r2 = renderWithProviders(<ApiKeyUsagePanel authToken="s" keys={[key("k9")]} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Not found");
    r2.unmount();

    const { container } = renderWithProviders(<ApiKeyUsagePanel authToken="s" keys={[key("k1", { revoked_at: "x" })]} />);
    expect(container).toBeEmptyDOMElement();
  });
});
