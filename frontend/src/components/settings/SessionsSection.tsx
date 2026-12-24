"use client";

import React, { useCallback, useEffect, useState } from "react";
import {
  listSessions,
  revokeAllSessions,
  revokeOtherSessions,
  revokeSession,
  type UserSession,
} from "@/lib/sessions-api";

function formatTime(value: string): string {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString();
}

export function SessionsSection() {
  const [sessions, setSessions] = useState<UserSession[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      setSessions(await listSessions());
      setError(null);
    } catch {
      setError("Could not load your active sessions.");
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    listSessions()
      .then((list) => {
        if (cancelled) return;
        setSessions(list);
        setError(null);
      })
      .catch(() => {
        if (!cancelled) setError("Could not load your active sessions.");
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const run = useCallback(
    async (action: () => Promise<void>, successMessage: string) => {
      setBusy(true);
      setError(null);
      setNotice(null);
      try {
        await action();
        setNotice(successMessage);
        await load();
      } catch {
        setError("That action failed. Please try again.");
      } finally {
        setBusy(false);
      }
    },
    [load]
  );

  const handleRevoke = (session: UserSession) =>
    run(() => revokeSession(session.id), "Session revoked.");

  const handleRevokeOthers = () =>
    run(() => revokeOtherSessions(), "All other sessions were signed out.");

  const handleRevokeAll = async () => {
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await revokeAllSessions();
      // The current token is revoked too, so the list cannot be reloaded.
      setSessions([]);
      setNotice("All sessions were signed out. Sign in again to continue.");
    } catch {
      setError("That action failed. Please try again.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <section aria-labelledby="sessions-heading" className="space-y-4">
      <h2 id="sessions-heading" className="text-lg font-semibold">
        Active Sessions
      </h2>
      <p className="text-sm text-muted-foreground">
        Devices currently signed in to your account. Sign out any session you do not recognise.
      </p>

      {error && (
        <div role="alert" className="rounded-lg bg-error/10 px-4 py-3 text-sm text-error">
          {error}
        </div>
      )}
      {notice && (
        <div role="status" className="rounded-lg bg-success/10 px-4 py-3 text-sm text-success">
          {notice}
        </div>
      )}

      {sessions === null && !error && (
        <p className="text-sm text-muted-foreground">Loading sessions…</p>
      )}

      {sessions !== null && sessions.length === 0 && (
        <p className="text-sm text-muted-foreground">No active sessions.</p>
      )}

      {sessions !== null && sessions.length > 0 && (
        <ul className="divide-y divide-border rounded-lg border border-border">
          {sessions.map((session) => {
            const device = session.device_user_agent || "Unknown device";
            return (
              <li
                key={session.id}
                className="flex flex-wrap items-center justify-between gap-3 px-4 py-3 text-sm"
              >
                <div className="space-y-1">
                  <p className="font-medium">
                    {device}
                    {session.is_current && (
                      <span className="ml-2 rounded-full bg-primary/10 px-2 py-0.5 text-xs text-primary">
                        This device
                      </span>
                    )}
                  </p>
                  <p className="text-xs text-muted-foreground">
                    IP {session.ip_address} · Last active {formatTime(session.last_activity_at)} ·
                    Expires {formatTime(session.expires_at)}
                  </p>
                </div>
                {!session.is_current && (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleRevoke(session)}
                    aria-label={`Revoke session on ${device}`}
                    className="rounded-md border border-border px-3 py-1.5 text-sm hover:bg-muted disabled:opacity-50"
                  >
                    Revoke
                  </button>
                )}
              </li>
            );
          })}
        </ul>
      )}

      {sessions !== null && sessions.length > 0 && (
        <div className="flex flex-wrap gap-3">
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleRevokeOthers()}
            className="rounded-md border border-border px-3 py-1.5 text-sm hover:bg-muted disabled:opacity-50"
          >
            Sign out other sessions
          </button>
          <button
            type="button"
            disabled={busy}
            onClick={() => void handleRevokeAll()}
            className="rounded-md bg-error/10 px-3 py-1.5 text-sm text-error hover:bg-error/20 disabled:opacity-50"
          >
            Sign out all sessions
          </button>
        </div>
      )}
    </section>
  );
}
