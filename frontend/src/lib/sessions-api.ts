/**
 * Active sessions for the signed-in user (GET/DELETE/POST /api/auth/sessions, JWT).
 *
 * `is_current` marks the session that issued the token used for the request.
 * Revoking it signs this device out on its next request.
 */
import { api } from "./api/api";

export interface UserSession {
  id: string;
  device_user_agent: string | null;
  ip_address: string;
  created_at: string;
  last_activity_at: string;
  expires_at: string;
  is_current: boolean;
}

interface SessionListResponse {
  sessions: UserSession[];
}

export async function listSessions(): Promise<UserSession[]> {
  const response = await api.get<SessionListResponse>("/api/auth/sessions");
  return response.sessions ?? [];
}

export async function revokeSession(sessionId: string): Promise<void> {
  await api.delete<void>(`/api/auth/sessions/${encodeURIComponent(sessionId)}`);
}

/** Revokes every session except the current one. */
export async function revokeOtherSessions(): Promise<void> {
  await api.post<void>("/api/auth/sessions/revoke-others");
}

/** Revokes every session, including the current one. */
export async function revokeAllSessions(): Promise<void> {
  await api.post<void>("/api/auth/sessions/revoke-all");
}
