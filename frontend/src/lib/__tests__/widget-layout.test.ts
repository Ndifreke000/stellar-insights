import { describe, expect, it } from "vitest";
import {
  defaultLayout,
  exportLayout,
  importLayout,
  mergeLayout,
  moveWidget,
  reorderWidget,
  resizeWidget,
  sortedLayout,
  toggleWidget,
  visibleCount,
} from "@/lib/widget-layout";

const defs = [
  { id: "a", defaultSize: "lg" as const },
  { id: "b" },
  { id: "c", defaultVisible: false },
];

const ids = (l: { id: string }[]) => sortedLayout(l as never).map((w: { id: string }) => w.id);

describe("defaultLayout", () => {
  it("uses definition defaults", () => {
    expect(defaultLayout(defs)).toEqual([
      { id: "a", visible: true, order: 0, size: "lg" },
      { id: "b", visible: true, order: 1, size: "sm" },
      { id: "c", visible: false, order: 2, size: "sm" },
    ]);
  });
});

describe("mergeLayout", () => {
  it("keeps saved order, drops unknown/duplicate entries, appends new widgets", () => {
    const merged = mergeLayout(
      [
        { id: "b", visible: false, order: 5, size: "full" },
        { id: "zzz", visible: true, order: 0 },
        { id: "a", visible: true, order: 9, size: "huge" },
        { id: "b", visible: true, order: 1 },
        "junk",
      ],
      defs,
    );
    expect(merged).toEqual([
      { id: "b", visible: false, order: 0, size: "full" },
      { id: "a", visible: true, order: 1, size: "lg" },
      { id: "c", visible: false, order: 2, size: "sm" },
    ]);
  });

  it("falls back to defaults for non-arrays", () => {
    expect(mergeLayout({ nope: 1 }, defs)).toEqual(defaultLayout(defs));
  });
});

describe("mutations", () => {
  const base = defaultLayout(defs);

  it("toggles, resizes and counts visible widgets", () => {
    expect(visibleCount(base)).toBe(2);
    expect(visibleCount(toggleWidget(base, "c"))).toBe(3);
    expect(resizeWidget(base, "b", "md").find((w) => w.id === "b")?.size).toBe("md");
  });

  it("reorders by drag and drop", () => {
    expect(ids(reorderWidget(base, "c", "a"))).toEqual(["c", "a", "b"]);
    expect(reorderWidget(base, "a", "a")).toBe(base);
    expect(reorderWidget(base, "x", "a")).toBe(base);
  });

  it("moves one step and stops at the edges", () => {
    expect(ids(moveWidget(base, "b", -1))).toEqual(["b", "a", "c"]);
    expect(ids(moveWidget(base, "b", 1))).toEqual(["a", "c", "b"]);
    expect(moveWidget(base, "a", -1)).toBe(base);
    expect(moveWidget(base, "c", 1)).toBe(base);
  });

  it("never mutates its input", () => {
    const snapshot = JSON.stringify(base);
    toggleWidget(base, "a");
    reorderWidget(base, "c", "a");
    moveWidget(base, "b", 1);
    resizeWidget(base, "a", "sm");
    expect(JSON.stringify(base)).toBe(snapshot);
  });
});

describe("import / export", () => {
  it("round-trips through JSON", () => {
    const layout = moveWidget(resizeWidget(defaultLayout(defs), "b", "full"), "c", -1);
    expect(importLayout(exportLayout(layout), defs)).toEqual(sortedLayout(layout));
  });

  it("accepts a bare array", () => {
    expect(ids(importLayout(JSON.stringify([{ id: "c", order: 0 }]), defs))).toEqual(["c", "a", "b"]);
  });

  it("rejects bad input with readable errors", () => {
    expect(() => importLayout("{", defs)).toThrow(/not valid JSON/);
    expect(() => importLayout('{"x":1}', defs)).toThrow(/does not contain/);
    expect(() => importLayout('[{"id":"nope"}]', defs)).toThrow(/None of the widgets/);
  });
});
