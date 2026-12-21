/**
 * Client-side CSRF token utilities.
 *
 * The server sets an httpOnly cookie; the readable copy lives in a meta tag
 * and the X-CSRF-Token response header on GET /api/* requests.
 *
 * This module is the single source of truth for CSRF token handling. All
 * mutating requests should obtain their token via `getCsrfToken()` (or
 * `refreshCsrfToken()` when a fresh token is required) and send it in the
 * `X-CSRF-Token` header.
 */

export const CSRF_TOKEN_REFRESHED_EVENT = 'csrf-token-refreshed';
export const CSRF_REFRESH_PATH = '/api/example';
export const CSRF_HEADER_NAME = 'X-CSRF-Token';

export function getCsrfTokenFromMeta(): string | null {
  return document.querySelector('meta[name="csrf-token"]')?.getAttribute('content') ?? null;
}

export function getCsrfTokenFromCookie(): string | null {
  const cookies = document.cookie.split(';');
  for (const cookie of cookies) {
    // Split on the first '=' only: base64 tokens end in '=' padding, which a
    // plain split('=') silently dropped (and the server then rejected).
    const trimmed = cookie.trim();
    const eq = trimmed.indexOf('=');
    if (eq === -1) continue;
    if (trimmed.slice(0, eq) === 'csrf-token') {
      return decodeURIComponent(trimmed.slice(eq + 1));
    }
  }
  return null;
}

export function getCsrfToken(): string | null {
  return getCsrfTokenFromMeta() ?? getCsrfTokenFromCookie();
}

export function updateCsrfTokenMeta(token: string): void {
  let meta = document.querySelector('meta[name="csrf-token"]');
  if (!meta) {
    meta = document.createElement('meta');
    meta.setAttribute('name', 'csrf-token');
    document.head.appendChild(meta);
  }
  meta.setAttribute('content', token);
  window.dispatchEvent(new CustomEvent(CSRF_TOKEN_REFRESHED_EVENT, { detail: { token } }));
}

/** Fetch a fresh CSRF token from the server via a lightweight GET request. */
export async function refreshCsrfToken(): Promise<string> {
  const response = await fetch(CSRF_REFRESH_PATH, {
    method: 'GET',
    credentials: 'same-origin',
  });

  if (!response.ok) {
    throw new Error('Failed to refresh CSRF token');
  }

  const token = response.headers.get(CSRF_HEADER_NAME);
  if (!token) {
    throw new Error('CSRF token missing from refresh response');
  }

  updateCsrfTokenMeta(token);
  return token;
}

/**
 * Return the CSRF header for a mutating request, refreshing the token if none
 * is currently available. Throws when no token can be obtained so that
 * mutations without a token are rejected rather than sent unprotected.
 */
export async function getCsrfHeaders(): Promise<Record<string, string>> {
  const token = getCsrfToken() ?? (await refreshCsrfToken());
  if (!token) {
    throw new Error('CSRF token unavailable');
  }
  return { [CSRF_HEADER_NAME]: token };
}
