import type { ReactNode } from "react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import { act, screen, fireEvent, waitFor } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import { generateMockAnchorDetail } from "./fixtures/mockAnchorDetail";

const getAnchorDetail = vi.hoisted(() => vi.fn());

vi.mock("@/lib/api/anchor", () => ({
  getAnchorDetail: (...args: unknown[]) => getAnchorDetail(...args),
}));

vi.mock("@/components/charts/ReliabilityTrend", () => ({
  ReliabilityTrend: () => <div data-testid="reliability-trend" />,
}));
vi.mock("@/components/anchors/AssetPortfolio", () => ({
  AssetPortfolio: ({ assets }: { assets: { asset_code: string }[] }) => (
    <ul>
      {assets.map((a) => (
        <li key={a.asset_code}>{a.asset_code}</li>
      ))}
    </ul>
  ),
}));
vi.mock("@/components/anchors/AnchorHeader", () => ({
  AnchorHeader: ({ anchor }: { anchor: { name: string } }) => <h1>{anchor.name}</h1>,
}));
vi.mock("@/components/ui/BackButton", () => ({ BackButton: () => null }));
vi.mock("@/i18n/navigation", () => ({
  Link: ({ href, children }: { href: string; children: ReactNode }) => <a href={href}>{children}</a>,
}));

import AnchorDetailPage from "@/app/[locale]/anchors/[address]/page";

const ADDRESS = "GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN";

async function renderPage() {
  // The page unwraps `params` with React's use(), so let it resolve inside act.
  await act(async () => {
    renderWithProviders(<AnchorDetailPage params={Promise.resolve({ address: ADDRESS })} />);
  });
}

describe("anchor detail page (#3000)", () => {
  beforeEach(() => getAnchorDetail.mockReset());

  it("API layer no longer exports a mock generator", async () => {
    const anchorApi = await vi.importActual<Record<string, unknown>>("@/lib/api/anchor");
    expect(anchorApi.generateMockAnchorDetail).toBeUndefined();
  });

  it("renders backend values on success", async () => {
    const detail = generateMockAnchorDetail(ADDRESS);
    detail.anchor.name = "Backend Anchor Ltd";
    getAnchorDetail.mockResolvedValue(detail);
    await renderPage();
    expect(await screen.findByRole("heading", { name: "Backend Anchor Ltd" })).toBeTruthy();
    expect(screen.getByText("USDC")).toBeTruthy();
    expect(screen.queryByText("Simulated Anchor Inc.")).toBeNull();
  });

  it("renders the error state with a retry button on API failure", async () => {
    getAnchorDetail.mockRejectedValueOnce(new Error("500"));
    await renderPage();
    expect(await screen.findByText("Error Loading Anchor")).toBeTruthy();
    expect(screen.queryByText("Simulated Anchor Inc.")).toBeNull();

    const detail = generateMockAnchorDetail(ADDRESS);
    detail.anchor.name = "Recovered Anchor";
    getAnchorDetail.mockResolvedValueOnce(detail);
    fireEvent.click(screen.getByRole("button", { name: /retry/i }));
    await waitFor(() => expect(getAnchorDetail).toHaveBeenCalledTimes(2));
    expect(await screen.findByRole("heading", { name: "Recovered Anchor" })).toBeTruthy();
  });
});
