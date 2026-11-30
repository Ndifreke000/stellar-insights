import React from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent } from "@testing-library/react";
import { AdvancedFilterPanel, applyFilters } from "@/components/AdvancedFilterPanel";

const fields = [{ key: "name", label: "Name", type: "text" as const }];

describe("AdvancedFilterPanel", () => {
  it("seeds the search box from initialQuery and reports it to the parent", () => {
    const onChange = vi.fn();
    render(<AdvancedFilterPanel fields={fields} onChange={onChange} initialQuery="USDC" placeholder="Search" />);
    expect(screen.getByPlaceholderText("Search")).toHaveValue("USDC");
    expect(onChange).toHaveBeenCalledWith({ query: "USDC", filters: [] });
  });

  it("reports typed queries", () => {
    const onChange = vi.fn();
    render(<AdvancedFilterPanel fields={fields} onChange={onChange} placeholder="Search" />);
    fireEvent.change(screen.getByPlaceholderText("Search"), { target: { value: "xlm" } });
    expect(onChange).toHaveBeenLastCalledWith({ query: "xlm", filters: [] });
  });

  it("applyFilters matches the free-text query", () => {
    const rows = [{ name: "USDC" }, { name: "EURC" }];
    expect(applyFilters(rows, { query: "eur", filters: [] })).toEqual([{ name: "EURC" }]);
  });
});
