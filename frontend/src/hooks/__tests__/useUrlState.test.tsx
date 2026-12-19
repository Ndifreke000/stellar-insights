import { describe, expect, it, vi, beforeEach } from "vitest";
import { act, renderHook } from "@testing-library/react";
import {
  decodeParam,
  encodeParam,
  readUrlState,
  writeUrlState,
  useUrlState,
} from "@/hooks/useUrlState";

const replace = vi.fn();
let currentQuery = "";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ replace }),
  usePathname: () => "/en/corridors/x",
  useSearchParams: () => new URLSearchParams(currentQuery),
}));

describe("decodeParam", () => {
  it("falls back when missing", () => {
    expect(decodeParam(null, "7d")).toBe("7d");
  });
  it("respects the allow-list for strings and arrays", () => {
    expect(decodeParam("1y", "7d", ["24h", "7d"])).toBe("7d");
    expect(decodeParam("24h", "7d", ["24h", "7d"])).toBe("24h");
    expect(decodeParam("a,zz,b", [] as string[], ["a", "b"])).toEqual(["a", "b"]);
  });
  it("parses numbers and booleans, rejecting junk", () => {
    expect(decodeParam("12", 1)).toBe(12);
    expect(decodeParam("x", 1)).toBe(1);
    expect(decodeParam("1", false)).toBe(true);
    expect(decodeParam("false", true)).toBe(false);
    expect(decodeParam("maybe", true)).toBe(true);
  });
  it("splits lists and drops blanks", () => {
    expect(decodeParam("a, b,,c", [] as string[])).toEqual(["a", "b", "c"]);
  });
});

describe("encodeParam", () => {
  it("omits defaults", () => {
    expect(encodeParam("7d", "7d")).toBeNull();
    expect(encodeParam(false, false)).toBeNull();
    expect(encodeParam([], [])).toBeNull();
  });
  it("encodes non-defaults", () => {
    expect(encodeParam(true, false)).toBe("1");
    expect(encodeParam(false, true)).toBe("0");
    expect(encodeParam(3, 1)).toBe("3");
    expect(encodeParam(["a", "b"], [])).toBe("a,b");
  });
});

describe("readUrlState / writeUrlState", () => {
  const defaults = { range: "7d", compare: false, ids: [] as string[] };

  it("round-trips", () => {
    const params = writeUrlState(new URLSearchParams(), defaults, {
      range: "30d",
      compare: true,
      ids: ["x", "y"],
    });
    expect(params.toString()).toBe("range=30d&compare=1&ids=x%2Cy");
    expect(readUrlState(params, defaults)).toEqual({
      range: "30d",
      compare: true,
      ids: ["x", "y"],
    });
  });

  it("keeps unrelated params and removes defaulted ones", () => {
    const params = writeUrlState(
      new URLSearchParams("other=1&range=30d"),
      defaults,
      { range: "7d" },
    );
    expect(params.toString()).toBe("other=1");
  });
});

describe("useUrlState", () => {
  beforeEach(() => {
    replace.mockClear();
    currentQuery = "range=24h&foo=bar";
  });

  it("reads state and writes a patched URL without scrolling", () => {
    const { result } = renderHook(() =>
      useUrlState({ range: "7d", compare: false }, { range: ["24h", "7d", "30d"] }),
    );
    expect(result.current[0]).toEqual({ range: "24h", compare: false });
    act(() => result.current[1]({ compare: true }));
    expect(replace).toHaveBeenCalledWith(
      "/en/corridors/x?range=24h&foo=bar&compare=1",
      { scroll: false },
    );
  });

  it("drops the query string entirely when everything is default", () => {
    currentQuery = "range=24h";
    const { result } = renderHook(() => useUrlState({ range: "7d" }));
    act(() => result.current[1]({ range: "7d" }));
    expect(replace).toHaveBeenCalledWith("/en/corridors/x", { scroll: false });
  });
});
