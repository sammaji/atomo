import type { PluginContext } from "@atomo/sdk";
import { describe, expect, it } from "vitest";
import { resolveContainers } from "./open";

function fakeCtx(answer: (uri: string) => Promise<{ uri: string | null }>, seen: string[] = []): PluginContext {
  return {
    kernel: {
      call: (method: string, params: { uri: string }) => {
        expect(method).toBe("vfs.containerFor");
        seen.push(params.uri);
        return answer(params.uri);
      },
    },
  } as unknown as PluginContext;
}

describe("resolveContainers", () => {
  it("opens archives as folders and the rest with the OS, in order", async () => {
    const ctx = fakeCtx(async (uri) => ({ uri: uri.endsWith(".zip") ? `zip:${uri}!/` : null }));
    const r = await resolveContainers(ctx, ["file:///a/x.txt", "file:///a/b.zip", "file:///a/c.zip", "file:///a/y.png"]);
    expect(r.containers).toEqual(["zip:file:///a/b.zip!/", "zip:file:///a/c.zip!/"]);
    expect(r.external).toEqual(["file:///a/x.txt", "file:///a/y.png"]);
  });

  it("falls back to the OS when the lookup fails", async () => {
    const ctx = fakeCtx(async () => {
      throw new Error("vfs unavailable");
    });
    const r = await resolveContainers(ctx, ["file:///a/b.zip"]);
    expect(r).toEqual({ containers: [], external: ["file:///a/b.zip"] });
  });

  it("bounds concurrent lookups", async () => {
    let inFlight = 0;
    let peak = 0;
    const ctx = fakeCtx(async () => {
      peak = Math.max(peak, ++inFlight);
      await new Promise((r) => setTimeout(r, 1));
      inFlight--;
      return { uri: null };
    });
    const uris = Array.from({ length: 50 }, (_, i) => `file:///f${i}`);
    const r = await resolveContainers(ctx, uris);
    expect(r.external).toEqual(uris);
    expect(peak).toBeLessThanOrEqual(16);
  });
});
