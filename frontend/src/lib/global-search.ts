/**
 * Global search helpers for the Cmd-K palette: fuzzy-ish ranking of local
 * entities and a small "recently opened" list kept in localStorage.
 */
import type { AnchorMetrics } from "@/lib/api/types";
import type { CorridorMetrics } from "@/lib/api/corridors";

export type SearchResultKind = "corridor" | "anchor";

export interface EntityResult {
  kind: SearchResultKind;
  id: string;
  label: string;
  sublabel?: string;
  /** Path relative to the locale, e.g. `/corridors/USDC-XLM`. */
  href: string;
}

/** Minimum characters before hitting the backend. */
export const MIN_REMOTE_QUERY = 2;
export const MAX_RESULTS_PER_KIND = 5;

/**
 * Score how well `text` matches `query` (case-insensitive):
 * exact 100, prefix 75, word-prefix 60, substring 40, in-order subsequence
 * 10, otherwise 0.
 */
export function matchScore(query: string, text: string): number {
  const q = query.trim().toLowerCase();
  const t = text.toLowerCase();
  if (!q) return 0;
  if (t === q) return 100;
  if (t.startsWith(q)) return 75;
  if (t.split(/[\s\-_/:.→>]+/).some((w) => w.startsWith(q))) return 60;
  if (t.includes(q)) return 40;
  let i = 0;
  for (const ch of t) {
    if (ch === q[i]) i++;
    if (i === q.length) return 10;
  }
  return 0;
}

export function anchorResult(a: AnchorMetrics): EntityResult {
  return {
    kind: "anchor",
    id: a.id,
    label: a.name,
    sublabel: `${a.stellar_account.slice(0, 6)}…${a.stellar_account.slice(-4)}`,
    href: `/anchors/${encodeURIComponent(a.stellar_account)}`,
  };
}

export function corridorResult(c: CorridorMetrics): EntityResult {
  return {
    kind: "corridor",
    id: c.id,
    label: `${c.source_asset} → ${c.destination_asset}`,
    sublabel: `${c.success_rate.toFixed(1)}% success · health ${c.health_score.toFixed(0)}`,
    href: `/corridors/${encodeURIComponent(c.id)}`,
  };
}

/** Rank anchors client-side by name and account (the API has no search param). */
export function searchAnchors(
  anchors: AnchorMetrics[],
  query: string,
  limit = MAX_RESULTS_PER_KIND,
): EntityResult[] {
  if (!query.trim()) return [];
  return anchors
    .map((a) => ({
      a,
      s: Math.max(matchScore(query, a.name), matchScore(query, a.stellar_account) - 5),
    }))
    .filter((x) => x.s > 0)
    .sort((x, y) => y.s - x.s || x.a.name.localeCompare(y.a.name))
    .slice(0, limit)
    .map((x) => anchorResult(x.a));
}

/**
 * Order corridors returned by the backend search so the closest label match
 * comes first; the backend already filtered them, so nothing is dropped.
 */
export function rankCorridors(
  corridors: CorridorMetrics[],
  query: string,
  limit = MAX_RESULTS_PER_KIND,
): EntityResult[] {
  return corridors
    .map((c) => {
      const r = corridorResult(c);
      return { r, s: Math.max(matchScore(query, r.label), matchScore(query, c.id)) };
    })
    .sort((x, y) => y.s - x.s)
    .slice(0, limit)
    .map((x) => x.r);
}

// ── Recent items ─────────────────────────────────────────────────────────────

export const RECENT_KEY = "global_search_recent";
export const MAX_RECENT = 6;

function isEntityResult(v: unknown): v is EntityResult {
  if (!v || typeof v !== "object") return false;
  const o = v as Record<string, unknown>;
  return (
    (o.kind === "corridor" || o.kind === "anchor") &&
    typeof o.id === "string" &&
    typeof o.label === "string" &&
    typeof o.href === "string" &&
    // Only same-app paths; never follow a stored absolute or protocol URL.
    o.href.startsWith("/") &&
    !o.href.startsWith("//")
  );
}

export function loadRecent(storage: Pick<Storage, "getItem"> | undefined = globalThis.localStorage): EntityResult[] {
  try {
    const raw = storage?.getItem(RECENT_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter(isEntityResult).slice(0, MAX_RECENT) : [];
  } catch {
    return [];
  }
}

/** Put `item` first, de-duplicate by kind+id, cap the list, persist it. */
export function pushRecent(
  item: EntityResult,
  storage: Pick<Storage, "getItem" | "setItem"> | undefined = globalThis.localStorage,
): EntityResult[] {
  const next = [
    item,
    ...loadRecent(storage).filter((r) => !(r.kind === item.kind && r.id === item.id)),
  ].slice(0, MAX_RECENT);
  try {
    storage?.setItem(RECENT_KEY, JSON.stringify(next));
  } catch {
    // Quota or private mode: recents are a convenience only.
  }
  return next;
}

export function clearRecent(storage: Pick<Storage, "removeItem"> | undefined = globalThis.localStorage): void {
  try {
    storage?.removeItem(RECENT_KEY);
  } catch {
    // ignore
  }
}
