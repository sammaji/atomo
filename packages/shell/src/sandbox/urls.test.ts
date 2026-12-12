import { describe, expect, it } from "vitest";
import { pluginLabel, pluginUrl, protocolUrl } from "./urls";

describe("atomo-plugin URLs", () => {
  it("encodes plugin IDs as one reversible DNS label (same as plugin_protocol.rs)", () => {
    expect(pluginLabel("acme.hash")).toBe("acme-0hash");
    expect(pluginLabel("dev.hello-sandbox")).toBe("dev-0hello-1sandbox");
    expect(pluginLabel("a--b.c")).toBe("a-1-1b-0c");
    expect(pluginLabel("a.b.c")).toBe("a-0b-0c");
    expect(() => pluginLabel("Acme.Hash")).toThrow();
    expect(() => pluginLabel("nodot")).toThrow();
    expect(() => pluginLabel(`a.${"b".repeat(70)}`)).toThrow();
  });

  it("builds both platform forms", () => {
    expect(pluginUrl("acme.hash", "/__sandbox", false)).toBe("atomo-plugin://acme-0hash/__sandbox");
    expect(pluginUrl("acme.hash", "frontend/index.js", true)).toBe("http://atomo-plugin.acme-0hash.localhost/frontend/index.js");
    expect(protocolUrl("sandbox", "__sandbox", false)).toBe("atomo-plugin://sandbox/__sandbox");
  });
});
