import { afterEach, describe, expect, it, vi } from "vitest";
import { downloadCsv, escapeCsvCell, inferColumns, slugifyFilename, toCsv } from "@/lib/csv";

describe("escapeCsvCell", () => {
  it("quotes commas, quotes and newlines", () => {
    expect(escapeCsvCell("a,b")).toBe('"a,b"');
    expect(escapeCsvCell('say "hi"')).toBe('"say ""hi"""');
    expect(escapeCsvCell("line1\nline2")).toBe('"line1\nline2"');
  });

  it("neutralises formula injection in text but keeps negative numbers", () => {
    expect(escapeCsvCell("=HYPERLINK(\"x\")")).toBe("\"'=HYPERLINK(\"\"x\"\")\"");
    expect(escapeCsvCell("+1")).toBe("'+1");
    expect(escapeCsvCell("@SUM(A1)")).toBe("'@SUM(A1)");
    expect(escapeCsvCell(-5)).toBe("-5");
  });

  it("formats other types", () => {
    expect(escapeCsvCell(null)).toBe("");
    expect(escapeCsvCell(undefined)).toBe("");
    expect(escapeCsvCell(Number.NaN)).toBe("");
    expect(escapeCsvCell(true)).toBe("true");
    expect(escapeCsvCell(new Date("2026-01-02T03:04:05Z"))).toBe("2026-01-02T03:04:05.000Z");
    expect(escapeCsvCell(new Date("nope"))).toBe("");
  });
});

describe("toCsv", () => {
  it("writes a header and CRLF rows using formatters", () => {
    const rows = [
      { t: "2026-01-01", v: 1.5, note: "ok" },
      { t: "2026-01-02", v: 2, note: "a,b" },
    ];
    const csv = toCsv(rows, [
      { key: "t", label: "Time" },
      { key: "v", label: "Value (%)", format: (v) => (v as number).toFixed(1) },
      { key: "note", label: "Note" },
    ]);
    expect(csv).toBe('Time,Value (%),Note\r\n2026-01-01,1.5,ok\r\n2026-01-02,2.0,"a,b"');
  });

  it("infers columns from the first row", () => {
    expect(inferColumns([{ a: 1, b: 2 }]).map((c) => c.key)).toEqual(["a", "b"]);
    expect(inferColumns([])).toEqual([]);
  });
});

describe("slugifyFilename", () => {
  it("makes safe names", () => {
    expect(slugifyFilename("USDC → XLM: Volume (7d)")).toBe("usdc-xlm-volume-7d");
    expect(slugifyFilename("!!!")).toBe("export");
  });
});

describe("downloadCsv", () => {
  afterEach(() => vi.restoreAllMocks());

  it("downloads a BOM-prefixed CSV blob with a .csv name", async () => {
    const created: Blob[] = [];
    vi.spyOn(URL, "createObjectURL").mockImplementation((b) => {
      created.push(b as Blob);
      return "blob:x";
    });
    vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => {});
    downloadCsv("a,b", "report");
    expect(click).toHaveBeenCalled();
    expect(created[0].type).toBe("text/csv;charset=utf-8");
    const bytes = new Uint8Array(await created[0].arrayBuffer());
    expect(Array.from(bytes.slice(0, 3))).toEqual([0xef, 0xbb, 0xbf]);
  });
});
