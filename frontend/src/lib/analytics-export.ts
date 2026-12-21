/**
 * Client for the backend corridor export endpoint (#2998).
 *
 * `GET {API_BASE_URL}/export/corridors?format=csv|json|excel&start_date&end_date`
 * returns the file plus cost headers (`X-Cost-Estimate`, `X-Remaining-Budget`,
 * `X-Total-Budget`, `X-Tier`, `X-Budget-Refresh-At`). The body is streamed so
 * large ranges can report progress.
 */
export type ServerExportFormat = "csv" | "json" | "excel";

export interface ExportCost {
  estimate: number | null;
  remainingBudget: number | null;
  totalBudget: number | null;
  tier: string | null;
  /** Unix seconds when the budget refreshes. */
  budgetRefreshAt: number | null;
}

export interface ExportResult {
  blob: Blob;
  filename: string;
  cost: ExportCost;
}

/** Bytes received so far and the total, when the server sent Content-Length. */
export type ExportProgress = (received: number, total: number | null) => void;

export class ExportError extends Error {
  constructor(
    message: string,
    public readonly status: number,
    public readonly code: string | null = null,
    public readonly cost: ExportCost | null = null,
  ) {
    super(message);
    this.name = "ExportError";
  }
}

const DEFAULT_FILENAMES: Record<ServerExportFormat, string> = {
  csv: "corridors_export.csv",
  json: "corridors_export.json",
  excel: "corridors_export.xlsx",
};

export function buildCorridorExportUrl(
  baseUrl: string,
  opts: { format: ServerExportFormat; start: Date | null; end: Date | null; corridorId?: string },
): string {
  const params = new URLSearchParams({ format: opts.format });
  if (opts.start) params.set("start_date", opts.start.toISOString());
  if (opts.end) params.set("end_date", opts.end.toISOString());
  if (opts.corridorId) params.set("corridor_id", opts.corridorId);
  return `${baseUrl.replace(/\/+$/, "")}/export/corridors?${params.toString()}`;
}

function num(v: string | null): number | null {
  if (v === null || v.trim() === "") return null;
  const n = Number(v);
  return Number.isFinite(n) ? n : null;
}

export function parseCostHeaders(headers: Headers): ExportCost {
  return {
    estimate: num(headers.get("x-cost-estimate")),
    remainingBudget: num(headers.get("x-remaining-budget")),
    totalBudget: num(headers.get("x-total-budget")),
    tier: headers.get("x-tier"),
    budgetRefreshAt: num(headers.get("x-budget-refresh-at")),
  };
}

export function filenameFromDisposition(disposition: string | null, fallback: string): string {
  const m = disposition?.match(/filename\*?=(?:UTF-8'')?"?([^";]+)"?/i);
  return m ? decodeURIComponent(m[1]) : fallback;
}

/** Pull a human-readable message out of the backend's error JSON. */
async function errorMessage(res: Response): Promise<{ message: string; code: string | null }> {
  const text = await res.text().catch(() => "");
  try {
    const body = JSON.parse(text);
    const err = typeof body.error === "object" && body.error !== null ? body.error : body;
    const message = err.message ?? body.message ?? (typeof body.error === "string" ? body.error : null);
    const code = err.code ?? body.code ?? null;
    if (message) return { message: String(message), code: code ? String(code) : null };
  } catch {
    // not JSON
  }
  return { message: text || `Export failed (${res.status})`, code: null };
}

export async function fetchCorridorExport(
  url: string,
  format: ServerExportFormat,
  onProgress?: ExportProgress,
  fetchImpl: typeof fetch = fetch,
): Promise<ExportResult> {
  const res = await fetchImpl(url, { cache: "no-store" });
  const cost = parseCostHeaders(res.headers);
  if (!res.ok) {
    const { message, code } = await errorMessage(res);
    throw new ExportError(message, res.status, code, cost);
  }

  const total = num(res.headers.get("content-length"));
  const type = res.headers.get("content-type") ?? "application/octet-stream";
  let blob: Blob;
  if (res.body && typeof res.body.getReader === "function") {
    const reader = res.body.getReader();
    const chunks: Uint8Array[] = [];
    let received = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (value) {
        chunks.push(value);
        received += value.byteLength;
        onProgress?.(received, total);
      }
    }
    blob = new Blob(chunks as BlobPart[], { type });
  } else {
    blob = await res.blob();
    onProgress?.(blob.size, total);
  }

  return {
    blob,
    filename: filenameFromDisposition(res.headers.get("content-disposition"), DEFAULT_FILENAMES[format]),
    cost,
  };
}

export function saveBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  document.body.removeChild(a);
  URL.revokeObjectURL(url);
}
