/**
 * CSV building for chart/table exports (RFC 4180 quoting) with protection
 * against spreadsheet formula injection.
 */

export type CsvValue = string | number | boolean | null | undefined | Date;

export interface CsvColumn<Row> {
  key: keyof Row & string;
  label: string;
  /** Optional formatter; its result is quoted/escaped like any other value. */
  format?: (value: Row[keyof Row], row: Row) => CsvValue;
}

/** Characters that make Excel/Sheets treat a cell as a formula. */
const FORMULA_PREFIX = /^[=+\-@\t\r]/;

export function escapeCsvCell(value: CsvValue): string {
  if (value === null || value === undefined) return "";
  if (value instanceof Date) return Number.isNaN(value.getTime()) ? "" : value.toISOString();
  if (typeof value === "number") return Number.isFinite(value) ? String(value) : "";
  if (typeof value === "boolean") return value ? "true" : "false";
  let s = value;
  // Neutralise formulas in text (numbers are emitted above, so "-5" stays numeric).
  if (FORMULA_PREFIX.test(s)) s = `'${s}`;
  if (/[",\n\r]/.test(s)) s = `"${s.replace(/"/g, '""')}"`;
  return s;
}

export function toCsv<Row extends object>(rows: Row[], columns: CsvColumn<Row>[]): string {
  const header = columns.map((c) => escapeCsvCell(c.label)).join(",");
  const body = rows.map((row) =>
    columns
      .map((c) => {
        const raw = row[c.key];
        const value = c.format ? c.format(raw, row) : (raw as unknown as CsvValue);
        return escapeCsvCell(value);
      })
      .join(","),
  );
  return [header, ...body].join("\r\n");
}

/** Infer columns from the keys of the first row (for quick chart exports). */
export function inferColumns<Row extends object>(rows: Row[]): CsvColumn<Row>[] {
  if (rows.length === 0) return [];
  return (Object.keys(rows[0]) as (keyof Row & string)[]).map((key) => ({
    key,
    label: key,
  }));
}

/** Make a filesystem-friendly slug for download names. */
export function slugifyFilename(name: string): string {
  return (
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 80) || "export"
  );
}

export function downloadBlob(blob: Blob, filename: string): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  // Give the browser a tick to start the download before revoking.
  setTimeout(() => URL.revokeObjectURL(url), 0);
}

/** Download CSV text; the BOM makes Excel open UTF-8 correctly. */
export function downloadCsv(csv: string, filename: string): void {
  const name = filename.endsWith(".csv") ? filename : `${filename}.csv`;
  downloadBlob(new Blob(["﻿", csv], { type: "text/csv;charset=utf-8" }), name);
}
