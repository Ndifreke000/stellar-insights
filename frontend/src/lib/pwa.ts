// PWA utilities for offline detection and SW status

let isOnline = 'onLine' in navigator ? navigator.onLine : true;

export function addOfflineListener(callback: (online: boolean) => void) {
  if (typeof window === 'undefined') return;

  window.addEventListener('online', () => {
    isOnline = true;
    callback(true);
  });
  window.addEventListener('offline', () => {
    isOnline = false;
    callback(false);
  });
}

export function isOffline(): boolean {
  return !isOnline;
}

export async function getSWStatus(): Promise<'supported' | 'unsupported' | 'no-permission' | 'registered'> {
  if (!('serviceWorker' in navigator)) {
    return 'unsupported';
  }

  if (!('permissions' in navigator)) {
    return 'no-permission';
  }

  try {
    const registration = await navigator.serviceWorker.ready;
    return registration.active ? 'registered' : 'registered';
  } catch {
    return 'no-permission';
  }
}

/**
 * Build id used to version service worker caches. Falls back to a stable
 * value when no build id is injected at build time.
 */
export function getBuildId(): string {
  // Next.js only inlines NEXT_PUBLIC_* variables into client bundles, and it
  // must see the literal `process.env.NAME` expression to do so.
  return (
    process.env.NEXT_PUBLIC_BUILD_ID ||
    process.env.NEXT_PUBLIC_APP_VERSION ||
    process.env.NEXT_PUBLIC_VERCEL_GIT_COMMIT_SHA ||
    'dev'
  );
}

/**
 * Register the service worker with a build-id query string so a new deploy
 * installs a fresh worker and cache namespace instead of serving stale JS.
 */
export function registerSW(): Promise<ServiceWorkerRegistration> {
  const buildId = getBuildId();
  return navigator.serviceWorker.register(`/sw.js?build=${encodeURIComponent(buildId)}`);
}

/**
 * Subscribe to service worker updates. When a new worker is waiting (or a
 * controller change occurs after an update), the callback is invoked so the
 * UI can prompt the user to reload.
 */
export function onSWUpdate(callback: () => void): () => void {
  if (typeof navigator === 'undefined' || !('serviceWorker' in navigator)) {
    return () => {};
  }

  let notified = false;
  const notify = () => {
    if (notified) return;
    notified = true;
    callback();
  };

  const handleControllerChange = () => notify();
  navigator.serviceWorker.addEventListener('controllerchange', handleControllerChange);

  let registration: ServiceWorkerRegistration | undefined;
  const checkWaiting = (reg: ServiceWorkerRegistration) => {
    if (reg.waiting) notify();
    reg.addEventListener('updatefound', () => {
      const installing = reg.installing;
      if (!installing) return;
      installing.addEventListener('statechange', () => {
        if (installing.state === 'installed' && navigator.serviceWorker.controller) {
          notify();
        }
      });
    });
  };

  navigator.serviceWorker.ready.then((reg) => {
    registration = reg;
    checkWaiting(reg);
    reg.update().catch(() => {});
  });

  return () => {
    navigator.serviceWorker.removeEventListener('controllerchange', handleControllerChange);
    if (registration) {
      registration.update().catch(() => {});
    }
  };
}

/**
 * Apply a pending service worker update and reload the page so the new build
 * is served. Safe to call from a reload prompt.
 */
export async function applySWUpdate(): Promise<void> {
  if (typeof navigator === 'undefined' || !('serviceWorker' in navigator)) {
    window.location.reload();
    return;
  }

  const registration = await navigator.serviceWorker.ready;
  if (registration.waiting) {
    registration.waiting.postMessage({ type: 'SKIP_WAITING' });
  }
  window.location.reload();
}
