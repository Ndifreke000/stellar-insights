import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import { LivePaymentsWidget, summarizePayments } from "@/components/dashboard/widgets/LivePaymentsWidget";
import { AnomaliesWidget } from "@/components/dashboard/widgets/AnomaliesWidget";
import type { NewPayment } from "@/hooks/useRealtimeCorridors";

vi.mock("@/i18n/navigation", () => ({
  Link: ({ href, children, ...rest }: { href: string; children: React.ReactNode }) => <a href={href} {...rest}>{children}</a>,
}));

const pay = (over: Partial<NewPayment>): NewPayment => ({
  corridor_id: "USDC->XLM",
  amount: 10,
  successful: true,
  timestamp: "2026-05-01T12:00:00Z",
  ...over,
});

describe("LivePaymentsWidget", () => {
  it("summarises the stream", () => {
    expect(summarizePayments([pay({}), pay({ successful: false, amount: 30 }), pay({ amount: Number.NaN })])).toEqual({
      count: 2,
      successRate: 50,
      volume: 40,
    });
    expect(summarizePayments([]).successRate).toBeUndefined();
  });

  it("lists payments with status for screen readers and corridor links", () => {
    render(<LivePaymentsWidget connected payments={[pay({ id: "1" }), pay({ id: "2", successful: false })]} />);
    expect(screen.getByText("Streaming")).toBeInTheDocument();
    expect(screen.getByText("Failed:")).toBeInTheDocument();
    expect(screen.getAllByRole("link")[0]).toHaveAttribute("href", "/corridors/USDC-%3EXLM");
    expect(screen.getByText("50.0%")).toBeInTheDocument();
  });

  it("explains the empty and offline states", () => {
    const { rerender } = render(<LivePaymentsWidget connected payments={[]} />);
    expect(screen.getByText(/Waiting for payments/)).toBeInTheDocument();
    rerender(<LivePaymentsWidget connected={false} payments={[]} />);
    expect(screen.getByText("Offline")).toBeInTheDocument();
  });
});

describe("AnomaliesWidget", () => {
  let fetchMock: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    fetchMock = vi.fn(async () =>
      new Response(
        JSON.stringify({
          corridor_key: null, threshold: 3.5, detect_hours: 24, from: "", to: "", corridors_scanned: 12, generated_at: "",
          anomalies: [
            { corridor_key: "EURC->XLM", metric: "latency", hour: "2026-05-01T09:00:00Z", observed: 9000, expected: 3000, robust_z: 5, direction: "spike", severity: "high", adverse: true, explanation: "Latency tripled" },
          ],
        }),
      ),
    );
    vi.stubGlobal("fetch", fetchMock);
  });
  afterEach(() => vi.unstubAllGlobals());

  it("shows network anomalies with corridor links and toggles the adverse filter", async () => {
    renderWithProviders(<AnomaliesWidget />);
    expect(await screen.findByText("Latency tripled")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "EURC->XLM" })).toHaveAttribute("href", "/corridors/EURC-%3EXLM");
    expect(String(fetchMock.mock.calls[0][0])).toContain("adverse_only=true");
    fireEvent.click(screen.getByRole("checkbox", { name: /Harmful only/ }));
    await waitFor(() => expect(fetchMock.mock.calls.some((c) => !String(c[0]).includes("adverse_only"))).toBe(true));
  });

  it("offers a retry when detection fails", async () => {
    fetchMock.mockImplementation(async () => new Response("{}", { status: 500 }));
    renderWithProviders(<AnomaliesWidget />);
    expect(await screen.findByText(/Anomaly detection is unavailable/, {}, { timeout: 4000 })).toBeInTheDocument();
  });
});
