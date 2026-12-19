import React, { useRef } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { ChartExportButton } from "@/components/charts/ChartExportButton";
import { exportNodeFilter, resolveExportBackground } from "@/lib/chart-export";

const toPng = vi.fn(async () => "data:image/png;base64,x");
vi.mock("html-to-image", () => ({
  toPng: (...args: unknown[]) => toPng(...(args as [])),
  toSvg: vi.fn(async () => "data:image/svg+xml,x"),
  toJpeg: vi.fn(async () => "data:image/jpeg,x"),
}));

const csvMock = vi.fn();
vi.mock("@/lib/csv", async (orig) => {
  const actual = await orig<typeof import("@/lib/csv")>();
  return { ...actual, downloadCsv: (...a: unknown[]) => csvMock(...a) };
});

function Harness({ data }: { data?: { t: string; v: number }[] }) {
  const ref = useRef<HTMLDivElement>(null);
  return (
    <div ref={ref} style={{ backgroundColor: "rgb(1, 2, 3)" }}>
      <ChartExportButton chartRef={ref} chartName="USDC → XLM Volume" data={data} />
    </div>
  );
}

afterEach(() => {
  vi.clearAllMocks();
  document.documentElement.classList.remove("dark");
});

describe("ChartExportButton", () => {
  it("offers CSV only when data is given and downloads it", () => {
    const { rerender } = render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: /Export USDC/ }));
    expect(screen.queryByRole("menuitem", { name: /CSV/ })).not.toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    rerender(<Harness data={[{ t: "2026-01-01", v: 1 }]} />);
    fireEvent.click(screen.getByRole("button", { name: /Export USDC/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: /CSV/ }));
    expect(csvMock).toHaveBeenCalledTimes(1);
    const [csv, name] = csvMock.mock.calls[0];
    expect(csv).toBe("t,v\r\n2026-01-01,1");
    expect(name).toMatch(/^usdc-xlm-volume-\d{4}-\d{2}-\d{2}$/);
  });

  it("focuses the first item and cycles with arrow keys", () => {
    render(<Harness data={[{ t: "a", v: 1 }]} />);
    fireEvent.click(screen.getByRole("button", { name: /Export USDC/ }));
    const items = screen.getAllByRole("menuitem");
    expect(items[0]).toHaveFocus();
    fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowUp" });
    expect(items[2]).toHaveFocus();
  });

  it("exports a PNG on the chart's own background, skipping the controls", async () => {
    vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    render(<Harness />);
    fireEvent.click(screen.getByRole("button", { name: /Export USDC/ }));
    fireEvent.click(screen.getByRole("menuitem", { name: /PNG/ }));
    await waitFor(() => expect(toPng).toHaveBeenCalled());
    const opts = (toPng.mock.calls[0] as unknown[])[1] as { backgroundColor: string };
    expect(opts.backgroundColor).toBe("rgb(1, 2, 3)");
  });
});

describe("chart-export helpers", () => {
  it("falls back to the theme colour when everything is transparent", () => {
    const el = document.createElement("div");
    document.body.appendChild(el);
    expect(resolveExportBackground(el)).toBe("#ffffff");
    document.documentElement.classList.add("dark");
    expect(resolveExportBackground(el)).toBe("#0f172a");
    el.remove();
  });

  it("filters out nodes marked data-export-ignore", () => {
    const keep = document.createElement("div");
    const skip = document.createElement("div");
    skip.dataset.exportIgnore = "";
    expect(exportNodeFilter(keep)).toBe(true);
    expect(exportNodeFilter(skip)).toBe(false);
  });
});
