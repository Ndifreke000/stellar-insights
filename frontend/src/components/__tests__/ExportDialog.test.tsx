import React from "react";
import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { render, screen, fireEvent, within } from "@testing-library/react";
import { ExportDialog } from "../ExportDialog";

const costHeaders = (estimate: string, remaining: string) => ({
  "x-cost-estimate": estimate,
  "x-remaining-budget": remaining,
  "x-total-budget": "100",
  "x-tier": "Anonymous",
  "x-budget-refresh-at": "1790000000",
});

const quotaResponse = (estimate: string, remaining: string) =>
  new Response(
    JSON.stringify({ error: "RATE_LIMITED", code: "INSUFFICIENT_BUDGET", message: "raw backend text" }),
    { status: 429, headers: { "content-type": "application/json", ...costHeaders(estimate, remaining) } },
  );

const fetchMock = vi.fn();
const onClose = vi.fn();
let downloads: string[] = [];

const startExport = () => fireEvent.click(screen.getByRole("button", { name: /start export/i }));
const renderDialog = () =>
  render(<ExportDialog isOpen onClose={onClose} type="anchors" title="Stellar Anchors" />);

describe("ExportDialog (#3080)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    downloads = [];
    vi.stubGlobal("fetch", fetchMock);
    URL.createObjectURL = vi.fn(() => "blob:export");
    URL.revokeObjectURL = vi.fn();
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      downloads.push(this.download);
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it.each([
    ["CSV", "csv", "csv"],
    ["JSON", "json", "json"],
    ["XLSX", "excel", "xlsx"],
  ])("downloads %s from the backend with a single request", async (label, format, extension) => {
    fetchMock.mockResolvedValue(new Response("data", { status: 200, headers: costHeaders("2.5", "97.5") }));
    renderDialog();
    fireEvent.click(screen.getByRole("button", { name: label }));
    expect(screen.getByRole("button", { name: label })).toHaveAttribute("aria-pressed", "true");
    startExport();

    await screen.findByText("DATA RECEIVED");
    // Every request is charged, so there must be no extra HEAD probe.
    expect(fetchMock).toHaveBeenCalledTimes(1);
    const url = new URL(fetchMock.mock.calls[0][0]);
    expect(url.pathname).toMatch(/\/export\/anchors$/);
    expect(url.searchParams.get("format")).toBe(format);
    expect(downloads).toEqual([`anchors_export.${extension}`]);
  });

  it("shows what the export cost and the budget left", async () => {
    fetchMock.mockResolvedValue(new Response("data", { status: 200, headers: costHeaders("2.5", "97.5") }));
    renderDialog();
    startExport();

    const cost = within(await screen.findByTestId("export-cost"));
    expect(cost.getByText("Export cost: 2.5 units")).toBeInTheDocument();
    expect(cost.getByText("Budget left: 97.5 of 100 (Anonymous tier)")).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
  });

  it("explains a quota error and saves nothing", async () => {
    fetchMock.mockResolvedValue(quotaResponse("40", "15"));
    renderDialog();
    startExport();

    expect(await screen.findByText(/^This export costs 40 units and you have 15 left\. Your budget refreshes on/)).toBeInTheDocument();
    expect(screen.getByTestId("export-cost")).toHaveTextContent("Budget left: 15 of 100");
    expect(downloads).toEqual([]);
    expect(screen.getByRole("button", { name: /start export/i })).toBeEnabled();
  });

  it("says waiting will not help when the export costs more than the whole budget", async () => {
    fetchMock.mockResolvedValue(quotaResponse("10030", "100"));
    renderDialog();
    startExport();

    expect(
      await screen.findByText("This export costs 10,030 units, more than your full budget of 100. Waiting will not help."),
    ).toBeInTheDocument();
  });

  it("shows other backend errors and hides cost when no cost headers are sent", async () => {
    fetchMock.mockResolvedValue(
      new Response(JSON.stringify({ error: { code: "RANGE_TOO_WIDE", message: "Exports are limited to 90 days" } }), {
        status: 400,
      }),
    );
    renderDialog();
    startExport();

    expect(await screen.findByText("Exports are limited to 90 days")).toBeInTheDocument();
    expect(screen.queryByTestId("export-cost")).not.toBeInTheDocument();
  });

  it("clears the previous result when closed", async () => {
    fetchMock.mockResolvedValue(quotaResponse("40", "15"));
    renderDialog();
    startExport();
    await screen.findByTestId("export-cost");
    fireEvent.click(screen.getByRole("button", { name: "Close export dialog" }));

    expect(onClose).toHaveBeenCalled();
    expect(screen.queryByTestId("export-cost")).not.toBeInTheDocument();
  });
});
