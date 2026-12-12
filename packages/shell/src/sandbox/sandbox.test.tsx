// The sandbox pipeline end to end, in one process: the real worker runtime
// (`@atomo/sdk/sandbox` on Remote DOM's DOM polyfill), the MessagePort
// transport, the host bridge, the sandbox (heartbeat, stubs, receiver gate)
// and the plugin host, over a fake kernel. Only the container is fake: it
// starts the plugin module in-process instead of in a frame's worker.

import { describe, expect, it, vi } from "vitest";
import { startSandbox } from "@atomo/sdk/sandbox";
import { definePlugin, tabViewProps, usePluginContext, useContextKey, useSetting, type PluginContext, type PluginInfo, type PluginModule, type RegistrySnapshot } from "@atomo/sdk";
import { Button, CodeEditor, DataTable, DiffView, Disclosure, Markdown, Split, Stack, Text, Tree, Treemap } from "@atomo/ui/remote";
import { createElement, useState } from "react";
import type { RemoteReceiver } from "@remote-dom/core/receivers";
import { whenEngine } from "../test/fixtures";
import type { KernelPort } from "../core/kernelPort";
import { Shell } from "../shell";
import { SandboxBridge } from "./bridge";
import type { SandboxContainer } from "./containers";
import { SandboxHost } from "./host";
import type { WatchdogOptions } from "./sandbox";

// The worker runtime installed Remote DOM's DOM polyfill in this process; the
// shell's own DOM touches need the little it lacks.
(document as unknown as { hasFocus?: () => boolean }).hasFocus ??= () => true;

const ID = "dev.test";
const OTHER = "dev.other";

function info(id: string, patch: Partial<PluginInfo> = {}): PluginInfo {
  return {
    id,
    version: "0.1.0",
    displayName: id,
    description: "",
    tier: "dev",
    state: "resolved",
    error: null,
    warnings: [],
    hasBackend: false,
    frontend: "sandbox",
    dependencies: [],
    activationEvents: [],
    ...patch,
  };
}

function snapshot(): RegistrySnapshot {
  return {
    hash: "h1",
    plugins: [info(ID), info(OTHER)],
    extensionPoints: [],
    contributions: {
      "atomo.workbench/tabs": [{ plugin: ID, value: [{ id: `${ID}.tab`, title: "Tab" }] }],
      "atomo.workbench/views": [
        { plugin: ID, value: [{ id: `${ID}.view`, title: "View", slot: "inspector" }] },
        { plugin: OTHER, value: [{ id: `${OTHER}.view`, title: "Other", slot: "inspector" }] },
      ],
    },
    commands: [
      { id: `${ID}.hello`, title: "Hello", plugin: ID, half: "frontend", hidden: false },
      { id: `${ID}.backend`, title: "Backend", plugin: ID, half: "backend", hidden: false },
      { id: `${OTHER}.cmd`, title: "Other", plugin: OTHER, half: "frontend", hidden: false },
    ],
    settings: {},
  };
}

interface KernelCall {
  method: string;
  params: Record<string, unknown>;
  asPlugin: string | null;
}

function fakeKernel() {
  const calls: KernelCall[] = [];
  const storage = new Map<string, unknown>();
  const streams = new Map<number, () => void>();
  let nextStream = 100;
  const port = (asPlugin: string | null): KernelPort => ({
    call: async <T,>(method: string, params?: unknown) => {
      const p = (params ?? {}) as Record<string, unknown>;
      calls.push({ method, params: p, asPlugin });
      // Mirrors the kernel: behind a bridge, identity is bound and internal methods are refused.
      const plugin = asPlugin ?? (p.plugin as string);
      const api = ["context.set", "events.publish", "events.unsubscribe", "storage.get", "storage.set", "commands.execute", "settings.getAll", "context.get", "vfs.stat", "vfs.list", "vfs.read", "vfs.write", "auth.authorize", "auth.status", "auth.signOut"];
      if (asPlugin && !api.includes(method)) {
        throw { code: "forbidden", message: `${method} is internal` };
      }
      if (method === "context.set" && !String(p.key).startsWith(`plugin.${plugin}.`)) throw { code: "forbidden", message: "not your namespace" };
      if (method === "storage.get") return (storage.get(`${plugin}|${p.scope}|${p.key}`) ?? null) as T;
      if (method === "storage.set") return void storage.set(`${plugin}|${p.scope}|${p.key}`, p.value) as T;
      if (method === "commands.execute") return { ran: p.id, as: plugin } as T;
      if (method === "broker.beginInvocation") return { invocationId: "fi1" } as T;
      if (method === "events.unsubscribe") streams.get(Number(p.subscriptionId))?.();
      if (method === "vfs.read") return { text: "# hi", size: 4, eof: true, version: "00000000000000aa" } as T;
      if (method === "vfs.list") return (p.cursor ? { entries: [{ name: "b" }], done: true } : { entries: [{ name: "a" }], next: 1, done: false }) as T;
      if (method === "auth.status") return { signedIn: true, account: "me@example.com" } as T;
      return null as T;
    },
    stream: async <T, E>(method: string, params: unknown, onEvent: (e: E) => void) => {
      calls.push({ method, params: params as Record<string, unknown>, asPlugin });
      if (method === "events.subscribe") return { subscriptionId: 7 } as T;
      const id = nextStream++;
      onEvent({ type: "started", subscriptionId: id } as E);
      if (method === "vfs.diskUsage") {
        onEvent({ type: "progress", scanned: 10, bytes: 1000 } as E);
        return { root: { name: "a", uri: "file:///a", kind: "directory", size: 1000, count: 10, children: [] }, scanned: 10, bytes: 1000, errors: 0, elapsedMs: 1 } as T;
      }
      if ((params as { program?: string }).program === "sleep") {
        // Runs until unsubscribed, like a long program.
        await new Promise<void>((resolve) => streams.set(id, resolve));
        throw { code: "cancelled", message: "cancelled" };
      }
      return { code: 0, stdout: "ok", stderr: "", timedOut: false, truncated: false } as T;
    },
  });
  const kernel: KernelPort = { ...port(null), forPlugin: (id) => port(id) };
  return { kernel, calls, storage };
}

/** Starts plugin modules in-process; `freeze` stops the plugin side from answering (a hung worker). */
function inProcessContainers(modules: Record<string, PluginModule>) {
  const terminated: string[] = [];
  const ports = new Map<string, MessagePort>();
  const container = (): SandboxContainer => {
    let name = "";
    return {
      mode: "frame",
      workers: { ok: true, error: null },
      async load(code, init, port, plugin) {
        name = plugin;
        ports.set(plugin, port);
        startSandbox(modules[code]!, port, init);
      },
      terminate() {
        terminated.push(name);
        ports.get(name)?.close();
      },
    };
  };
  return {
    terminated,
    freeze: (plugin: string) => {
      (ports.get(plugin) as MessagePort).onmessage = null;
    },
    factory: { frame: async () => container(), worker: () => container() },
  };
}

async function boot(modules: Record<string, PluginModule>, watchdog?: WatchdogOptions, fetchCode: ((p: PluginInfo) => Promise<string>) | null = async (p) => p.id) {
  const { kernel, calls, storage } = fakeKernel();
  const containers = inProcessContainers(modules);
  let host!: SandboxHost;
  const shell = new Shell({
    hello: { secret: "s", platform: "macos", homeUri: "file:///Users/me/", uptimeMs: 0 },
    bootstrap: {
      registry: snapshot(),
      settings: { [`${ID}.greeting`]: "hi", "ops.protectedFolders": ["/secret"], "theming.colorTheme": "dark" },
      context: { "platform.os": "macos", "test.count": 2 },
    },
    kernel,
    engine: await whenEngine(),
    loaders: new Map(),
    createListing: () => {
      throw new Error("no listings");
    },
    loadSandboxHost: async (s) =>
      (host = new SandboxHost({
        registry: s.registry,
        settings: s.settings,
        context: s.context,
        commands: s.commands,
        views: s.views,
        workbench: s.workbench,
        kernel,
        env: s.env,
        ui: () => ({ notify: vi.fn() }) as never,
        remoteView: () => () => null,
        onCrash: (plugin, reason) => s.host.fail(plugin, reason),
        containers: containers.factory,
        windows: false,
        fetchCode: fetchCode ?? undefined,
        watchdog,
        openResourceTab: (plugin, options) => s.tabResources.open(plugin, options),
        invocationsSettled: (plugin) => s.invocations.settled(plugin),
      })),
  });
  shell.start();
  await shell.loadSandboxes();
  return { shell, host, calls, storage, containers };
}

const flush = () => new Promise((r) => setTimeout(r, 20));

function textOf(receiver: RemoteReceiver): string {
  const walk = (node: { type: number; data?: string; element?: string; children?: readonly unknown[] }): string =>
    node.type === 3 ? (node.data ?? "") : node.element === "atomo-dropped" ? "" : (node.children ?? []).map((c) => walk(c as never)).join("");
  return walk(receiver.root as never);
}

function findElement(receiver: RemoteReceiver, tag: string) {
  const stack: Array<{ element?: string; children?: readonly unknown[] }> = [receiver.root as never];
  while (stack.length) {
    const n = stack.pop()!;
    if (n.element === tag) return n as { element: string; properties: Record<string, unknown>; attributes: Record<string, string>; eventListeners: Record<string, (...a: unknown[]) => unknown> };
    stack.push(...((n.children ?? []) as never[]));
  }
  return undefined;
}

describe("sandboxed frontend halves", () => {
  it("activate in a sandbox, register commands through the bridge, and run them there", async () => {
    const handler = vi.fn(async (args: { n: number }, _invocation: unknown) => args.n * 2);
    const { shell, calls } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctx.commands.register(`${ID}.hello`, handler);
        },
      }),
    });
    await shell.host.activate(ID, "test");
    expect(shell.host.state(ID).state).toBe("active");
    expect(await shell.commands.execute(`${ID}.hello`, { n: 21 }, { source: "palette", resources: ["file:///a"] })).toBe(42);
    expect(handler.mock.calls[0]![1]).toMatchObject({ source: "palette", trustedGesture: true, caller: "user", resources: ["file:///a"] });
    // The user's gesture is reported to the broker as trusted chrome, around the handler.
    const broker = calls.filter((c) => c.method.startsWith("broker."));
    expect(broker).toEqual([
      { method: "broker.beginInvocation", params: { command: `${ID}.hello`, source: "palette", resources: ["file:///a"] }, asPlugin: null },
      { method: "broker.endInvocation", params: { invocationId: "fi1" }, asPlugin: null },
    ]);
    // A plugin's own execution is not a gesture: nothing is minted.
    await shell.commands.execute(`${ID}.hello`, { n: 1 }, { source: "plugin", callerPlugin: OTHER });
    expect(calls.filter((c) => c.method.startsWith("broker."))).toHaveLength(2);
  });

  it("binds the plugin's identity: other plugins' commands, views, settings and context are refused", async () => {
    const results: Record<string, unknown> = {};
    const attempt = async (name: string, f: () => unknown) => {
      try {
        results[name] = await f();
      } catch (e) {
        results[name] = (e as { code?: string }).code ?? String(e);
      }
    };
    const { shell, calls, storage } = await boot({
      [ID]: definePlugin({
        async activate(ctx) {
          await attempt("foreignCommand", () => ctx.commands.register(`${OTHER}.cmd`, () => {}));
          await attempt("foreignView", () => ctx.views.register(`${OTHER}.view`, () => null));
          await attempt("foreignSetting", () => ctx.settings.set(`${OTHER}.x`, 1));
          await attempt("foreignContext", () => ctx.context.set(`plugin.${OTHER}.x`, 1));
          await attempt("ownContext", () => ctx.context.set("mode", "on"));
          await attempt("storage", () => ctx.storage.set("k", "v"));
          await attempt("kernel", () => ctx.kernel.call("registry.snapshot"));
          await attempt("backend", () => ctx.commands.execute(`${ID}.backend`, {}));
        },
      }),
    });
    await shell.host.activate(ID, "test");
    expect(results).toMatchObject({
      foreignCommand: "forbidden",
      foreignView: "forbidden",
      foreignSetting: "forbidden",
      // A foreign key is not refused by the SDK: relative keys land in the plugin's own namespace.
      foreignContext: null,
      ownContext: null,
      storage: undefined,
      kernel: "forbidden",
      backend: { ran: `${ID}.backend`, as: ID },
    });
    // Every kernel call made for the sandbox went out bound to its identity.
    const relayed = calls.filter((c) => ["context.set", "storage.set", "commands.execute"].includes(c.method));
    expect(relayed.length).toBeGreaterThanOrEqual(3);
    expect(relayed.every((c) => c.asPlugin === ID)).toBe(true);
    expect(calls.find((c) => c.method === "context.set" && String(c.params.key).includes(OTHER))?.params.key).toBe(`plugin.${ID}.plugin.${OTHER}.x`);
    // Straight at the bridge: a foreign key is refused by the kernel, and a claimed `plugin` is ignored.
    const bridge = shell.sandboxes!.sandbox(ID)!.bridge!;
    await expect(bridge.handle("context.set", { key: `plugin.${OTHER}.x`, value: 1 })).rejects.toMatchObject({ code: "forbidden" });
    await bridge.handle("storage.set", { plugin: OTHER, key: "k2", value: 1 });
    expect([...storage.keys()].sort()).toEqual([`${ID}||k`, `${ID}||k2`]);
    expect(calls.every((c) => c.asPlugin === ID || c.asPlugin === null)).toBe(true);
  });

  it("refuses everything outside the allowlist, even prototype names", async () => {
    const { shell, host } = await boot({ [ID]: definePlugin({ activate() {} }) });
    await shell.host.activate(ID, "test");
    const bridge = host.sandbox(ID)!.bridge!;
    for (const op of ["kernel.call", "settings.getAll", "plugins.setEnabled", "fs.read", "vfs.delete", "broker.openResource", "__proto__", "constructor", "toString", "hasOwnProperty", 42]) {
      await expect(bridge.handle(op, {})).rejects.toMatchObject({ code: "forbidden" });
    }
    // File access is by URI through broker-checked kernel methods only: no paths, no raw file system.
    expect(SandboxBridge.OPS.some((op) => /^fs\.|path|file|broker\./i.test(op))).toBe(false);
  });

  it("relays files, programs and accounts bound to the plugin, with parameters rebuilt from known keys", async () => {
    const seen: Record<string, unknown> = {};
    const { shell, calls } = await boot({
      [ID]: definePlugin({
        async activate(ctx) {
          seen.text = await ctx.vfs.readText("file:///a/notes.md");
          seen.all = (await ctx.vfs.listAll("file:///a")).map((e) => e.name);
          await ctx.vfs.write("file:///a/bin", new Uint8Array([104, 105]), { expectVersion: "00000000000000aa" });
          seen.exec = await ctx.exec.run("git", ["status", "--porcelain"], { cwd: "file:///a" });
          const progress: number[] = [];
          const usage = await ctx.vfs.diskUsage("file:///a", { maxDepth: 2, onProgress: (p) => progress.push(p.bytes) });
          seen.usage = { bytes: usage.bytes, progress };
          seen.status = await ctx.auth.status("google");
        },
      }),
    });
    await shell.host.activate(ID, "test");
    expect(seen).toEqual({
      text: { text: "# hi", version: "00000000000000aa", size: 4 },
      all: ["a", "b"],
      exec: { code: 0, stdout: "ok", stderr: "", timedOut: false, truncated: false },
      usage: { bytes: 1000, progress: [1000] },
      status: { signedIn: true, account: "me@example.com" },
    });
    const relayed = calls.filter((c) => /^(vfs|exec|auth)\./.test(c.method) && c.method !== "vfs.providers");
    expect(relayed.map((c) => c.method)).toEqual(["vfs.read", "vfs.list", "vfs.list", "vfs.write", "exec.run", "vfs.diskUsage", "auth.status"]);
    expect(relayed.every((c) => c.asPlugin === ID)).toBe(true);
    expect(relayed.find((c) => c.method === "vfs.write")!.params).toEqual({ uri: "file:///a/bin", base64: "aGk=", expectVersion: "00000000000000aa" });
    expect(relayed.find((c) => c.method === "exec.run")!.params).toEqual({ program: "git", args: ["status", "--porcelain"], cwd: "file:///a" });
    // A claimed identity or unknown keys never reach the kernel.
    const bridge = shell.sandboxes!.sandbox(ID)!.bridge!;
    await bridge.handle("auth.status", { provider: "google", plugin: OTHER });
    await bridge.handle("vfs.stat", { uri: "file:///a", asPlugin: OTHER, plugin: OTHER });
    expect(calls.at(-2)).toEqual({ method: "auth.status", params: { provider: "google" }, asPlugin: ID });
    expect(calls.at(-1)).toEqual({ method: "vfs.stat", params: { uri: "file:///a" }, asPlugin: ID });
  });

  it("cancels a running program when its AbortSignal fires", async () => {
    let outcome: unknown;
    const { shell, calls } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          const abort = new AbortController();
          void ctx.exec.run("sleep", ["60"], { signal: abort.signal }).then(
            (r) => (outcome = r),
            (e: { code?: string }) => (outcome = e.code),
          );
          setTimeout(() => abort.abort(), 5);
        },
      }),
    });
    await shell.host.activate(ID, "test");
    await flush();
    await flush();
    expect(outcome).toBe("cancelled");
    expect(calls.find((c) => c.method === "events.unsubscribe")).toEqual({ method: "events.unsubscribe", params: { subscriptionId: 100 }, asPlugin: ID });
  });

  it("keeps the broker's invocation open until the handler settles", async () => {
    let release!: () => void;
    const gate = new Promise<void>((r) => (release = r));
    const { shell, calls } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctx.commands.register(`${ID}.hello`, async () => {
            await gate;
            return "done";
          });
        },
      }),
    });
    await shell.host.activate(ID, "test");
    const running = shell.commands.execute(`${ID}.hello`, {}, { source: "menu", resources: ["file:///a"] });
    await flush();
    expect(calls.some((c) => c.method === "broker.beginInvocation")).toBe(true);
    expect(calls.some((c) => c.method === "broker.endInvocation")).toBe(false);
    release();
    expect(await running).toBe("done");
    await flush();
    expect(calls.some((c) => c.method === "broker.endInvocation")).toBe(true);
  });

  it("opens a tab on a resource only during the plugin's own invocation, for a URI it received", async () => {
    const opened: unknown[] = [];
    const { shell, calls } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctx.commands.register(`${ID}.hello`, async (_args, inv) => {
            ctx.workbench.openTab({ view: `${ID}.tab`, resource: { uri: inv.resources[0]!, access: "read" } });
          });
        },
      }),
    });
    const spy = vi.spyOn(shell.tabResources, "open").mockImplementation((plugin, options) => {
      opened.push({ plugin, resource: options.resource, live: !!shell.invocations.find(plugin, options.resource.uri) });
      return "tab9";
    });
    await shell.host.activate(ID, "test");
    await shell.commands.execute(`${ID}.hello`, {}, { source: "menu", resources: ["file:///docs"] });
    await flush();
    expect(opened).toEqual([{ plugin: ID, resource: { uri: "file:///docs", access: "read" }, live: true }]);
    spy.mockRestore();
    // Outside an invocation the request is refused by the shell before the broker is asked.
    const bridge = shell.sandboxes!.sandbox(ID)!.bridge!;
    await expect(bridge.handle("workbench.openTab", { view: `${ID}.tab`, resource: { uri: "file:///docs", access: "read" } })).rejects.toMatchObject({ code: "forbidden" });
    await expect(bridge.handle("workbench.openTab", { view: `${ID}.tab`, resource: { uri: "file:///docs", access: "all" } })).rejects.toMatchObject({ code: "invalid_params" });
    expect(calls.some((c) => c.method === "broker.openResource")).toBe(false);
  });

  it("mirrors only the settings and context the plugin may read, and keeps them current", async () => {
    let seen: Record<string, unknown> = {};
    let ctxRef: Parameters<PluginModule["activate"]>[0] | null = null;
    const { shell } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctxRef = ctx;
          seen = { ...ctx.settings.all() };
        },
      }),
    });
    await shell.host.activate(ID, "test");
    expect(seen).toEqual({ [`${ID}.greeting`]: "hi", "theming.colorTheme": "dark" });
    expect(ctxRef!.context.get("config.ops.protectedFolders")).toBeUndefined();
    expect(ctxRef!.context.get("test.count")).toBe(2);
    shell.settings.apply(`${ID}.greeting`, "hello");
    shell.settings.apply("ops.protectedFolders", ["/elsewhere"]);
    shell.context.set("test.count", 5);
    await flush();
    expect(ctxRef!.settings.get(`${ID}.greeting`)).toBe("hello");
    expect(ctxRef!.settings.all()["ops.protectedFolders"]).toBeUndefined();
    expect(ctxRef!.context.get("test.count")).toBe(5);
    // when-clauses are evaluated by the host and pushed
    expect(ctxRef!.context.evaluate("test.count > 3")).toBe(false);
    await flush();
    expect(ctxRef!.context.evaluate("test.count > 3")).toBe(true);
  });

  it("renders a view through Remote DOM: allowlisted elements only, events round-trip", async () => {
    function Counter() {
      const ctx = usePluginContext();
      const count = useContextKey("test.count");
      const [greeting] = useSetting<string>(`${ID}.greeting`);
      const [n, setN] = useState(0);
      return (
        <Stack gap="s">
          <Text>
            {greeting} {ctx.plugin.id} sel={String(count)} count={n}
          </Text>
          <Button onPress={() => setN((v) => v + 1)}>+</Button>
          {createElement("div", { dangerouslySetInnerHTML: { __html: "<b>RAW</b>" } }, null)}
          {createElement("img", { src: "https://example.com/x" })}
        </Stack>
      );
    }
    const { shell, host } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctx.views.register(`${ID}.view`, Counter);
        },
      }),
    });
    await shell.host.activate(ID, "test");
    expect(shell.views.get(`${ID}.view`)).toBeTruthy();
    const sandbox = host.sandbox(ID)!;
    const root = await sandbox.mountView(`${ID}.view`, { some: "prop" });
    await flush();
    expect(textOf(root.receiver)).toBe(`hi ${ID} sel=2 count=0+`);
    const button = findElement(root.receiver, "atomo-button")!;
    expect(button).toBeTruthy();
    expect(findElement(root.receiver, "div")).toBeUndefined();
    expect(findElement(root.receiver, "img")).toBeUndefined();
    expect(findElement(root.receiver, "atomo-dropped")).toBeTruthy();
    expect(Object.keys(button.eventListeners)).toEqual(["press"]);
    await button.eventListeners.press!();
    await flush();
    expect(textOf(root.receiver)).toContain("count=1");
    shell.context.set("test.count", 9);
    await flush();
    expect(textOf(root.receiver)).toContain("sel=9");
    root.unmount();
    await flush();
    expect(sandbox.stubCount).toBe(0);
  });

  it("leaves unset boolean props unset, so disclosures stay uncontrolled and open by default", async () => {
    const { shell, host } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctx.views.register(`${ID}.view`, () => (
            <Stack>
              <Disclosure title="Open by default">
                <Text>inside</Text>
              </Disclosure>
              <Disclosure title="Closed" defaultExpanded={false}>
                <Text>hidden</Text>
              </Disclosure>
            </Stack>
          ));
        },
      }),
    });
    await shell.host.activate(ID, "test");
    const root = await host.sandbox(ID)!.mountView(`${ID}.view`, {});
    await flush();
    const disclosures: Array<{ properties: Record<string, unknown> }> = [];
    const walk = (n: { type?: unknown; element?: string; properties?: Record<string, unknown>; children?: unknown[] }) => {
      if (n.element === "atomo-disclosure") disclosures.push(n as { properties: Record<string, unknown> });
      for (const c of n.children ?? []) walk(c as typeof n);
    };
    walk(root.receiver.root as never);
    expect(disclosures.map((d) => [d.properties.isExpanded, d.properties.defaultExpanded])).toEqual([
      [undefined, undefined],
      [undefined, false],
    ]);
    root.unmount();
  });

  it("tells a view which slot it is mounted in, so tab views get their tab props", async () => {
    const { shell, host } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctx.views.register(`${ID}.view`, (props) => <Text>{tabViewProps(props)?.tabId ?? `not a tab (${props.slot || "no slot"})`}</Text>);
        },
      }),
    });
    await shell.host.activate(ID, "test");
    const sandbox = host.sandbox(ID)!;
    const tab = await sandbox.mountView(`${ID}.view`, { tabId: "t1", state: null, active: true }, "tab");
    const inspector = await sandbox.mountView(`${ID}.view`, { tabId: "t2" }, "inspector");
    await flush();
    expect(textOf(tab.receiver)).toBe("t1");
    expect(textOf(inspector.receiver)).toBe("not a tab (inspector)");
    tab.unmount();
    inspector.unmount();
  });

  it("renders editors, documents, charts and tables as validated data, with events round-tripping", async () => {
    const seen: Record<string, unknown> = {};
    const big = "x".repeat(200_000);
    function Workbench() {
      return (
        <Split defaultSize={300}>
          <Stack>
            <CodeEditor aria-label="Source" value={big} language="markdown" onChange={(v) => (seen.change = v.length)} onSave={(v) => (seen.save = v)} />
            <Markdown source={"# T\n<script>x</script>"} onLinkClick={(href) => (seen.link = href)} />
          </Stack>
          <Stack>
            <Treemap
              aria-label="Usage"
              root={{ id: "r", label: "root", value: 3, color: "url(https://evil)", children: [{ id: "a", label: "a", value: 2, color: "var(--color-folder)" }, { id: "bad", label: "no value" } as never] }}
              valueFormat="bytes"
              onSelect={(id) => (seen.select = id)}
            />
            <DataTable
              aria-label="Files"
              columns={[{ id: "name", title: "Name", sortable: true }]}
              rows={[{ id: "1", cells: { name: "a", __proto__: "x", evil: { html: "<b>" } } as never }]}
              selectionMode="multiple"
              selectedKeys={new Set(["1"])}
              onSelectionChange={(keys) => (seen.selection = keys)}
            />
            <Tree aria-label="Tree" items={[{ id: "n", label: "n", children: [{ id: "m", label: "m" }] }]} expandedKeys={["n"]} />
            <DiffView aria-label="Diff" diff={"@@ -1 +1 @@\n-a\n+b"} hunkActions={[{ id: "stage", label: "Stage" }]} onHunkAction={(e) => (seen.hunk = e)} />
          </Stack>
        </Split>
      );
    }
    const { shell, host } = await boot({
      [ID]: definePlugin({
        activate(ctx) {
          ctx.views.register(`${ID}.view`, Workbench);
        },
      }),
    });
    await shell.host.activate(ID, "test");
    const root = await host.sandbox(ID)!.mountView(`${ID}.view`, {});
    await flush();
    const editor = findElement(root.receiver, "atomo-code-editor")!;
    // Long documents pass whole (labels are still capped).
    expect((editor.properties.value as string).length).toBe(200_000);
    expect(Object.keys(editor.eventListeners).sort()).toEqual(["change", "save"]);
    await editor.eventListeners.change!("hello");
    await editor.eventListeners.save!("saved text");
    const treemap = findElement(root.receiver, "atomo-treemap")!;
    // Non-token colors and nodes missing required fields are dropped.
    expect(treemap.properties.root).toEqual({ id: "r", label: "root", value: 3, children: [{ id: "a", label: "a", value: 2, color: "var(--color-folder)" }] });
    await treemap.eventListeners.select!("a");
    const table = findElement(root.receiver, "atomo-data-table")!;
    expect(table.properties.rows).toEqual([{ id: "1", cells: { name: "a" } }]);
    expect(table.properties.selectedKeys).toEqual(["1"]);
    await table.eventListeners.selectionchange!(["1", "2"]);
    expect(findElement(root.receiver, "atomo-tree")!.properties.expandedKeys).toEqual(["n"]);
    const diff = findElement(root.receiver, "atomo-diff-view")!;
    await diff.eventListeners.hunkaction!({ action: "stage", file: "f", hunk: 0, patch: "p" });
    await findElement(root.receiver, "atomo-markdown")!.eventListeners.linkclick!("other.md");
    expect(findElement(root.receiver, "atomo-split")).toBeTruthy();
    await flush();
    expect(seen).toEqual({
      change: 5,
      save: "saved text",
      select: "a",
      selection: new Set(["1", "2"]),
      hunk: { action: "stage", file: "f", hunk: 0, patch: "p" },
      link: "other.md",
    });
    root.unmount();
  });

  it("kills an unresponsive sandbox and fails the plugin with an attributed error", async () => {
    const { shell, host, containers } = await boot(
      {
        [ID]: definePlugin({
          activate(ctx) {
            ctx.commands.register(`${ID}.hello`, () => "hi");
            ctx.views.register(`${ID}.view`, () => null);
          },
        }),
      },
      { heartbeatMs: 10, unresponsiveMs: 60 },
    );
    await shell.host.activate(ID, "test");
    await new Promise((r) => setTimeout(r, 100));
    expect(shell.host.state(ID).state).toBe("active"); // pongs keep it alive
    containers.freeze(ID);
    await vi.waitFor(() => expect(shell.host.state(ID).state).toBe("failed"), { timeout: 1000 });
    expect(shell.host.state(ID).error).toMatch(/stopped responding/);
    expect(containers.terminated).toContain(ID);
    expect(host.sandbox(ID)).toBeUndefined();
    expect(host.deathReason(ID)).toMatch(/stopped responding/);
    expect(shell.views.get(`${ID}.view`)).toBeUndefined(); // ledger rolled back
    expect(shell.commands.hasHandler(`${ID}.hello`)).toBe(false);
    // Retry starts a fresh sandbox.
    await shell.host.activate(ID, "retry");
    expect(shell.host.state(ID).state).toBe("active");
    expect(await shell.commands.execute(`${ID}.hello`, {}, { source: "palette" })).toBe("hi");
  });

  it("never activates sandboxed halves on startup", async () => {
    const activate = vi.fn();
    const { shell } = await boot({ [ID]: definePlugin({ activate }) });
    shell.registry.replace({ ...snapshot(), hash: "h2", plugins: [info(ID, { activationEvents: ["onStartup", "onStartupFinished"] }), info(OTHER)] });
    await shell.host.activateByEvent("onStartup");
    expect(activate).not.toHaveBeenCalled();
    await shell.host.activateByEvent("onStartupFinished");
    expect(activate).toHaveBeenCalledTimes(1);
  });
});

describe("dev hot reload", () => {
  const event = (shell: Shell, payload: Record<string, unknown>) =>
    (shell as unknown as { onKernelEvent(e: { topic: string; source: string; payload: unknown }): void }).onKernelEvent({ topic: "registry.changed", source: "kernel", payload });
  const until = async (cond: () => boolean) => {
    for (let i = 0; i < 100 && !cond(); i++) await flush();
    expect(cond()).toBe(true);
  };

  it("re-activates a running sandboxed half with its fresh bundle", async () => {
    let generation = 1;
    const modules: Record<string, PluginModule> = {
      v1: definePlugin({ activate: (ctx) => void ctx.commands.register(`${ID}.hello`, () => "v1") }),
      v2: definePlugin({ activate: (ctx) => void ctx.commands.register(`${ID}.hello`, () => "v2") }),
    };
    const fetched: string[] = [];
    const { shell, containers } = await boot(modules, undefined, async () => {
      fetched.push(`v${generation}`);
      return `v${generation}`;
    });
    await shell.host.activate(ID, "test");
    expect(await shell.commands.execute(`${ID}.hello`, {}, { source: "palette" })).toBe("v1");
    generation = 2; // the developer rebuilt frontend/index.js; the kernel reloaded the plugin
    event(shell, { hash: "h1", reloaded: ID });
    await until(() => fetched.length === 2 && shell.host.state(ID).state === "active");
    expect(containers.terminated).toContain(ID);
    expect(await shell.commands.execute(`${ID}.hello`, {}, { source: "palette" })).toBe("v2");
  });

  it("restarts the sandbox on plugin.reloaded (settings saved), once per dev reload", async () => {
    const activate = vi.fn((ctx: PluginContext) => void ctx.commands.register(`${ID}.hello`, () => "hi"));
    const { shell, containers } = await boot({ [ID]: definePlugin({ activate }) }, undefined, async () => ID);
    const reloaded = (payload: Record<string, unknown>) =>
      (shell as unknown as { onKernelEvent(e: { topic: string; source: string; payload: unknown }): void }).onKernelEvent({ topic: "plugin.reloaded", source: "kernel", payload });
    await shell.host.activate(ID, "test");
    reloaded({ id: ID, reason: "settings" });
    await until(() => activate.mock.calls.length === 2 && shell.host.state(ID).state === "active");
    expect(containers.terminated).toContain(ID);
    // A dev reload arrives as registry.changed {reloaded} and plugin.reloaded {reason: "dev"}: one restart.
    event(shell, { hash: "h1", reloaded: ID });
    reloaded({ id: ID, reason: "dev" });
    await until(() => activate.mock.calls.length >= 3 && shell.host.state(ID).state === "active");
    await flush();
    await flush();
    expect(activate).toHaveBeenCalledTimes(3);
  });

  it("starts dev-tier sandboxed halves after first paint; other tiers stay lazy", async () => {
    const dev = vi.fn();
    const community = vi.fn();
    const { shell } = await boot({ [ID]: definePlugin({ activate: dev }), [OTHER]: definePlugin({ activate: community }) });
    shell.registry.replace({ ...snapshot(), hash: "h2", plugins: [info(ID), info(OTHER, { tier: "community" })] });
    await shell.host.activateByEvent("onStartup");
    expect(dev).not.toHaveBeenCalled();
    await shell.host.activateByEvent("onStartupFinished");
    expect(dev).toHaveBeenCalledTimes(1);
    expect(community).not.toHaveBeenCalled();
  });

  it("leaves an inactive plugin inactive, and ignores in-realm plugins", async () => {
    const activate = vi.fn();
    const { shell } = await boot({ [ID]: definePlugin({ activate }) });
    event(shell, { hash: "h1", reloaded: ID });
    await flush();
    await flush();
    expect(activate).not.toHaveBeenCalled();
    expect(shell.host.state(ID).state).toBe("inactive");
    expect(await shell.host.reload("atomo.not-sandboxed")).toBe(false);
  });

  it("loads the manifest's frontend.module, cache-busted after a reload", async () => {
    const urls: string[] = [];
    const realFetch = globalThis.fetch;
    globalThis.fetch = (async (url: string) => {
      urls.push(String(url));
      return new Response(ID);
    }) as typeof fetch;
    try {
      const { shell } = await boot({ [ID]: definePlugin({ activate() {} }) }, undefined, null);
      shell.registry.replace({ ...snapshot(), hash: "h2", plugins: [info(ID, { frontendModule: "frontend/dist/main.js" }), info(OTHER)] });
      await shell.host.activate(ID, "test");
      expect(urls).toEqual(["atomo-plugin://dev-0test/frontend/dist/main.js"]);
      await shell.reloadPlugin(ID);
      expect(urls[1]).toBe("atomo-plugin://dev-0test/frontend/dist/main.js?v=1");
      shell.registry.replace({ ...snapshot(), hash: "h3", plugins: [info(ID, { frontendModule: "../atomo-plugin.json" }), info(OTHER)] });
      await shell.host.deactivate(ID);
      await expect(shell.host.activate(ID, "test")).rejects.toThrow(/must be a file under frontend/);
    } finally {
      globalThis.fetch = realFetch;
    }
  });
});
