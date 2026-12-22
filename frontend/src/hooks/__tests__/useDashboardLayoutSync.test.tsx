import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useDashboardLayoutSync } from "@/hooks/useDashboardLayoutSync";
import { toServerLayout, withLocalSizes } from "@/lib/preferences-api";

function wrapper() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const Wrapper = ({ children }: { children: React.ReactNode }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>;
  Wrapper.displayName = "QueryClientWrapper";
  return Wrapper;
}

const json = (b: unknown, status = 200) => new Response(JSON.stringify(b), { status });
let fetchMock: ReturnType<typeof vi.fn>;

beforeEach(() => {
  localStorage.clear();
  fetchMock = vi.fn();
  vi.stubGlobal("fetch", fetchMock);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("preferences helpers", () => {
  it("strips sizes, renumbers and drops invalid ids for the server", () => {
    expect(
      toServerLayout([
        { id: "b", visible: false, order: 7, size: "full" },
        { id: "bad id!", visible: true, order: 0 },
        { id: "a", visible: true, order: 2 },
      ]),
    ).toEqual([
      { id: "a", visible: true, order: 0 },
      { id: "b", visible: false, order: 1 },
    ]);
  });

  it("re-attaches local sizes", () => {
    expect(withLocalSizes([{ id: "a", visible: true, order: 0 }], [{ id: "a", visible: false, order: 3, size: "lg" }])).toEqual([
      { id: "a", visible: true, order: 0, size: "lg" },
    ]);
    expect(withLocalSizes([{ id: "a", visible: true, order: 0 }], null)).toEqual([{ id: "a", visible: true, order: 0 }]);
  });
});

describe("useDashboardLayoutSync", () => {
  it("stays local and never calls the API when signed out", () => {
    const { result } = renderHook(() => useDashboardLayoutSync("k"), { wrapper: wrapper() });
    expect(result.current.status).toBe("local");
    act(() => result.current.onLayoutChange([{ id: "a", visible: true, order: 0 }]));
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("adopts the server layout with local sizes, then saves debounced changes keeping other prefs", async () => {
    localStorage.setItem("auth_token", "jwt");
    localStorage.setItem("k", JSON.stringify([{ id: "a", visible: true, order: 0, size: "lg" }]));
    fetchMock.mockImplementation(async (url: string, init?: RequestInit) => {
      if (init?.method === "PUT") return json({ ...JSON.parse(String(init.body)), updated_at: "now" });
      return json({ dashboard_layout: [{ id: "a", visible: false, order: 0 }], favorite_corridors: ["USDC->XLM"], default_window: "7d", updated_at: "t" });
    });

    const { result } = renderHook(() => useDashboardLayoutSync("k", 10), { wrapper: wrapper() });
    await waitFor(() => expect(result.current.status).toBe("synced"));
    expect(result.current.remoteLayout).toEqual([{ id: "a", visible: false, order: 0, size: "lg" }]);
    expect(fetchMock.mock.calls[0][0]).toBe("http://localhost:8080/api/users/me/preferences");
    expect((fetchMock.mock.calls[0][1] as RequestInit).headers).toMatchObject({ Authorization: "Bearer jwt" });

    act(() => {
      result.current.onLayoutChange([{ id: "a", visible: true, order: 0, size: "md" }]);
      result.current.onLayoutChange([{ id: "a", visible: true, order: 0, size: "sm" }, { id: "b", visible: true, order: 1 }]);
    });
    await waitFor(() => expect(fetchMock.mock.calls.filter((c) => (c[1] as RequestInit)?.method === "PUT")).toHaveLength(1));
    const put = fetchMock.mock.calls.find((c) => (c[1] as RequestInit)?.method === "PUT")!;
    expect(JSON.parse(String((put[1] as RequestInit).body))).toEqual({
      dashboard_layout: [
        { id: "a", visible: true, order: 0 },
        { id: "b", visible: true, order: 1 },
      ],
      favorite_corridors: ["USDC->XLM"],
      default_window: "7d",
    });
    await waitFor(() => expect(result.current.status).toBe("synced"));
  });

  it("treats an empty server layout as never saved and reports save failures", async () => {
    localStorage.setItem("auth_token", "jwt");
    fetchMock.mockImplementation(async (_url: string, init?: RequestInit) =>
      init?.method === "PUT" ? json({ message: "bad" }, 400) : json({ dashboard_layout: [], favorite_corridors: [], updated_at: null }),
    );
    const { result } = renderHook(() => useDashboardLayoutSync("k", 10), { wrapper: wrapper() });
    await waitFor(() => expect(result.current.status).toBe("synced"));
    expect(result.current.remoteLayout).toBeUndefined();
    act(() => result.current.onLayoutChange([{ id: "a", visible: true, order: 0 }]));
    await waitFor(() => expect(result.current.status).toBe("error"));
  });
});
