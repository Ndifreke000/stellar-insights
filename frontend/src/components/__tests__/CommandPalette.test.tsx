import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import { CommandPalette } from "@/components/CommandPalette";
import { RECENT_KEY } from "@/lib/global-search";

const push = vi.fn();
const close = vi.fn();
let isOpen = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push }),
  usePathname: () => "/en/dashboard",
}));
vi.mock("@/contexts/CommandPaletteContext", () => ({
  useCommandPalette: () => ({ isOpen, close, open: vi.fn(), toggle: vi.fn() }),
}));
vi.mock("@/contexts/KeyboardShortcutsContext", () => ({
  useKeyboardShortcuts: () => ({ showHelp: vi.fn() }),
}));
vi.mock("@/contexts/ThemeContext", () => ({
  useTheme: () => ({ theme: "dark", setThemePreference: vi.fn() }),
}));

const page = (data: unknown[]) => ({
  data,
  pagination: { limit: 10, total: data.length, has_next: false, has_prev: false, next_cursor: null, prev_cursor: null, offset: null, next_offset: null, prev_offset: null },
});

const corridor = {
  id: "USDC-XLM", source_asset: "USDC", destination_asset: "XLM", success_rate: 99, total_attempts: 1, successful_payments: 1, failed_payments: 0,
  average_latency_ms: 1, median_latency_ms: 1, p95_latency_ms: 1, p99_latency_ms: 1, liquidity_depth_usd: 1, liquidity_volume_24h_usd: 1,
  liquidity_trend: "stable", average_slippage_bps: 1, health_score: 95, last_updated: "",
};
const anchor = {
  id: "a1", name: "USDC Anchor Co", stellar_account: "GANCHORACCOUNT1234", reliability_score: 99, asset_coverage: 1, failure_rate: 0,
  total_transactions: 1, successful_transactions: 1, failed_transactions: 0, status: "green",
};

let fetchMock: ReturnType<typeof vi.fn>;

beforeEach(() => {
  isOpen = true;
  push.mockClear();
  close.mockClear();
  localStorage.clear();
  fetchMock = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    const body = url.includes("/corridors?") ? page([corridor]) : url.includes("/anchors?") ? page([anchor]) : {};
    return new Response(JSON.stringify(body), { status: 200 });
  });
  vi.stubGlobal("fetch", fetchMock);
});

afterEach(() => vi.unstubAllGlobals());

function type(value: string) {
  fireEvent.change(screen.getByRole("combobox"), { target: { value } });
}

describe("CommandPalette", () => {
  it("renders nothing and fetches nothing while closed", () => {
    isOpen = false;
    renderWithProviders(<CommandPalette />);
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("searches corridors on the backend and anchors locally", async () => {
    renderWithProviders(<CommandPalette />);
    type("usdc");
    expect(await screen.findByRole("option", { name: /USDC → XLM/ })).toBeInTheDocument();
    expect(await screen.findByRole("option", { name: /USDC Anchor Co/ })).toBeInTheDocument();
    expect(screen.getByText("Corridors")).toBeInTheDocument();
    expect(screen.getByText("Anchors")).toBeInTheDocument();
    const corridorCall = fetchMock.mock.calls.map((c) => String(c[0])).find((u) => u.includes("/corridors?"));
    expect(corridorCall).toContain("search=usdc");
  });

  it("opens a result with the keyboard and records it as recent", async () => {
    renderWithProviders(<CommandPalette />);
    type("usdc");
    await screen.findByRole("option", { name: /USDC → XLM/ });
    fireEvent.keyDown(screen.getByRole("combobox"), { key: "Enter" });
    expect(close).toHaveBeenCalled();
    expect(push).toHaveBeenCalledWith("/en/corridors/USDC-XLM");
    expect(JSON.parse(localStorage.getItem(RECENT_KEY) ?? "[]")[0]).toMatchObject({ id: "USDC-XLM" });
  });

  it("shows recent items when the query is empty and can clear them", async () => {
    localStorage.setItem(RECENT_KEY, JSON.stringify([{ kind: "anchor", id: "a1", label: "Recent Anchor", href: "/anchors/GA" }]));
    renderWithProviders(<CommandPalette />);
    expect(screen.getByRole("option", { name: /Recent Anchor/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Clear" }));
    expect(screen.queryByRole("option", { name: /Recent Anchor/ })).not.toBeInTheDocument();
    expect(localStorage.getItem(RECENT_KEY)).toBeNull();
  });

  it("ranks commands by match and moves with the arrow keys", async () => {
    renderWithProviders(<CommandPalette />);
    type("score");
    const option = await screen.findByRole("option", { name: /Anchor Scorecards/ });
    expect(option).toHaveAttribute("aria-selected", "true");
    act(() => {
      fireEvent.keyDown(screen.getByRole("combobox"), { key: "End" });
    });
    await waitFor(() => expect(screen.getAllByRole("option").at(-1)).toHaveAttribute("aria-selected", "true"));
  });

  it("reports no results", async () => {
    fetchMock.mockImplementation(async () => new Response(JSON.stringify(page([])), { status: 200 }));
    renderWithProviders(<CommandPalette />);
    type("qqqqzz");
    expect(await screen.findByText(/No results for/)).toBeInTheDocument();
  });
});
