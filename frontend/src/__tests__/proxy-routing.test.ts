import { describe, expect, it, vi } from 'vitest';

vi.mock('next-intl/middleware', () => ({ default: () => () => undefined }));

import { isUnlocalizedPath } from '@/proxy';

describe('isUnlocalizedPath', () => {
  it('serves pages that live outside app/[locale] directly', () => {
    for (const path of ['/offline', '/api-docs', '/settings/gdpr']) {
      expect(isUnlocalizedPath(path)).toBe(true);
    }
  });

  it('matches nested paths under an unlocalized page', () => {
    expect(isUnlocalizedPath('/api-docs/v1')).toBe(true);
  });

  it('sends /alerts through next-intl now that it lives under app/[locale]', () => {
    expect(isUnlocalizedPath('/alerts')).toBe(false);
  });

  it('leaves localized and look-alike paths to next-intl', () => {
    for (const path of ['/', '/en/dashboard', '/dashboard', '/settings', '/offline-status', '/en/offline']) {
      expect(isUnlocalizedPath(path)).toBe(false);
    }
  });
});
