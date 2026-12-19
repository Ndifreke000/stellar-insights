import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest';
import {
  getCsrfToken,
  setCsrfToken,
  clearCsrfToken,
  withCsrf,
  csrfFetch,
} from '../csrf';

describe('csrf helper', () => {
  beforeEach(() => {
    clearCsrfToken();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    clearCsrfToken();
  });

  it('stores and retrieves a CSRF token', () => {
    setCsrfToken('token-123');
    expect(getCsrfToken()).toBe('token-123');
  });

  it('clears the CSRF token', () => {
    setCsrfToken('token-123');
    clearCsrfToken();
    expect(getCsrfToken()).toBeNull();
  });

  it('rejects a mutation without a token', async () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch');
    await expect(
      csrfFetch('/api/v1/mutate', { method: 'POST', body: '{}' }),
    ).rejects.toThrow(/CSRF token/i);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it('attaches the CSRF token header to mutating requests', async () => {
    setCsrfToken('token-abc');
    const fetchSpy = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response('{}', { status: 200 }));

    await csrfFetch('/api/v1/mutate', { method: 'POST', body: '{}' });

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [, init] = fetchSpy.mock.calls[0];
    const headers = new Headers(init?.headers);
    expect(headers.get('X-CSRF-Token')).toBe('token-abc');
  });

  it('does not require a token for safe GET requests', async () => {
    const fetchSpy = vi
      .spyOn(globalThis, 'fetch')
      .mockResolvedValue(new Response('{}', { status: 200 }));

    await csrfFetch('/api/v1/read', { method: 'GET' });

    expect(fetchSpy).toHaveBeenCalledTimes(1);
  });

  it('withCsrf wraps a mutating call and injects the token', async () => {
    setCsrfToken('token-xyz');
    const fn = vi.fn().mockResolvedValue('ok');

    const result = await withCsrf(fn);

    expect(result).toBe('ok');
    expect(fn).toHaveBeenCalledWith('token-xyz');
  });

  it('withCsrf rejects when no token is available', async () => {
    const fn = vi.fn();
    await expect(withCsrf(fn)).rejects.toThrow(/CSRF token/i);
    expect(fn).not.toHaveBeenCalled();
  });
});
