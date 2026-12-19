import React from "react";
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { AlertRuleForm } from "@/components/AlertRuleForm";
import type { AlertRule } from "@/lib/alerts-api";

describe("AlertRuleForm", () => {
  it("submits a valid rule with a live preview", async () => {
    const onSubmit = vi.fn();
    render(<AlertRuleForm onSubmit={onSubmit} onCancel={vi.fn()} defaultCorridorId="USDC->XLM" />);
    expect(screen.getByText("Success rate below 95% on USDC->XLM")).toBeInTheDocument();
    fireEvent.change(screen.getByLabelText(/Threshold/), { target: { value: "90" } });
    fireEvent.click(screen.getByLabelText("Email"));
    fireEvent.click(screen.getByRole("button", { name: "Create rule" }));
    await waitFor(() =>
      expect(onSubmit).toHaveBeenCalledWith({
        metric_type: "success_rate",
        condition: "below",
        threshold: 90,
        notify_email: true,
        notify_webhook: false,
        notify_in_app: true,
        corridor_id: "USDC->XLM",
      }),
    );
  });

  it("switches to the metric's defaults for new rules", () => {
    render(<AlertRuleForm onSubmit={vi.fn()} onCancel={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Metric"), { target: { value: "latency" } });
    expect(screen.getByLabelText(/Threshold/)).toHaveValue(5000);
    expect(screen.getByLabelText("Condition")).toHaveValue("above");
  });

  it("blocks invalid input with field errors", async () => {
    const onSubmit = vi.fn();
    render(<AlertRuleForm onSubmit={onSubmit} onCancel={vi.fn()} />);
    fireEvent.change(screen.getByLabelText(/Threshold/), { target: { value: "150" } });
    fireEvent.click(screen.getByLabelText("In-app"));
    fireEvent.click(screen.getByRole("button", { name: "Create rule" }));
    expect(await screen.findByText(/cannot exceed 100%/)).toBeInTheDocument();
    expect(screen.getByText(/at least one way/)).toBeInTheDocument();
    expect(screen.getByLabelText(/Threshold/)).toHaveAttribute("aria-invalid", "true");
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("keeps an edited rule's values and shows server errors", async () => {
    const rule: AlertRule = {
      id: "r", user_id: "u", metric_type: "latency", condition: "above", threshold: 8000,
      notify_email: false, notify_webhook: true, notify_in_app: false, is_active: true, created_at: "", updated_at: "",
    };
    const onSubmit = vi.fn().mockRejectedValue(new Error("threshold must be non-negative"));
    render(<AlertRuleForm initialData={rule} onSubmit={onSubmit} onCancel={vi.fn()} />);
    expect(screen.getByLabelText(/Threshold/)).toHaveValue(8000);
    expect(screen.getByLabelText("Webhook")).toBeChecked();
    fireEvent.click(screen.getByRole("button", { name: "Update rule" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("threshold must be non-negative");
  });
});
