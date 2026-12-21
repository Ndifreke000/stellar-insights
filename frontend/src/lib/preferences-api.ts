/**
 * Per-user preferences (GET/PUT /users/me/preferences, JWT).
 *
 * The server stores `{id, visible, order}` per widget and rejects unknown
 * fields, so widget sizes stay on the device and are merged back in locally.
 * PUT replaces the whole document, so every write starts from the last
 * document read to keep `default_window` and `favorite_corridors`.
 */
import { api } from "./api/api";
import type { WidgetLayout, WidgetSize } from "./widget-layout";

export interface ServerWidget {
  id: string;
  visible: boolean;
  order: number;
}

export interface UserPreferences {
  dashboard_layout: ServerWidget[];
  default_window?: "24h" | "7d" | "30d" | "90d";
  favorite_corridors: string[];
  updated_at?: string | null;
  emailNotifications?: boolean;
  pushNotifications?: boolean;
  priceAlerts?: boolean;
}

const ID_RE = /^[A-Za-z0-9_-]{1,64}$/;
const MAX_WIDGETS = 50;

export function getPreferences(): Promise<UserPreferences> {
  return api.get<UserPreferences>("/users/me/preferences");
}

export function putPreferences(prefs: UserPreferences): Promise<UserPreferences> {
  // Send only the documented fields; the server answers 422 for unknown ones.
  const body: Omit<UserPreferences, "updated_at"> = {
    dashboard_layout: prefs.dashboard_layout,
    favorite_corridors: prefs.favorite_corridors ?? [],
    ...(prefs.default_window ? { default_window: prefs.default_window } : {}),
  };
  return api.put<UserPreferences>("/users/me/preferences", body);
}

/** Convert a local layout to the server's shape, enforcing its limits. */
export function toServerLayout(layout: WidgetLayout[]): ServerWidget[] {
  return [...layout]
    .sort((a, b) => a.order - b.order)
    .filter((w) => ID_RE.test(w.id))
    .slice(0, MAX_WIDGETS)
    .map((w, i) => ({ id: w.id, visible: w.visible, order: i }));
}

/** Re-attach device-local sizes to a layout that came from the server. */
export function withLocalSizes(server: ServerWidget[], local: WidgetLayout[] | null): WidgetLayout[] {
  const sizes = new Map<string, WidgetSize | undefined>((local ?? []).map((w) => [w.id, w.size]));
  return server.map((w) => {
    const size = sizes.get(w.id);
    return size ? { ...w, size } : { ...w };
  });
}

export function hasAuthToken(): boolean {
  try {
    return typeof window !== "undefined" && !!window.localStorage.getItem("auth_token");
  } catch {
    return false;
  }
}

/**
 * Persist a preference change with an optimistic update and rollback.
 *
 * `apply` is called immediately with the next document so the UI can update
 * before the network round-trip; if the PUT fails, `rollback` restores the
 * previous document. Returns the server's canonical document on success.
 */
export async function savePreferencesOptimistic(
  previous: UserPreferences,
  next: UserPreferences,
  apply: (prefs: UserPreferences) => void,
  rollback: (prefs: UserPreferences) => void,
): Promise<UserPreferences> {
  apply(next);
  try {
    const saved = await putPreferences(next);
    apply(saved);
    return saved;
  } catch (err) {
    rollback(previous);
    throw err;
  }
}
