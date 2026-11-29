"use client";

import { useCallback, useEffect, useRef, useState } from "react";

/**
 * Copy the current page URL (or a given one) to the clipboard and expose a
 * short-lived `copied` flag for button feedback.
 */
export function useCopyLink(resetMs = 2000) {
  const [copied, setCopied] = useState(false);
  const [failed, setFailed] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);

  useEffect(() => () => {
    if (timer.current) clearTimeout(timer.current);
  }, []);

  const copy = useCallback(
    async (url?: string) => {
      const target = url ?? (typeof window !== "undefined" ? window.location.href : "");
      try {
        await navigator.clipboard.writeText(target);
        setCopied(true);
        setFailed(false);
      } catch {
        setFailed(true);
        setCopied(false);
      }
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => {
        setCopied(false);
        setFailed(false);
      }, resetMs);
    },
    [resetMs],
  );

  return { copied, failed, copy };
}
