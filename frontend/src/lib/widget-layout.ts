/**
 * Pure dashboard widget-layout logic: defaults, merge with saved layouts,
 * reorder, move, resize, plus validated import/export so a layout can be
 * saved per device, synced per user, or shared as JSON.
 */

export type WidgetSize = "sm" | "md" | "lg" | "full";

export const WIDGET_SIZES: WidgetSize[] = ["sm", "md", "lg", "full"];

/** Tailwind classes per size on the 12-column grid. */
export const SIZE_CLASS: Record<WidgetSize, string> = {
  sm: "lg:col-span-4",
  md: "lg:col-span-6",
  lg: "lg:col-span-8",
  full: "lg:col-span-12",
};

export const SIZE_LABEL: Record<WidgetSize, string> = {
  sm: "Small",
  md: "Medium",
  lg: "Large",
  full: "Full width",
};

export interface WidgetDefinitionLike {
  id: string;
  defaultVisible?: boolean;
  defaultSize?: WidgetSize;
}

export interface WidgetLayout {
  id: string;
  visible: boolean;
  order: number;
  size?: WidgetSize;
}

export const LAYOUT_VERSION = 1;

export function defaultLayout(defs: WidgetDefinitionLike[]): WidgetLayout[] {
  return defs.map((d, i) => ({
    id: d.id,
    visible: d.defaultVisible ?? true,
    order: i,
    size: d.defaultSize ?? "sm",
  }));
}

function isSize(v: unknown): v is WidgetSize {
  return typeof v === "string" && (WIDGET_SIZES as string[]).includes(v);
}

/**
 * Reconcile a saved layout with the current definitions: drop unknown or
 * duplicate ids, fix bad fields, append new widgets, and renumber orders.
 */
export function mergeLayout(saved: unknown, defs: WidgetDefinitionLike[]): WidgetLayout[] {
  if (!Array.isArray(saved)) return defaultLayout(defs);
  const known = new Map(defs.map((d) => [d.id, d]));
  const seen = new Set<string>();
  const kept: WidgetLayout[] = [];
  for (const raw of saved) {
    if (!raw || typeof raw !== "object") continue;
    const r = raw as Record<string, unknown>;
    if (typeof r.id !== "string" || !known.has(r.id) || seen.has(r.id)) continue;
    seen.add(r.id);
    const def = known.get(r.id)!;
    kept.push({
      id: r.id,
      visible: typeof r.visible === "boolean" ? r.visible : (def.defaultVisible ?? true),
      order: typeof r.order === "number" && Number.isFinite(r.order) ? r.order : Number.MAX_SAFE_INTEGER,
      size: isSize(r.size) ? r.size : (def.defaultSize ?? "sm"),
    });
  }
  kept.sort((a, b) => a.order - b.order);
  for (const d of defs) {
    if (!seen.has(d.id)) {
      kept.push({ id: d.id, visible: d.defaultVisible ?? true, order: 0, size: d.defaultSize ?? "sm" });
    }
  }
  return kept.map((w, i) => ({ ...w, order: i }));
}

export function sortedLayout(layout: WidgetLayout[]): WidgetLayout[] {
  return [...layout].sort((a, b) => a.order - b.order);
}

export function toggleWidget(layout: WidgetLayout[], id: string): WidgetLayout[] {
  return layout.map((w) => (w.id === id ? { ...w, visible: !w.visible } : w));
}

/** Move `dragId` into `dropId`'s position (drag and drop). */
export function reorderWidget(layout: WidgetLayout[], dragId: string, dropId: string): WidgetLayout[] {
  if (dragId === dropId) return layout;
  const sorted = sortedLayout(layout);
  const from = sorted.findIndex((w) => w.id === dragId);
  const to = sorted.findIndex((w) => w.id === dropId);
  if (from === -1 || to === -1) return layout;
  const [moved] = sorted.splice(from, 1);
  sorted.splice(to, 0, moved);
  return sorted.map((w, i) => ({ ...w, order: i }));
}

/** Move a widget one step (keyboard-accessible alternative to drag and drop). */
export function moveWidget(layout: WidgetLayout[], id: string, delta: -1 | 1): WidgetLayout[] {
  const sorted = sortedLayout(layout);
  const from = sorted.findIndex((w) => w.id === id);
  const to = from + delta;
  if (from === -1 || to < 0 || to >= sorted.length) return layout;
  return reorderWidget(layout, id, sorted[to].id);
}

export function resizeWidget(layout: WidgetLayout[], id: string, size: WidgetSize): WidgetLayout[] {
  return layout.map((w) => (w.id === id ? { ...w, size } : w));
}

export function visibleCount(layout: WidgetLayout[]): number {
  return layout.filter((w) => w.visible).length;
}

// ── Import / export ──────────────────────────────────────────────────────────

export interface LayoutFile {
  version: number;
  widgets: WidgetLayout[];
}

export function exportLayout(layout: WidgetLayout[]): string {
  const file: LayoutFile = { version: LAYOUT_VERSION, widgets: sortedLayout(layout) };
  return JSON.stringify(file, null, 2);
}

/**
 * Parse a layout JSON (a `{version, widgets}` file or a bare array) and
 * reconcile it with the current widgets. Throws a readable error when the
 * text is not a layout.
 */
export function importLayout(text: string, defs: WidgetDefinitionLike[]): WidgetLayout[] {
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw new Error("That file is not valid JSON.");
  }
  const widgets = Array.isArray(parsed) ? parsed : (parsed as { widgets?: unknown } | null)?.widgets;
  if (!Array.isArray(widgets)) throw new Error("That file does not contain a widget layout.");
  const known = new Set(defs.map((d) => d.id));
  const matches = widgets.filter(
    (w) => w && typeof w === "object" && known.has((w as { id?: unknown }).id as string),
  ).length;
  if (matches === 0) throw new Error("None of the widgets in that layout exist on this dashboard.");
  return mergeLayout(widgets, defs);
}
