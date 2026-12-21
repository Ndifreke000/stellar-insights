import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen } from "@testing-library/react";
import * as fs from "fs";
import * as path from "path";
import { generateMockCorridorData } from "@/__tests__/fixtures/generateMockCorridorData";

let query = "ids=good,bad";
const corridorDetails = vi.fn();

vi.mock("next/navigation", () => ({
  useSearchParams: () => new URLSearchParams(query),
}));
vi.mock("@/i18n/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  Link: ({ href, children }: { href: string; children: React.ReactNode }) => <a href={href}>{children}</a>,
}));
vi.mock("@/components/layout", () => ({
  MainLayout: ({ children }: { children: React.ReactNode }) => <>{children}</>,
}));
vi.mock("@/lib/react-query/queries", () => ({
  useCorridorDetails: (ids: string[]) => corridorDetails(ids),
}));
vi.mock("@/components/corridors/CorridorCompareCharts", () => ({
  SuccessRateCompareChart: () => null,
  VolumeCompareChart: () => null,
  SlippageCompareChart: () => null,
}));
vi.mock("@/components/corridors/CorridorCompareCards", () => ({
  CorridorCompareCards: ({ corridors }: { corridors: { id: string }[] }) => (
    <div data-testid="compared">{corridors.map((c) => c.id).join(",")}</div>
  ),
  BestTimeToTransact: () => null,
}));
vi.mock("@/components/CorridorComparisonTable", () => ({
  CorridorComparisonTable: () => null,
}));

import ComparePage from "../page";

describe("corridor compare page (#2997)", () => {
  beforeEach(() => {
    query = "ids=good,bad";
    corridorDetails.mockReset();
  });

  it("shows an error card for a failed lookup instead of mock data", () => {
    corridorDetails.mockReturnValue({
      data: [generateMockCorridorData("good"), undefined],
      errors: [null, new Error("404 Not Found")],
      isPending: false,
    });
    render(<ComparePage />);
    expect(screen.getByTestId("compared").textContent).toBe("good");
    const cards = screen.getAllByTestId("corridor-load-error");
    expect(cards).toHaveLength(1);
    expect(cards[0].textContent).toContain("bad");
    expect(cards[0].textContent).toContain("404 Not Found");
  });

  it("shows an empty state when no corridor could be loaded", () => {
    query = "ids=bad";
    corridorDetails.mockReturnValue({ data: [undefined], errors: [new Error("boom")], isPending: false });
    render(<ComparePage />);
    expect(screen.queryByTestId("compared")).toBeNull();
    expect(screen.getByText(/nothing\s+to compare yet/)).toBeTruthy();
  });

  it("does not import mock generators", () => {
    const src = fs.readFileSync(path.join(__dirname, "..", "page.tsx"), "utf8");
    expect(src).not.toMatch(/generateMock|__tests__|fixtures/);
  });
});
