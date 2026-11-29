"use client";

/**
 * Deep-linkable view state.
 *
 * `useUrlState` keeps a small set of view settings (time range, sort key,
 * selected ids, ...) in the query string so a chart or table can be shared by
 * copying the URL. Values that equal their default are left out of the URL to
 * keep links short. Updates use `router.replace` so they do not flood the
 * history stack.
 */
import { useCallback, useMemo } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";

export type UrlParamValue = string | number | boolean | string[];

export type UrlStateSchema = Record<string, UrlParamValue>;

/** Decode one query value using the default's type as the schema. */
export function decodeParam<T extends UrlParamValue>(
  raw: string | null,
  fallback: T,
  allowed?: readonly string[],
): T {
  if (raw === null) return fallback;
  if (Array.isArray(fallback)) {
    const list = raw
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    return (allowed ? list.filter((v) => allowed.includes(v)) : list) as T;
  }
  switch (typeof fallback) {
    case "number": {
      const n = Number(raw);
      return (Number.isFinite(n) ? n : fallback) as T;
    }
    case "boolean":
      if (raw === "1" || raw === "true") return true as T;
      if (raw === "0" || raw === "false") return false as T;
      return fallback;
    default:
      if (allowed && !allowed.includes(raw)) return fallback;
      return raw as T;
  }
}

/** Encode one value for the query string; `null` means "omit". */
export function encodeParam(
  value: UrlParamValue,
  fallback: UrlParamValue,
): string | null {
  if (Array.isArray(value)) {
    const fb = Array.isArray(fallback) ? fallback : [];
    if (value.length === fb.length && value.every((v, i) => v === fb[i])) {
      return null;
    }
    return value.length ? value.join(",") : null;
  }
  if (value === fallback) return null;
  if (typeof value === "boolean") return value ? "1" : "0";
  return String(value);
}

/** Read every key of `defaults` from a query string. */
export function readUrlState<S extends UrlStateSchema>(
  params: URLSearchParams,
  defaults: S,
  allowed: Partial<Record<keyof S, readonly string[]>> = {},
): S {
  const out = {} as S;
  for (const key of Object.keys(defaults) as (keyof S & string)[]) {
    out[key] = decodeParam(params.get(key), defaults[key], allowed[key]);
  }
  return out;
}

/**
 * Merge `patch` into the query string. Keys outside the schema are kept so
 * unrelated parameters (e.g. `ids` on another component) survive.
 */
export function writeUrlState<S extends UrlStateSchema>(
  params: URLSearchParams,
  defaults: S,
  patch: Partial<S>,
): URLSearchParams {
  const next = new URLSearchParams(params.toString());
  for (const key of Object.keys(patch) as (keyof S & string)[]) {
    const value = patch[key];
    if (value === undefined) continue;
    const encoded = encodeParam(value, defaults[key]);
    if (encoded === null) next.delete(key);
    else next.set(key, encoded);
  }
  return next;
}

export function useUrlState<S extends UrlStateSchema>(
  defaults: S,
  allowed: Partial<Record<keyof S, readonly string[]>> = {},
): [S, (patch: Partial<S>) => void] {
  const searchParams = useSearchParams();
  const router = useRouter();
  const pathname = usePathname();

  // Callers usually pass object literals; key the memo on their content.
  const defaultsKey = JSON.stringify(defaults);
  const allowedKey = JSON.stringify(allowed);
  const query = searchParams?.toString() ?? "";

  const state = useMemo(
    () => readUrlState(new URLSearchParams(query), defaults, allowed),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [query, defaultsKey, allowedKey],
  );

  const setState = useCallback(
    (patch: Partial<S>) => {
      const next = writeUrlState(new URLSearchParams(query), defaults, patch);
      const qs = next.toString();
      router.replace(qs ? `${pathname}?${qs}` : pathname, { scroll: false });
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [query, pathname, router, defaultsKey],
  );

  return [state, setState];
}
