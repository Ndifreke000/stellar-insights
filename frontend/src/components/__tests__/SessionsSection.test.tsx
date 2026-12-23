import React from "react";
import { describe, it, expect, vi, beforeEach } from "vitest";
import { render, screen, waitFor, fireEvent } from "@testing-library/react";
import { SessionsSection } from "@/components/settings/SessionsSection";
import type { UserSession } from "@/lib/sessions-api";

const mockListSessions = vi.fn();
const mockRevokeSession = vi.fn();
const mockRevokeOtherSessions = vi.fn();
const mockRevokeAllSessions = vi.fn();

vi.mock("@/lib/sessions-api", () => ({
  listSessions: () => mockListSessions(),
  revokeSession: (id: string) => mockRevokeSession(id),
  revokeOtherSessions: () => mockRevokeOtherSessions(),
  revokeAllSessions: () => mockRevokeAllSessions(),
}));

const current: UserSession = {
  id: "session-current",
  device_user_agent: "Firefox on Linux",
  ip_address: "10.0.0.1",
  created_at: "2026-12-01T10:00:00Z",
  last_activity_at: "2026-12-23T09:00:00Z",
  expires_at: "2026-12-30T10:00:00Z",
  is_current: true,
};

const other: UserSession = {
  id: "session-other",
  device_user_agent: "Chrome on Android",
  ip_address: "10.0.0.2",
  created_at: "2026-12-10T10:00:00Z",
  last_activity_at: "2026-12-22T09:00:00Z",
  expires_at: "2026-12-30T10:00:00Z",
  is_current: false,
};

describe("SessionsSection", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("lists sessions and offers revoke only for other devices", async () => {
    mockListSessions.mockResolvedValue([current, other]);
    render(<SessionsSection />);

    expect(await screen.findByText("Chrome on Android")).toBeInTheDocument();
    expect(screen.getByText("This device")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Revoke session on Chrome on Android" })
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Revoke session on Firefox on Linux" })
    ).not.toBeInTheDocument();
  });

  it("revokes a session and reloads the list", async () => {
    mockListSessions
      .mockResolvedValueOnce([current, other])
      .mockResolvedValueOnce([current]);
    mockRevokeSession.mockResolvedValue(undefined);
    render(<SessionsSection />);

    fireEvent.click(
      await screen.findByRole("button", { name: "Revoke session on Chrome on Android" })
    );

    await waitFor(() => expect(mockRevokeSession).toHaveBeenCalledWith("session-other"));
    expect(await screen.findByText("Session revoked.")).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.queryByText("Chrome on Android")).not.toBeInTheDocument()
    );
  });

  it("shows an alert when the session list cannot be loaded", async () => {
    mockListSessions.mockRejectedValue(new Error("network"));
    render(<SessionsSection />);

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Could not load your active sessions."
    );
  });

  it("signs out all sessions and clears the list", async () => {
    mockListSessions.mockResolvedValue([current, other]);
    mockRevokeAllSessions.mockResolvedValue(undefined);
    render(<SessionsSection />);

    fireEvent.click(await screen.findByRole("button", { name: "Sign out all sessions" }));

    expect(await screen.findByText("No active sessions.")).toBeInTheDocument();
    expect(mockRevokeAllSessions).toHaveBeenCalledTimes(1);
  });

  it("shows an error and keeps the list when a revoke fails", async () => {
    mockListSessions.mockResolvedValue([current, other]);
    mockRevokeOtherSessions.mockRejectedValue(new Error("boom"));
    render(<SessionsSection />);

    fireEvent.click(await screen.findByRole("button", { name: "Sign out other sessions" }));

    expect(await screen.findByRole("alert")).toHaveTextContent(
      "That action failed. Please try again."
    );
    expect(screen.getByText("Chrome on Android")).toBeInTheDocument();
  });
});
