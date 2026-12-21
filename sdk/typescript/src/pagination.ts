import type { HttpClient } from "./http.js";
import type { PaginationParams } from "./types/index.js";

export interface PaginatedResult<T> {
  data: T[];
  cursor?: string;
}

/**
 * Helper to paginate through API results with cursor tracking.
 * Detects wrap-around (cursor seen twice) and breaks to prevent infinite loops.
 * Falls back to data length detection for normal pagination termination.
 *
 * @param httpClient - HTTP client to use for requests
 * @param endpoint - API endpoint path
 * @param pageSize - Number of items per page
 * @param options - Optional pagination parameters and request options
 * @yields Paginated results until end-of-results or cursor wrap-around detected
 */
export async function* paginate<T>(
  httpClient: HttpClient,
  endpoint: string,
  pageSize: number = 100,
  options?: { params?: PaginationParams; headers?: Record<string, string> },
): AsyncGenerator<PaginatedResult<T>> {
  const seenCursors = new Set<string>();
  let cursor: string | undefined;
  let page = 0;

  while (true) {
    const params = { ...options?.params, limit: pageSize };
    if (cursor) {
      (params as Record<string, unknown>).cursor = cursor;
    }

    const result = await httpClient.request<PaginatedResult<T>>("GET", endpoint, {
      params: params as Record<string, unknown>,
      headers: options?.headers,
    });

    yield result;

    // The API returns the next page token inside the pagination envelope;
    // a top-level `cursor` is still honoured for older/mock endpoints.
    const envelope = result as {
      cursor?: string;
      pagination?: { next_cursor?: string | null };
    };
    const nextCursor = envelope.pagination?.next_cursor ?? envelope.cursor;

    // End of results: data length < page size or no cursor in response
    if (result.data.length < pageSize || !nextCursor) {
      break;
    }

    // Wrap-around detection: about to reuse a cursor already fetched.
    // Checked against the cursor the *next* request would use - otherwise
    // detection lags a full extra request behind the actual repeat.
    if (seenCursors.has(nextCursor)) {
      break;
    }
    seenCursors.add(nextCursor);

    cursor = nextCursor;
    page++;
  }
}

/**
 * Collect all paginated results into a single array.
 *
 * @param httpClient - HTTP client to use for requests
 * @param endpoint - API endpoint path
 * @param pageSize - Number of items per page
 * @param options - Optional pagination parameters and request options
 * @returns Array of all items from all pages
 */
export async function paginateAll<T>(
  httpClient: HttpClient,
  endpoint: string,
  pageSize: number = 100,
  options?: { params?: PaginationParams; headers?: Record<string, string> },
): Promise<T[]> {
  const all: T[] = [];
  for await (const result of paginate<T>(httpClient, endpoint, pageSize, options)) {
    all.push(...result.data);
  }
  return all;
}
