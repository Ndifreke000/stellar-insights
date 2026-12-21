import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import {
  AnalyticsAPIModule,
  SDKError,
  TypeScriptTypes,
} from "../src/index.js";
import type { AnalyticsAPIModuleParams } from "../src/types/analytics_api_module.js";
import type { TypeScriptTypesParams } from "../src/types/typescript_types.js";

describe("SDK extensions", () => {
  beforeEach(() => {
    vi.resetAllMocks();
  });

  describe("AnalyticsAPIModule", () => {
    it("records analytics events with typed response", async () => {
      const analytics = new AnalyticsAPIModule({ apiKey: "key" });
      const result = await analytics.execute({ event: "payment.created", payload: { amount: 150 } });
      expect(result.success).toBe(true);
      expect(result.data.recordedEvent).toBe("payment.created");
      expect(result.data.properties.amount).toBe(150);
    });

    it("throws SDKError if event is invalid", async () => {
      const analytics = new AnalyticsAPIModule();
      await expect(analytics.execute({ event: "", payload: {} } as AnalyticsAPIModuleParams)).rejects.toBeInstanceOf(SDKError);
    });
  });

  describe("TypeScriptTypes", () => {
    it("resolves successfully with valid typeName", async () => {
      const ts = new TypeScriptTypes({ apiKey: "key" });
      const result = await ts.execute({ typeName: "Anchor", verbose: true });
      expect(result.success).toBe(true);
      expect(result.data.typeName).toBe("Anchor");
      expect(result.data.verbose).toBe(true);
      expect(typeof result.data.resolvedAt).toBe("string");
    });

    it("attaches optional metadata to result", async () => {
      const ts = new TypeScriptTypes();
      const result = await ts.execute({ typeName: "Corridor", metadata: { version: 2 } });
      expect(result.data.metadata).toEqual({ version: 2 });
    });

    it("throws SDKError when typeName is empty", async () => {
      const ts = new TypeScriptTypes();
      await expect(ts.execute({ typeName: "" } as TypeScriptTypesParams)).rejects.toBeInstanceOf(SDKError);
    });

    it("throws SDKError when typeName is missing", async () => {
      const ts = new TypeScriptTypes();
      await expect(ts.execute({} as TypeScriptTypesParams)).rejects.toBeInstanceOf(SDKError);
    });
  });
});
