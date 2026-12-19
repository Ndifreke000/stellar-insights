"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  getPreferences,
  hasAuthToken,
  putPreferences,
  toServerLayout,
  withLocalSizes,
  type UserPreferences,
} from "@/lib/preferences-api";
import type { WidgetLayout } from "@/lib/widget-layout";

export const PREFERENCES_KEY = ["users", "me", "preferences"] as const;

export type SyncStatus = "local" | "loading" | "synced" | "saving" | "error";

function readLocal(storageKey: string): WidgetLayout[] | null {
  try {
    const raw = localStorage.getItem(storageKey);
    const parsed = raw ? JSON.parse(raw) : null;
    return Array.isArray(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

/**
 * Sync the dashboard layout with the signed-in user's server preferences.
 * Signed-out users keep the device-only layout (status "local"). Writes are
 * debounced so dragging several widgets sends one request.
 */
export function useDashboardLayoutSync(storageKey: string, debounceMs = 800) {
  const [signedIn] = useState(hasAuthToken);
  const queryClient = useQueryClient();
  const [saveState, setSaveState] = useState<"idle" | "saving" | "error">("idle");
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const prefs = useQuery({
    queryKey: PREFERENCES_KEY,
    queryFn: getPreferences,
    enabled: signedIn,
    staleTime: 5 * 60_000,
    retry: false,
  });

  useEffect(() => () => {
    if (timer.current) clearTimeout(timer.current);
  }, []);

  // An empty server layout means "never saved": keep the local one.
  const remoteLayout = useMemo(() => {
    const server = prefs.data?.dashboard_layout;
    if (!server || server.length === 0) return undefined;
    return withLocalSizes(server, readLocal(storageKey));
  }, [prefs.data, storageKey]);

  const onLayoutChange = useCallback(
    (layout: WidgetLayout[]) => {
      if (!signedIn || prefs.isError) return;
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(async () => {
        const base: UserPreferences = queryClient.getQueryData<UserPreferences>(PREFERENCES_KEY) ?? {
          dashboard_layout: [],
          favorite_corridors: [],
        };
        setSaveState("saving");
        try {
          const saved = await putPreferences({ ...base, dashboard_layout: toServerLayout(layout) });
          queryClient.setQueryData(PREFERENCES_KEY, saved);
          setSaveState("idle");
        } catch {
          setSaveState("error");
        }
      }, debounceMs);
    },
    [signedIn, prefs.isError, queryClient, debounceMs],
  );

  let status: SyncStatus = "local";
  if (signedIn) {
    if (prefs.isPending) status = "loading";
    else if (prefs.isError || saveState === "error") status = "error";
    else if (saveState === "saving") status = "saving";
    else status = "synced";
  }

  return { remoteLayout, onLayoutChange, status };
}
