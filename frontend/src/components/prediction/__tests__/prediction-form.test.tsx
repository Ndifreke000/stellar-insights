import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { renderWithProviders } from "@/test-utils/render";
import PredictionForm from "../prediction-form";

function answerWith(body: unknown) {
  vi.stubGlobal(
    "fetch",
    vi.fn().mockResolvedValue({
      ok: true,
      status: 200,
      statusText: "OK",
      json: async () => body,
      text: async () => JSON.stringify(body),
      headers: new Headers({ "content-type": "application/json" }),
    }),
  );
}

const corridor = {
  id: "USDC:GA->NGN:GB",
  source_asset: "USDC",
  destination_asset: "NGN",
  success_rate: 60,
  total_attempts: 100,
  successful_payments: 60,
  health_score: 50,
};

describe("PredictionForm", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("tells the payer to use another route and shows the checks", async () => {
    answerWith({
      decision: "hold",
      summary: "Failed on: success_rate.",
      checks: [{ name: "success_rate", status: "fail", detail: "60.0% of recent payments succeeded" }],
      corridor,
      alternatives: [{ ...corridor, id: "XLM:native->NGN:GB", source_asset: "XLM", success_rate: 99, health_score: 95 }],
    });
    renderWithProviders(<PredictionForm />);
    fireEvent.click(screen.getByRole("button", { name: /check corridor/i }));

    expect(await screen.findByText("Use another route")).toBeInTheDocument();
    expect(screen.getByText("60.0% of recent payments succeeded")).toBeInTheDocument();
    expect(screen.getByText("99.0%")).toBeInTheDocument();
  });

  it("does not show a success rate when no payments were observed", async () => {
    answerWith({
      decision: "unknown",
      summary: "No recent payments observed on this corridor; no recommendation.",
      checks: [],
      corridor: null,
      alternatives: [],
    });
    renderWithProviders(<PredictionForm />);
    fireEvent.click(screen.getByRole("button", { name: /check corridor/i }));

    expect(await screen.findByText(/no recent payments$/i)).toBeInTheDocument();
    expect(screen.queryByText("0%", { selector: "span.text-4xl" })).not.toBeInTheDocument();
    expect(screen.queryByText("95% interval")).not.toBeInTheDocument();
  });
});
