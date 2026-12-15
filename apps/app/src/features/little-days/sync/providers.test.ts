import { expect, it } from "vitest";
import { availableProviders, providerDefinition, providerSchema } from "./providers";

it("offers cross-platform Alipan alongside iCloud on iOS", () => {
  expect(availableProviders(true)).toEqual(["icloud", "alipan", "alipan_web"]);
  expect(availableProviders(false)).toEqual(["alipan", "alipan_web"]);
  expect(providerDefinition("icloud").authorization).toBe("system");
  expect(providerDefinition("alipan").authorization).toBe("qr");
});
it("registers the opt-in web session provider with webview authorization", () => {
  expect(availableProviders(true)).toEqual(["icloud", "alipan", "alipan_web"]);
  expect(availableProviders(false)).toEqual(["alipan", "alipan_web"]);
  expect(providerDefinition("alipan_web").authorization).toBe("webview");
  expect(providerSchema.parse("alipan_web")).toBe("alipan_web");
});
it("only accepts registered providers, including for persisted bindings", () => {
  for (const id of ["icloud", "alipan", "alipan_web"]) expect(providerSchema.parse(id)).toBe(id);
  for (const id of ["unknown", "__proto__", "toString", "", null, {}]) {
    expect(providerSchema.safeParse(id).success).toBe(false);
  }
});
