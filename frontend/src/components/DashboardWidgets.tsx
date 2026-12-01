"use client";

/**
 * Customizable dashboard widgets (#2109).
 *
 * Users can show/hide, reorder (drag and drop, or Move up/down buttons for
 * keyboard users), resize, and import/export the layout. The layout is kept
 * in localStorage; pass `remoteLayout`/`onLayoutChange` to also sync it per
 * user. The layout rules themselves live in `@/lib/widget-layout`.
 */

import React, { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import { ArrowDown, ArrowUp, Download, GripVertical, LayoutGrid, Plus, RotateCcw, Upload, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import {
  SIZE_CLASS,
  SIZE_LABEL,
  WIDGET_SIZES,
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
  type WidgetLayout,
  type WidgetSize,
} from "@/lib/widget-layout";
import { downloadBlob } from "@/lib/csv";

export type { WidgetLayout, WidgetSize } from "@/lib/widget-layout";

export interface WidgetDefinition {
  id: string;
  title: string;
  description: string;
  /** default: true */
  defaultVisible?: boolean;
  defaultSize?: WidgetSize;
  /** @deprecated Use defaultSize; kept for older callers. */
  colSpan?: string;
  minH?: string;
}

interface WidgetContextValue {
  widgets: WidgetLayout[];
  toggle: (id: string) => void;
  reorder: (dragId: string, dropId: string) => void;
  move: (id: string, delta: -1 | 1) => void;
  resize: (id: string, size: WidgetSize) => void;
  replace: (layout: WidgetLayout[]) => void;
  reset: () => void;
}

const noop = () => {};
const WidgetContext = createContext<WidgetContextValue>({
  widgets: [],
  toggle: noop,
  reorder: noop,
  move: noop,
  resize: noop,
  replace: noop,
  reset: noop,
});

export function useWidgets() {
  return useContext(WidgetContext);
}

function loadSaved(storageKey: string): unknown {
  try {
    const raw = typeof window !== "undefined" ? localStorage.getItem(storageKey) : null;
    return raw ? JSON.parse(raw) : null;
  } catch {
    return null;
  }
}

interface WidgetProviderProps {
  definitions: WidgetDefinition[];
  storageKey?: string;
  /** A layout from the server (per-user sync); wins over localStorage when it arrives. */
  remoteLayout?: unknown;
  /** Called after every user change, e.g. to save the layout to the server. */
  onLayoutChange?: (layout: WidgetLayout[]) => void;
  children: React.ReactNode;
}

export function WidgetProvider({
  definitions,
  storageKey = "dashboard_widget_layout",
  remoteLayout,
  onLayoutChange,
  children,
}: WidgetProviderProps) {
  const [widgets, setWidgets] = useState<WidgetLayout[]>([]);
  const defsRef = useRef(definitions);
  const onChangeRef = useRef(onLayoutChange);
  // Keep the latest props in refs so callbacks stay stable across renders.
  useEffect(() => {
    defsRef.current = definitions;
    onChangeRef.current = onLayoutChange;
  });

  // Load from localStorage after mount (never during SSR).
  useEffect(() => {
    setWidgets(mergeLayout(loadSaved(storageKey), defsRef.current));
  }, [storageKey]);

  useEffect(() => {
    if (remoteLayout === undefined || remoteLayout === null) return;
    setWidgets(mergeLayout(remoteLayout, defsRef.current));
  }, [remoteLayout]);

  useEffect(() => {
    if (widgets.length === 0) return;
    try {
      localStorage.setItem(storageKey, JSON.stringify(widgets));
    } catch {
      // Ignore quota errors
    }
  }, [widgets, storageKey]);

  /** Apply a user change and notify the sync callback. */
  const update = useCallback((fn: (prev: WidgetLayout[]) => WidgetLayout[]) => {
    setWidgets((prev) => {
      const next = fn(prev);
      if (next !== prev) queueMicrotask(() => onChangeRef.current?.(next));
      return next;
    });
  }, []);

  const value: WidgetContextValue = {
    widgets,
    toggle: useCallback((id) => update((p) => toggleWidget(p, id)), [update]),
    reorder: useCallback((a, b) => update((p) => reorderWidget(p, a, b)), [update]),
    move: useCallback((id, d) => update((p) => moveWidget(p, id, d)), [update]),
    resize: useCallback((id, s) => update((p) => resizeWidget(p, id, s)), [update]),
    replace: useCallback((layout) => update(() => layout), [update]),
    reset: useCallback(() => update(() => defaultLayout(defsRef.current)), [update]),
  };

  return <WidgetContext.Provider value={value}>{children}</WidgetContext.Provider>;
}

// ── Draggable widget wrapper ──────────────────────────────────────────────────

interface DraggableWidgetProps {
  id: string;
  title?: string;
  sizeClass?: string;
  minH?: string;
  children: React.ReactNode;
}

export function DraggableWidget({ id, title, sizeClass = "lg:col-span-4", minH = "min-h-[200px]", children }: DraggableWidgetProps) {
  const { reorder } = useWidgets();
  const [dragOver, setDragOver] = useState(false);

  return (
    <section
      aria-label={title}
      className={`${sizeClass} ${minH} group relative rounded-2xl transition-all duration-200 ${dragOver ? "ring-2 ring-accent/50" : ""}`}
      onDragOver={(e) => {
        e.preventDefault();
        e.dataTransfer.dropEffect = "move";
        setDragOver(true);
      }}
      onDragLeave={() => setDragOver(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragOver(false);
        const dragId = e.dataTransfer.getData("widget-id");
        if (dragId && dragId !== id) reorder(dragId, id);
      }}
    >
      <div
        draggable
        onDragStart={(e) => {
          e.dataTransfer.setData("widget-id", id);
          e.dataTransfer.effectAllowed = "move";
        }}
        className="absolute top-2 left-2 z-10 cursor-grab rounded-md border border-border/40 bg-background/70 p-1 opacity-0 transition-opacity group-hover:opacity-100 active:cursor-grabbing"
        title="Drag to reorder (or use Customise for keyboard controls)"
        aria-hidden="true"
      >
        <GripVertical className="h-3 w-3 text-muted-foreground" />
      </div>
      {children}
    </section>
  );
}

// ── Widget grid ───────────────────────────────────────────────────────────────

interface WidgetGridProps {
  definitions: WidgetDefinition[];
  renderWidget: (id: string) => React.ReactNode;
  className?: string;
}

export function WidgetGrid({ definitions, renderWidget, className = "" }: WidgetGridProps) {
  const { widgets } = useWidgets();
  const shown = sortedLayout(widgets).filter((w) => w.visible);

  if (widgets.length > 0 && shown.length === 0) {
    return (
      <div className="rounded-2xl border border-dashed border-border/60 p-10 text-center text-sm text-muted-foreground">
        All widgets are hidden. Use Customise to bring some back.
      </div>
    );
  }

  return (
    <div className={`grid grid-cols-1 gap-6 lg:grid-cols-12 ${className}`}>
      {shown.map((w) => {
        const def = definitions.find((d) => d.id === w.id);
        return (
          <DraggableWidget key={w.id} id={w.id} title={def?.title} sizeClass={SIZE_CLASS[w.size ?? "sm"]} minH={def?.minH}>
            {renderWidget(w.id)}
          </DraggableWidget>
        );
      })}
    </div>
  );
}

// ── Widget customizer panel ───────────────────────────────────────────────────

interface WidgetCustomizerProps {
  definitions: WidgetDefinition[];
  isOpen: boolean;
  onClose: () => void;
}

export function WidgetCustomizer({ definitions, isOpen, onClose }: WidgetCustomizerProps) {
  const { widgets, toggle, move, resize, replace, reset } = useWidgets();
  const [importError, setImportError] = useState<string | null>(null);
  const [status, setStatus] = useState("");
  const fileRef = useRef<HTMLInputElement>(null);
  const panelRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!isOpen) return;
    const previous = document.activeElement as HTMLElement | null;
    panelRef.current?.querySelector<HTMLElement>("button")?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("keydown", onKey);
      previous?.focus?.();
    };
  }, [isOpen, onClose]);

  if (!isOpen) return null;

  const ordered = sortedLayout(widgets);

  const onImport = async (file: File) => {
    setImportError(null);
    try {
      if (file.size > 64 * 1024) throw new Error("That file is too large to be a layout.");
      replace(importLayout(await file.text(), definitions));
      setStatus("Layout imported.");
    } catch (err) {
      setImportError(err instanceof Error ? err.message : "Could not import that layout.");
    }
  };

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center p-4" role="dialog" aria-modal="true" aria-labelledby="widget-customizer-title">
      <div className="absolute inset-0 bg-black/60 backdrop-blur-sm" onClick={onClose} aria-hidden="true" />

      <div ref={panelRef} className="relative z-10 w-full max-w-lg space-y-5 rounded-2xl border border-border/40 bg-background p-6 shadow-2xl">
        <div className="flex items-center justify-between">
          <div className="flex items-center gap-2">
            <LayoutGrid className="h-4 w-4 text-accent" aria-hidden="true" />
            <h2 id="widget-customizer-title" className="font-mono text-sm font-bold uppercase tracking-widest">
              Customise Widgets
            </h2>
          </div>
          <div className="flex items-center gap-3">
            <button
              onClick={() => {
                reset();
                setStatus("Layout reset to defaults.");
              }}
              className="flex items-center gap-1 font-mono text-[10px] text-muted-foreground transition-colors hover:text-foreground"
              aria-label="Reset widget layout to defaults"
            >
              <RotateCcw className="h-3 w-3" aria-hidden="true" />
              Reset
            </button>
            <button onClick={onClose} className="text-muted-foreground transition-colors hover:text-foreground" aria-label="Close widget customizer">
              <X className="h-4 w-4" aria-hidden="true" />
            </button>
          </div>
        </div>

        <p className="font-mono text-[10px] text-muted-foreground">
          Show, hide, reorder and resize widgets. You can also drag the <GripVertical className="inline h-3 w-3" aria-hidden="true" /> handle on the
          dashboard. Export a layout to reuse it on another device.
        </p>

        <ul className="max-h-[55vh] space-y-2 overflow-y-auto pr-1">
          {ordered.map((w, i) => {
            const def = definitions.find((d) => d.id === w.id);
            if (!def) return null;
            return (
              <li key={w.id} className="flex flex-wrap items-center gap-2 rounded-xl border border-border/30 p-3 transition-colors hover:border-accent/30">
                <div className="mr-auto min-w-0">
                  <div className="font-mono text-xs font-bold">{def.title}</div>
                  <div className="text-[10px] leading-snug text-muted-foreground">{def.description}</div>
                </div>
                <div className="flex items-center gap-1">
                  <button
                    type="button"
                    onClick={() => {
                      move(w.id, -1);
                      setStatus(`${def.title} moved up.`);
                    }}
                    disabled={i === 0}
                    className="rounded p-1 text-muted-foreground hover:bg-accent/10 hover:text-foreground disabled:opacity-30"
                    aria-label={`Move ${def.title} up`}
                  >
                    <ArrowUp className="h-3 w-3" aria-hidden="true" />
                  </button>
                  <button
                    type="button"
                    onClick={() => {
                      move(w.id, 1);
                      setStatus(`${def.title} moved down.`);
                    }}
                    disabled={i === ordered.length - 1}
                    className="rounded p-1 text-muted-foreground hover:bg-accent/10 hover:text-foreground disabled:opacity-30"
                    aria-label={`Move ${def.title} down`}
                  >
                    <ArrowDown className="h-3 w-3" aria-hidden="true" />
                  </button>
                  <select
                    value={w.size ?? "sm"}
                    onChange={(e) => resize(w.id, e.target.value as WidgetSize)}
                    aria-label={`${def.title} size`}
                    className="rounded border border-border/40 bg-background px-1 py-0.5 font-mono text-[10px]"
                  >
                    {WIDGET_SIZES.map((s) => (
                      <option key={s} value={s}>
                        {SIZE_LABEL[s]}
                      </option>
                    ))}
                  </select>
                  <button
                    onClick={() => toggle(w.id)}
                    className={`flex shrink-0 items-center gap-1 rounded-full border px-3 py-1 font-mono text-[10px] font-bold transition-colors ${
                      w.visible
                        ? "border-accent/40 bg-accent/20 text-accent hover:border-red-500/40 hover:bg-red-500/10 hover:text-red-400"
                        : "border-border/40 bg-white/5 text-muted-foreground hover:border-accent/30 hover:bg-accent/10 hover:text-accent"
                    }`}
                    aria-pressed={w.visible}
                    aria-label={`${w.visible ? "Hide" : "Show"} ${def.title} widget`}
                  >
                    {w.visible ? <X className="h-2.5 w-2.5" aria-hidden="true" /> : <Plus className="h-2.5 w-2.5" aria-hidden="true" />}
                    {w.visible ? "Hide" : "Show"}
                  </button>
                </div>
              </li>
            );
          })}
        </ul>

        {importError && (
          <p role="alert" className="text-xs text-rose-500">
            {importError}
          </p>
        )}
        <p className="sr-only" role="status" aria-live="polite">
          {status}
        </p>

        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={() => {
                downloadBlob(new Blob([exportLayout(widgets)], { type: "application/json" }), "dashboard-layout.json");
                setStatus("Layout exported.");
              }}
              className="flex items-center gap-1 rounded-lg border border-border/40 px-2 py-1 font-mono text-[10px] uppercase hover:border-accent/50"
            >
              <Download className="h-3 w-3" aria-hidden="true" /> Export
            </button>
            <button
              type="button"
              onClick={() => fileRef.current?.click()}
              className="flex items-center gap-1 rounded-lg border border-border/40 px-2 py-1 font-mono text-[10px] uppercase hover:border-accent/50"
            >
              <Upload className="h-3 w-3" aria-hidden="true" /> Import
            </button>
            <input
              ref={fileRef}
              type="file"
              accept="application/json,.json"
              className="hidden"
              aria-label="Import layout file"
              onChange={(e) => {
                const file = e.target.files?.[0];
                if (file) void onImport(file);
                e.target.value = "";
              }}
            />
          </div>
          <Button size="sm" onClick={onClose} className="font-mono text-[10px] uppercase">
            Done
          </Button>
        </div>
      </div>
    </div>
  );
}

// ── Customise button ─────────────────────────────────────────────────────────

interface CustomiseButtonProps {
  onClick: () => void;
  /** Deprecated; counts now come from the layout itself. */
  activeCount?: number;
  totalCount?: number;
}

export function CustomiseButton({ onClick, totalCount }: CustomiseButtonProps) {
  const { widgets } = useWidgets();
  const total = widgets.length || totalCount || 0;
  const active = widgets.length ? visibleCount(widgets) : total;
  return (
    <button
      onClick={onClick}
      className="flex items-center gap-2 rounded-xl border border-border/40 bg-white/5 px-4 py-2 font-mono text-[10px] uppercase tracking-widest transition-colors hover:border-accent/50"
      aria-label={`Customise dashboard widgets (${active} of ${total} shown)`}
    >
      <LayoutGrid className="h-3 w-3" aria-hidden="true" />
      Customise
      <Badge className="h-4 border-0 bg-accent/20 px-1.5 text-[9px] text-accent">
        {active}/{total}
      </Badge>
    </button>
  );
}
