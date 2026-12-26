import { describe, it, expect, beforeEach, afterEach } from 'vitest';
import {
  CSRF_COOKIE_NAME,
  CSRF_HEADER_NAME,
  generateCsrfToken,
  getCsrfTokenFromCookie,
  requireCsrfToken,
  validateCsrfToken,
  withCsrfHeaders,
  withRequiredCsrfHeaders,
} from '../csrf';

function setCookie(value: string) {
  document.cookie = `${CSRF_COOKIE_NAME}=${encodeURIComponent(value)}; path=/`;
}

function clearCookie() {
  document.cookie = `${CSRF_COOKIE_NAME}=; path=/; expires=Thu, 01 Jan 1970 00:00:00 GMT`;
}

describe('csrf helper', () => {
  beforeEach(clearCookie);
  afterEach(clearCookie);

  it('generates a 64-char hex token', async () => {
    const token = await generateCsrfToken();
    expect(token).toMatch(/^[0-9a-f]{64}$/);
    expect(await generateCsrfToken()).not.toBe(token);
  });

  it('reads the token from the double-submit cookie', () => {
    expect(getCsrfTokenFromCookie()).toBeUndefined();
    setCookie('abc 123');
    expect(getCsrfTokenFromCookie()).toBe('abc 123');
  });

  it('validates matching cookie and header tokens only', () => {
    expect(validateCsrfToken('tok', 'tok')).toBe(true);
    expect(validateCsrfToken('tok', 'other')).toBe(false);
    expect(validateCsrfToken('tok', 'to')).toBe(false);
    expect(validateCsrfToken(undefined, 'tok')).toBe(false);
    expect(validateCsrfToken('tok', undefined)).toBe(false);
  });

  it('attaches the token header when the cookie is present', () => {
    expect(withCsrfHeaders({ a: '1' })).toEqual({ a: '1' });
    setCookie('tok');
    expect(withCsrfHeaders({ a: '1' })).toEqual({ a: '1', [CSRF_HEADER_NAME]: 'tok' });
  });

  it('rejects a mutation without a token', () => {
    expect(() => requireCsrfToken()).toThrow(/Missing CSRF token/);
    expect(() => withRequiredCsrfHeaders()).toThrow(/Missing CSRF token/);
  });

  it('requires and injects the token for mutations', () => {
    setCookie('tok');
    expect(requireCsrfToken()).toBe('tok');
    expect(withRequiredCsrfHeaders({ 'Content-Type': 'application/json' })).toEqual({
      'Content-Type': 'application/json',
      [CSRF_HEADER_NAME]: 'tok',
    });
  });
});
