"use client";

import React, { useCallback, useEffect, useRef, useState } from "react";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { LanguageSwitcher } from "@/components/LanguageSwitcher";
import { ThemeCustomizer } from "@/components/ThemeCustomizer";
import { ShortcutCustomizer } from "@/components/keyboard-shortcuts/ShortcutCustomizer";
import { ProgressiveWebApp } from "@/components/ProgressiveWebApp";
import { SessionsSection } from "@/components/settings/SessionsSection";
import { useOfflineStatus } from "@/hooks/useOfflineStatus";
import { WifiOff, Wifi, ShieldCheck } from "lucide-react";
import {
  getPreferences,
  putPreferences as updatePreferences,
  type UserPreferences,
} from "@/lib/preferences-api";

function OfflineStatusBadge() {
  const { isOnline, offlineSince } = useOfflineStatus();
  return (
    <div
      className={`inline-flex items-center gap-2 px-3 py-1.5 rounded-full text-xs font-semibold ${
        isOnline
          ? "bg-success/10 text-success"
          : "bg-error/10 text-error"
      }`}
    >
      {isOnline ? (
        <Wifi className="w-3.5 h-3.5" aria-hidden="true" />
      ) : (
        <WifiOff className="w-3.5 h-3.5" aria-hidden="true" />
      )}
      {isOnline
        ? "Online"
        : `Offline${offlineSince ? ` since ${offlineSince.toLocaleTimeString()}` : ""}`}
    </div>
  );
}

export default function SettingsPage() {
  const t = useTranslations("layout.sidebar");
  const [preferences, setPreferences] = useState<UserPreferences | null>(null);
  const [syncError, setSyncError] = useState<string | null>(null);
  const [isSyncing, setIsSyncing] = useState(false);
  const latestPreferences = useRef<UserPreferences | null>(null);

  useEffect(() => {
    let cancelled = false;
    getPreferences()
      .then((loaded) => {
        if (cancelled) return;
        latestPreferences.current = loaded;
        setPreferences(loaded);
      })
      .catch(() => {
        if (!cancelled) setSyncError("Could not load your saved preferences.");
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const persistPreferences = useCallback(
    async (next: UserPreferences) => {
      const previous = latestPreferences.current;
      latestPreferences.current = next;
      setPreferences(next);
      setSyncError(null);
      setIsSyncing(true);
      try {
        const saved = await updatePreferences(next);
        latestPreferences.current = saved;
        setPreferences(saved);
      } catch {
        latestPreferences.current = previous;
        setPreferences(previous);
        setSyncError("Could not save preferences. Your previous settings were restored.");
      } finally {
        setIsSyncing(false);
      }
    },
    []
  );

  const handleToggle = useCallback(
    (key: keyof UserPreferences, value: boolean) => {
      const base = latestPreferences.current ?? preferences;
      if (!base) return;
      void persistPreferences({ ...base, [key]: value });
    },
    [persistPreferences, preferences]
  );

  return (
    <div className="max-w-4xl mx-auto space-y-8">
      <div className="flex items-center justify-between">
        <h1 className="text-3xl font-bold">{t("settings")}</h1>
        {isSyncing && (
          <span className="text-xs text-muted-foreground">Syncing…</span>
        )}
      </div>

      {syncError && (
        <div
          role="alert"
          className="rounded-lg bg-error/10 px-4 py-3 text-sm text-error"
        >
          {syncError}
        </div>
      )}

      {/* Theme customization */}
      <div className="glass-card p-6 rounded-2xl">
        <h2 className="text-lg font-semibold mb-6">Theme &amp; Appearance</h2>
        <ThemeCustomizer />
      </div>

      {/* Language */}
      <div className="glass-card p-6 rounded-2xl">
        <h2 className="text-lg font-semibold mb-4">Language</h2>
        <LanguageSwitcher />
      </div>

      {/* Synced preferences */}
      <div className="glass-card p-6 rounded-2xl space-y-4">
        <h2 className="text-lg font-semibold">Synced Preferences</h2>
        <p className="text-sm text-muted-foreground">
          These preferences are stored on your account and follow you across devices.
        </p>
        {preferences ? (
          <div className="space-y-3">
            <label className="flex items-center justify-between gap-4 text-sm">
              <span>Email notifications</span>
              <input
                type="checkbox"
                checked={preferences.emailNotifications ?? false}
                onChange={(e) =>
                  handleToggle("emailNotifications", e.target.checked)
                }
                className="h-4 w-4"
              />
            </label>
            <label className="flex items-center justify-between gap-4 text-sm">
              <span>Push notifications</span>
              <input
                type="checkbox"
                checked={preferences.pushNotifications ?? false}
                onChange={(e) =>
                  handleToggle("pushNotifications", e.target.checked)
                }
                className="h-4 w-4"
              />
            </label>
            <label className="flex items-center justify-between gap-4 text-sm">
              <span>Price alerts</span>
              <input
                type="checkbox"
                checked={preferences.priceAlerts ?? false}
                onChange={(e) => handleToggle("priceAlerts", e.target.checked)}
                className="h-4 w-4"
              />
            </label>
          </div>
        ) : (
          <p className="text-sm text-muted-foreground">Loading preferences…</p>
        )}
      </div>

      {/* Offline / PWA */}
      <div className="glass-card p-6 rounded-2xl space-y-4">
        <div className="flex items-center justify-between">
          <h2 className="text-lg font-semibold">Offline &amp; Installation</h2>
          <OfflineStatusBadge />
        </div>
        <p className="text-sm text-muted-foreground">
          Install PayRaider as an app for instant access and offline support.
          Cached data remains available for up to 24 hours without a connection.
        </p>
        <ProgressiveWebApp
          showInstallPrompt
          showOfflineIndicator
          showUpdateNotification
          showCacheManagement
        />
      </div>

      {/* Keyboard shortcuts */}
      <div className="glass-card p-6 rounded-2xl">
        <ShortcutCustomizer />
      </div>

      {/* Active sessions */}
      <div className="glass-card p-6 rounded-2xl">
        <SessionsSection />
      </div>

      {/* Privacy & GDPR */}
      <div className="glass-card p-6 rounded-2xl">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-lg font-semibold">Privacy &amp; Data</h2>
            <p className="text-sm text-muted-foreground mt-1">
              Manage your consents, export your data, or request deletion under GDPR.
            </p>
          </div>
          <Link
            href="settings/gdpr"
            className="inline-flex items-center gap-2 px-4 py-2 rounded-lg bg-indigo-600 hover:bg-indigo-700 text-white text-sm font-medium transition-colors"
          >
            <ShieldCheck className="w-4 h-4" aria-hidden="true" />
            Privacy Settings
          </Link>
        </div>
      </div>
    </div>
  );
}
