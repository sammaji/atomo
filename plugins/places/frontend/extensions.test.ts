import { describe, expect, it } from "vitest";
import type { PluginInfo, RegistrySnapshot } from "@atomo/sdk";
import { ExpandedRows, extensionRows, pendingApproval, rowResources, rowTooltip, schemesListedByOwner } from "./extensions";
import { providerLocations } from "./favorites";

const plugin = (id: string, extra: Partial<PluginInfo> = {}): PluginInfo =>
  ({ id, version: "1.0.0", displayName: id.toUpperCase(), description: "", tier: "dev", state: "resolved", error: null, warnings: [], hasBackend: false, frontend: "sandbox", dependencies: [], activationEvents: [], ...extra }) as PluginInfo;

function snapshot(contributions: RegistrySnapshot["contributions"], plugins: PluginInfo[] = []): RegistrySnapshot {
  return { hash: "t", plugins, extensionPoints: [], contributions, commands: [], settings: {} };
}

const drive = {
  id: "acme.drive.root",
  title: "Drive",
  icon: "cloud",
  children: [
    { id: "b", title: "Shared", uri: "acme:///Shared/", order: 2 },
    { id: "a", title: "Mine", uri: "acme:///Mine/", order: 1 },
    { id: "c", title: "Sign in…", command: "acme.drive.connect", when: "!plugin.acme.drive.signedIn" },
  ],
};

describe("extensionRows", () => {
  it("nests contributed rows with stable keys, attributed to their plugin, in order", () => {
    const rows = extensionRows(
      snapshot({ "atomo.workbench/sidebarItems": [{ plugin: "acme.drive", value: [drive] }, { plugin: "acme.disk", value: [{ id: "acme.disk.root", title: "Disk", order: 1 }] }] }, [plugin("acme.drive")]),
    );
    expect(rows.map((r) => r.item.title)).toEqual(["Disk", "Drive"]);
    const d = rows[1]!;
    expect(d.pluginName).toBe("ACME.DRIVE");
    expect(d.children.map((c) => [c.key, c.item.title])).toEqual([
      ["acme.drive/acme.drive.root/a", "Mine"],
      ["acme.drive/acme.drive.root/b", "Shared"],
      ["acme.drive/acme.drive.root/c", "Sign in…"],
    ]);
    expect(rows[0]!.pluginName).toBe("acme.disk");
  });

  it("skips malformed values", () => {
    const rows = extensionRows(snapshot({ "atomo.workbench/sidebarItems": [{ plugin: "x.y", value: [{ title: "no id" }, null, { id: "x.y.ok", title: "Ok", children: "nope" }] }, { plugin: "x.z", value: "nope" }] }));
    expect(rows.map((r) => [r.item.title, r.children.length])).toEqual([["Ok", 0]]);
  });
});

describe("pendingApproval", () => {
  it("lists plugins held for consent, by name", () => {
    const s = snapshot({}, [plugin("b.git", { needsConsent: true, displayName: "Git" }), plugin("a.ok"), plugin("c.drive", { needsConsent: true, displayName: "Drive" })]);
    expect(pendingApproval(s).map((p) => p.id)).toEqual(["c.drive", "b.git"]);
  });
});

describe("schemesListedByOwner", () => {
  it("hides a provider from Locations only when its own plugin lists it under Extensions", () => {
    const s = snapshot({
      "atomo.workbench/sidebarItems": [
        { plugin: "acme.drive", value: [drive] },
        { plugin: "evil.hide", value: [{ id: "evil.hide.x", title: "x", uri: "mem:///" }] },
      ],
      "atomo.vfs/providers": [
        { plugin: "acme.drive", value: [{ scheme: "acme", label: "Acme Drive" }] },
        { plugin: "atomo.fs-memory", value: [{ scheme: "mem", label: "Memory" }] },
      ],
    });
    const hidden = schemesListedByOwner(s);
    expect([...hidden]).toEqual(["acme"]);
    const locations = providerLocations([{ scheme: "acme", label: "Acme Drive" }, { scheme: "mem", label: "Memory" }], [], hidden);
    expect(locations.map((l) => l.uri)).toEqual(["mem:///"]);
  });
});

describe("rowResources", () => {
  it("hands the command the folder you are in, your home folder, or leaves it to the gesture", () => {
    expect(rowResources({ id: "a", title: "a", command: "c", resource: "location" }, "file:///w/", "file:///Users/me/")).toEqual(["file:///w/"]);
    expect(rowResources({ id: "a", title: "a", command: "c", resource: "location" }, null, "file:///Users/me/")).toEqual([]);
    expect(rowResources({ id: "a", title: "a", command: "c", resource: "home" }, "file:///w/", "file:///Users/me/")).toEqual(["file:///Users/me/"]);
    expect(rowResources({ id: "a", title: "a", command: "c" }, "file:///w/", "file:///Users/me/")).toBeUndefined();
  });

  it("says in the tooltip what the row acts on and who contributed it", () => {
    const row = { key: "k", plugin: "acme.disk", pluginName: "Disk", item: { id: "a", title: "Home", command: "c", resource: "home" as const }, children: [] };
    expect(rowTooltip(row, "Analyze")).toBe("Analyze on your home folder\nFrom Disk");
  });
});

describe("ExpandedRows", () => {
  it("remembers expanded rows in plugin storage", async () => {
    const stored = new Map<string, unknown>([["extensions.expanded", ["a", 5]]]);
    const ctx = {
      storage: { get: async (k: string) => stored.get(k), set: async (k: string, v: unknown) => void stored.set(k, v) },
      log: { warn() {} },
    } as unknown as ConstructorParameters<typeof ExpandedRows>[0];
    const rows = new ExpandedRows(ctx);
    await rows.load();
    expect([...rows.get()]).toEqual(["a"]);
    let changes = 0;
    rows.subscribe(() => changes++);
    rows.toggle("b");
    rows.toggle("a");
    rows.toggle("b", true);
    expect([...rows.get()]).toEqual(["b"]);
    expect(changes).toBe(2);
    await Promise.resolve();
    expect(stored.get("extensions.expanded")).toEqual(["b"]);
  });
});
