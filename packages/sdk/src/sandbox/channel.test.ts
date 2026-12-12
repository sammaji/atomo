import { describe, expect, it } from "vitest";
import { SandboxChannel } from "./channel";
import { FN, decodeValue, encodeValue } from "./protocol";

const tick = () => new Promise((r) => setTimeout(r, 10));

describe("sandbox channel", () => {
  it("replaces functions by handles and never ships them", () => {
    const f = () => 1;
    const encoded = encodeValue({ a: [f, 2], b: { c: f }, d: new Set([1]), __proto__x: 1 }, () => 7) as Record<string, unknown>;
    expect(encoded).toEqual({ a: [{ [FN]: 7 }, 2], b: { c: { [FN]: 7 } }, d: new Set([1]), __proto__x: 1 });
    expect(encodeValue({ f }, undefined)).toEqual({});
    const decoded = decodeValue(JSON.parse('{"__proto__": {"polluted": true}, "x": {"__atomoFn": 3}}'), (id) => `stub${id}`) as Record<string, unknown>;
    expect(decoded.x).toBe("stub3");
    expect(({} as Record<string, unknown>).polluted).toBeUndefined();
    expect(Object.getPrototypeOf(decoded)).toBe(Object.prototype);
  });

  it("keeps a handle alive when it was re-sent after the host's release", async () => {
    const { port1: sandboxSide, port2: hostSide } = new MessageChannel();
    const channel = new SandboxChannel(sandboxSide as unknown as MessagePort);
    const seen: Array<{ seq: number; params: unknown }> = [];
    hostSide.onmessage = (e) => seen.push(e.data);
    const handler = () => "ok";
    void channel.request("a", { handler }).catch(() => {});
    void channel.request("b", { handler }).catch(() => {});
    await tick();
    const id = (seen[0]!.params as { handler: Record<string, number> }).handler[FN]!;
    expect(channel.handleCount).toBe(1);
    // The host released it having seen only the first message: the second still holds it.
    hostSide.postMessage({ t: "release", fns: [id], seq: seen[0]!.seq });
    await tick();
    expect(channel.handleCount).toBe(1);
    hostSide.postMessage({ t: "release", fns: [id], seq: seen[1]!.seq });
    await tick();
    expect(channel.handleCount).toBe(0);
    hostSide.close();
  });

  it("answers pings and calls; invoke results come back", async () => {
    const { port1: sandboxSide, port2: hostSide } = new MessageChannel();
    const channel = new SandboxChannel(sandboxSide as unknown as MessagePort);
    channel.setHandlers({ call: async (op) => `did ${op}`, push: () => {} });
    const seen: Array<Record<string, unknown>> = [];
    hostSide.onmessage = (e) => seen.push(e.data);
    const f = (x: number) => x + 1;
    void channel.request("r", { f }).catch(() => {});
    hostSide.postMessage({ t: "ping", n: 4 });
    hostSide.postMessage({ t: "call", id: 1, op: "activate" });
    await tick();
    const id = ((seen.find((m) => m.t === "req")!.params as Record<string, Record<string, number>>).f)[FN]!;
    hostSide.postMessage({ t: "invoke", fn: id, args: [41], call: 9 });
    await tick();
    expect(seen).toEqual(
      expect.arrayContaining([
        { t: "pong", n: 4 },
        expect.objectContaining({ t: "callResult", id: 1, ok: true, value: "did activate" }),
        expect.objectContaining({ t: "invokeResult", call: 9, ok: true, value: 42 }),
      ]),
    );
    hostSide.close();
  });
});
