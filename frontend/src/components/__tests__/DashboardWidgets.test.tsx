import React, { useState } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import {
  CustomiseButton,
  WidgetCustomizer,
  WidgetGrid,
  WidgetProvider,
  type WidgetDefinition,
} from "@/components/DashboardWidgets";

const defs: WidgetDefinition[] = [
  { id: "a", title: "Alpha", description: "first", defaultSize: "lg" },
  { id: "b", title: "Beta", description: "second" },
  { id: "c", title: "Gamma", description: "third", defaultVisible: false },
];

function Dashboard({ onLayoutChange, remoteLayout }: { onLayoutChange?: (l: unknown) => void; remoteLayout?: unknown }) {
  const [open, setOpen] = useState(false);
  return (
    <WidgetProvider definitions={defs} storageKey="test_layout" onLayoutChange={onLayoutChange} remoteLayout={remoteLayout}>
      <CustomiseButton onClick={() => setOpen(true)} />
      <WidgetGrid definitions={defs} renderWidget={(id) => <div>widget-{id}</div>} />
      <WidgetCustomizer definitions={defs} isOpen={open} onClose={() => setOpen(false)} />
    </WidgetProvider>
  );
}

const shownWidgets = () => screen.getAllByText(/^widget-/).map((el) => el.textContent);

beforeEach(() => localStorage.clear());

describe("dashboard widgets", () => {
  it("renders visible widgets with their size and an accurate count", async () => {
    render(<Dashboard />);
    await waitFor(() => expect(shownWidgets()).toEqual(["widget-a", "widget-b"]));
    expect(screen.getByRole("region", { name: "Alpha" })).toHaveClass("lg:col-span-8");
    expect(screen.getByRole("button", { name: /2 of 3 shown/ })).toBeInTheDocument();
  });

  it("reorders, resizes and toggles from the keyboard-accessible customizer and persists", async () => {
    const onChange = vi.fn();
    render(<Dashboard onLayoutChange={onChange} />);
    await waitFor(() => expect(shownWidgets()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: /Customise dashboard widgets/ }));
    const dialog = screen.getByRole("dialog", { name: "Customise Widgets" });

    fireEvent.click(within(dialog).getByRole("button", { name: "Move Beta up" }));
    expect(shownWidgets()).toEqual(["widget-b", "widget-a"]);
    expect(within(dialog).getByRole("button", { name: "Move Beta up" })).toBeDisabled();

    fireEvent.change(within(dialog).getByRole("combobox", { name: "Beta size" }), { target: { value: "full" } });
    expect(screen.getByRole("region", { name: "Beta" })).toHaveClass("lg:col-span-12");

    fireEvent.click(within(dialog).getByRole("button", { name: "Show Gamma widget" }));
    expect(shownWidgets()).toContain("widget-c");

    const saved = JSON.parse(localStorage.getItem("test_layout") ?? "[]");
    expect(saved.find((w: { id: string }) => w.id === "b")).toMatchObject({ order: 0, size: "full" });
    await waitFor(() => expect(onChange).toHaveBeenCalledTimes(3));

    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("restores a saved layout and shows an empty state when everything is hidden", async () => {
    localStorage.setItem("test_layout", JSON.stringify([{ id: "a", visible: false, order: 0 }, { id: "b", visible: false, order: 1 }]));
    render(<Dashboard />);
    expect(await screen.findByText(/All widgets are hidden/)).toBeInTheDocument();
  });

  it("adopts a server layout when one is provided", async () => {
    render(<Dashboard remoteLayout={[{ id: "c", visible: true, order: 0, size: "md" }]} />);
    await waitFor(() => expect(shownWidgets()).toEqual(["widget-c", "widget-a", "widget-b"]));
  });

  it("imports a layout file and reports bad files", async () => {
    render(<Dashboard />);
    await waitFor(() => expect(shownWidgets()).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: /Customise dashboard widgets/ }));
    const input = screen.getByLabelText("Import layout file") as HTMLInputElement;

    const bad = new File(["{oops"], "l.json", { type: "application/json" });
    await act(async () => {
      fireEvent.change(input, { target: { files: [bad] } });
    });
    expect(await screen.findByRole("alert")).toHaveTextContent(/not valid JSON/);

    const good = new File([JSON.stringify({ version: 1, widgets: [{ id: "b", visible: true, order: 0 }, { id: "a", visible: false, order: 1 }] })], "l.json");
    await act(async () => {
      fireEvent.change(input, { target: { files: [good] } });
    });
    await waitFor(() => expect(shownWidgets()).toEqual(["widget-b"]));
  });
});
