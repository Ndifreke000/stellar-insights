/**
 * Dev-only mock fallback gate (issue #3001).
 *
 * Sample (`MOCK_*`) data may stand in for live data only in development
 * builds. In release builds (`__DEV__ === false`) hooks fall back to the
 * last cached response, or surface an error state — never invented anchors
 * or corridors that look live.
 */

/** Thrown by a hook's fallback path when sample data is not allowed. */
export class NoDataAvailableError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'NoDataAvailableError';
  }
}

/** Read at call time so tests can toggle `__DEV__`. */
export function isMockFallbackAllowed(): boolean {
  return typeof __DEV__ !== 'undefined' && __DEV__ === true;
}

/**
 * Guard for a mock fallback: returns normally in dev, otherwise throws a
 * {@link NoDataAvailableError} whose message suits an error state.
 */
export function assertMockFallbackAllowed(offline: boolean): void {
  if (isMockFallbackAllowed()) return;
  throw new NoDataAvailableError(
    offline
      ? 'You are offline and no saved data is available yet. Reconnect and try again.'
      : 'Live data is unavailable right now and no saved data exists. Please try again.',
  );
}
