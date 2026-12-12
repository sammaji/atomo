// Every plugins/*/atomo-plugin.json run through the rules the kernel applies
// (crates/atomo-manifest `Manifest::validate` and the registry build): shape
// (deny_unknown_fields), IDs and prefixes, frontend handlers, setting
// namespaces, and that contributions target existing extension points and
// validate against their schemas. The app embeds frontend-only manifests at
// build time; an invalid one would only show up at runtime otherwise.

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import Ajv from "ajv";
import { describe, expect, it } from "vitest";
import { whenEngine } from "./test/fixtures";

const pluginsDir = fileURLToPath(new URL("../../../plugins", import.meta.url));

interface Manifest {
  id: string;
  frontend?: { runtime: string; module?: string };
  backend?: unknown;
  extensionPoints?: Record<string, { description: string; resolution: string; schema?: unknown; cardinality?: string; contract?: string }>;
  contributes?: Record<string, unknown>;
  [k: string]: unknown;
}

const dirs = readdirSync(pluginsDir).filter((d) => existsSync(join(pluginsDir, d, "atomo-plugin.json")));
const manifests = new Map<string, { dir: string; m: Manifest; native: boolean }>();
for (const dir of dirs) {
  const m = JSON.parse(readFileSync(join(pluginsDir, dir, "atomo-plugin.json"), "utf8")) as Manifest;
  manifests.set(m.id, { dir, m, native: existsSync(join(pluginsDir, dir, "Cargo.toml")) });
}
const ours = [...manifests.values()].filter((x) => !x.native);

const TOP = new Set([
  "$schema", "manifestVersion", "id", "version", "displayName", "description", "publisher", "license", "repository", "homepage", "icon",
  "categories", "keywords", "engines", "backend", "frontend", "dependencies", "optionalDependencies", "extensionPoints", "services",
  "activationEvents", "permissions", "contributes", "enabledApiProposals", "l10n",
]);
const COMMAND_KEYS = new Set(["id", "title", "category", "icon", "handler", "args", "enablement", "hidden"]);
const KERNEL_POINTS = new Set(["commands", "settings"]);
const isPluginId = (id: string) => id.split(".").length >= 2 && id.split(".").every((s) => /^[a-z0-9][a-z0-9-]*$/.test(s));
const hasPrefix = (key: string, prefix: string) => key === prefix || key.startsWith(`${prefix}.`);
const ownsName = (id: string, key: string) => hasPrefix(key, id) || (id.startsWith("atomo.") && hasPrefix(key, id.slice(6)));

const ajv = new Ajv({ strict: false, allErrors: true });

function pointSchema(point: string): unknown | undefined {
  const [owner, name] = point.split("/");
  return owner && name ? manifests.get(owner)?.m.extensionPoints?.[name]?.schema : undefined;
}

describe.each(ours.map((x) => [x.m.id, x] as const))("manifest %s", (_id, { dir, m }) => {
  it("has the required shape and no unknown fields", () => {
    for (const k of Object.keys(m)) expect(TOP.has(k), `unknown field ${k}`).toBe(true);
    expect(m.manifestVersion).toBe(1);
    expect(isPluginId(m.id)).toBe(true);
    expect(m.version).toMatch(/^\d+\.\d+\.\d+/);
    expect(String(m.displayName).trim()).not.toBe("");
    expect(typeof m.description).toBe("string");
    expect(m.engines).toEqual({ atomo: "^0.1.0" });
    if (m.frontend) {
      expect(["in-realm", "sandbox"]).toContain(m.frontend.runtime);
      expect(Object.keys(m.frontend).every((k) => k === "runtime" || k === "module")).toBe(true);
      // In-realm halves are bundled from plugins/<dir>/frontend/index.ts(x).
      expect(existsSync(join(pluginsDir, dir, "frontend/index.tsx")) || existsSync(join(pluginsDir, dir, "frontend/index.ts"))).toBe(true);
    }
    // Dirs without a Cargo.toml have no native backend; a WASM backend ships
    // its built component in the package.
    const backend = m.backend as { runtime: string; module: string } | undefined;
    if (backend) {
      expect(backend.runtime, "only WASM backends live in crate-less plugin dirs").toBe("wasm");
      expect(existsSync(join(pluginsDir, dir, backend.module)), `${backend.module} is built`).toBe(true);
    }
  });

  it("declares commands with prefixed IDs and frontend handlers it can run", () => {
    const commands = (m.contributes?.commands ?? []) as Array<Record<string, unknown>>;
    expect(Array.isArray(commands)).toBe(true);
    const seen = new Set<string>();
    for (const c of commands) {
      for (const k of Object.keys(c)) expect(COMMAND_KEYS.has(k), `${String(c.id)}: unknown field ${k}`).toBe(true);
      const id = String(c.id);
      expect(hasPrefix(id, m.id) && id !== m.id, `${id} must start with ${m.id}.`).toBe(true);
      expect(seen.has(id), `${id} declared twice`).toBe(false);
      seen.add(id);
      expect(typeof c.title).toBe("string");
      if (c.handler === "frontend") expect(m.frontend, `${id}: frontend handler without a frontend`).toBeDefined();
      // No backend half here: an omitted handler would default to... the frontend; be explicit.
      if (m.frontend) expect(c.handler, `${id}: declare handler "frontend"`).toBe("frontend");
      if (c.args !== undefined) expect(() => ajv.compile(c.args as object)).not.toThrow();
    }
  });

  it("namespaces its settings and gives them valid schemas with defaults", () => {
    const settings = (m.contributes?.settings ?? {}) as Record<string, Record<string, unknown>>;
    for (const [key, schema] of Object.entries(settings)) {
      expect(ownsName(m.id, key) && key !== m.id, `setting ${key}`).toBe(true);
      expect(() => ajv.compile(schema)).not.toThrow();
      expect("default" in schema, `${key} has no default`).toBe(true);
      expect(ajv.validate(schema, schema.default), `${key}: default does not match its schema`).toBe(true);
    }
  });

  it("defines extension points with valid names, policies and schemas", () => {
    for (const [name, def] of Object.entries(m.extensionPoints ?? {})) {
      expect(name).toMatch(/^[A-Za-z][A-Za-z0-9]*$/);
      expect(["all", "ranked", "exclusive", "chain", "federated"]).toContain(def.resolution);
      expect(def.description.length).toBeGreaterThan(0);
      for (const k of Object.keys(def)) expect(["description", "schema", "cardinality", "resolution", "contract"]).toContain(k);
      if (def.schema !== undefined) expect(() => ajv.compile(def.schema as object)).not.toThrow();
    }
  });

  it("contributes only to existing extension points, with valid values", () => {
    for (const [point, value] of Object.entries(m.contributes ?? {})) {
      if (KERNEL_POINTS.has(point)) continue;
      const [owner, name] = point.split("/");
      expect(owner && name && isPluginId(owner) && /^[A-Za-z][A-Za-z0-9]*$/.test(name), `bad point ${point}`).toBeTruthy();
      const def = manifests.get(owner!)?.m.extensionPoints?.[name!];
      expect(def, `${point} does not exist`).toBeDefined();
      const schema = pointSchema(point);
      if (schema) {
        const ok = ajv.validate(schema as object, value);
        expect(ok, `${point}: ${ajv.errorsText(ajv.errors)}`).toBe(true);
      }
    }
  });
});

describe("cross-plugin references", () => {
  const declared = new Set<string>();
  for (const { m } of manifests.values()) for (const c of (m.contributes?.commands ?? []) as Array<{ id: string }>) declared.add(c.id);
  // Commands other agents are building; bindings and menu items to them are skipped until they exist.
  const pending = /^atomo\.(ops|preview|os|types|thumbnails|inspector)\./;

  it("menus, toolbars and keymaps reference declared (or pending platform) commands", () => {
    const refs: string[] = [];
    for (const { m } of manifests.values()) {
      const c = m.contributes ?? {};
      for (const items of Object.values((c["atomo.workbench/menus"] ?? {}) as Record<string, Array<{ command?: string }>>)) refs.push(...items.flatMap((i) => (i.command ? [i.command] : [])));
      for (const t of (c["atomo.workbench/toolbarItems"] ?? []) as Array<{ command?: string }>) if (t.command) refs.push(t.command);
      for (const k of (c["atomo.workbench/keymaps"] ?? []) as Array<{ bindings: Array<{ command: string }> }>) refs.push(...k.bindings.map((b) => b.command));
      for (const b of (c["atomo.workbench/keybindings"] ?? []) as Array<{ command: string }>) refs.push(b.command);
    }
    const unknown = refs.filter((r) => !declared.has(r) && !pending.test(r));
    expect(unknown).toEqual([]);
  });

  it("every layout and component contribution belongs to a plugin with a frontend", () => {
    for (const { m } of ours) {
      const c = m.contributes ?? {};
      const components = [
        ...((c["atomo.workbench/layouts"] ?? []) as unknown[]),
        ...((c["atomo.workbench/locationViews"] ?? []) as unknown[]),
        ...((c["atomo.workbench/views"] ?? []) as unknown[]),
        ...[...((c["atomo.workbench/toolbarItems"] ?? []) as Array<{ component?: boolean }>), ...((c["atomo.workbench/statusBarItems"] ?? []) as Array<{ component?: boolean }>), ...((c["atomo.workbench/sidebarSections"] ?? []) as Array<{ component?: boolean }>)].filter((x) => x.component),
      ];
      if (components.length) expect(m.frontend, `${m.id} contributes components but has no frontend`).toBeDefined();
    }
  });

  it("the default keymap has no duplicate bindings for the same key and when-clause", () => {
    const km = manifests.get("atomo.keymap-default")!.m.contributes!["atomo.workbench/keymaps"] as Array<{ bindings: Array<Record<string, string>> }>;
    for (const platform of ["mac", "win", "linux"] as const) {
      const seen = new Map<string, string>();
      for (const b of km[0]!.bindings) {
        const key = b[platform] ?? b.key;
        if (!key) continue;
        const sig = `${key}|${b.when ?? ""}`;
        // Same key + when for two commands is only allowed as a deliberate fallback (Enter: open → rename).
        if (seen.has(sig) && !(key === "enter" || key === "f2")) throw new Error(`${platform}: ${sig} bound to ${seen.get(sig)} and ${b.command}`);
        seen.set(sig, b.command!);
      }
    }
  });
});

describe("menus, keybindings and enablement", () => {
  const declared = new Map<string, Record<string, unknown>>();
  for (const { m } of manifests.values()) for (const c of (m.contributes?.commands ?? []) as Array<Record<string, unknown>>) declared.set(String(c.id), c);
  type Item = { command?: string; submenu?: string; when?: string; args?: unknown };
  const menus: Array<{ plugin: string; menu: string; item: Item }> = [];
  for (const { m } of manifests.values()) {
    for (const [menu, items] of Object.entries((m.contributes?.["atomo.workbench/menus"] ?? {}) as Record<string, Item[]>)) {
      for (const item of items) menus.push({ plugin: m.id, menu, item });
    }
  }
  // Platform plugins that exist now: their menu items must resolve.
  const live = /^atomo\.(ops|os|transfers|workbench|places)\./;

  it("menu items of file operations resolve to declared commands", () => {
    const missing = menus.filter(({ item }) => item.command && live.test(item.command) && !declared.has(item.command)).map(({ plugin, item }) => `${plugin}: ${item.command}`);
    expect(missing).toEqual([]);
  });

  it("submenus have items", () => {
    const ids = new Set(menus.map((m) => m.menu));
    const empty = menus.filter(({ item }) => item.submenu && !ids.has(item.submenu)).map(({ plugin, item }) => `${plugin}: ${item.submenu}`);
    expect(empty).toEqual([]);
  });

  it("menu args satisfy the command's args schema", () => {
    for (const { plugin, item } of menus) {
      const schema = item.command ? declared.get(item.command)?.args : undefined;
      if (!schema || item.args === undefined) continue;
      expect(ajv.validate(schema as object, item.args), `${plugin}: ${item.command} ${ajv.errorsText(ajv.errors)}`).toBe(true);
    }
  });

  it("every when-clause and enablement compiles", async () => {
    const engine = await whenEngine();
    const clauses: Array<[string, string]> = [];
    for (const { plugin, item } of menus) if (item.when) clauses.push([plugin, item.when]);
    for (const [id, c] of declared) if (typeof c.enablement === "string") clauses.push([id, c.enablement]);
    for (const { m } of manifests.values()) {
      const c = m.contributes ?? {};
      for (const b of (c["atomo.workbench/keybindings"] ?? []) as Array<{ when?: string }>) if (b.when) clauses.push([m.id, b.when]);
      for (const k of (c["atomo.workbench/keymaps"] ?? []) as Array<{ bindings: Array<{ when?: string }> }>) for (const b of k.bindings) if (b.when) clauses.push([m.id, b.when]);
      for (const key of ["atomo.workbench/views", "atomo.workbench/statusBarItems", "atomo.workbench/toolbarItems"]) {
        for (const v of (c[key] ?? []) as Array<{ when?: string }>) if (v.when) clauses.push([m.id, v.when]);
      }
    }
    const bad: string[] = [];
    for (const [who, clause] of clauses) {
      try {
        engine.compile(clause);
      } catch (e) {
        bad.push(`${who}: ${clause} (${e instanceof Error ? e.message : String(e)})`);
      }
    }
    expect(bad).toEqual([]);
  });

  it("keybindings to atomo.ops commands with required args go through a wrapper that supplies them", () => {
    const refs: string[] = [];
    for (const { m } of manifests.values()) {
      const c = m.contributes ?? {};
      for (const b of (c["atomo.workbench/keybindings"] ?? []) as Array<{ command: string; args?: unknown }>) if (b.args === undefined) refs.push(b.command);
      for (const k of (c["atomo.workbench/keymaps"] ?? []) as Array<{ bindings: Array<{ command: string; args?: unknown }> }>) for (const b of k.bindings) if (b.args === undefined) refs.push(b.command);
    }
    const prompting = refs.filter((id) => id.startsWith("atomo.ops.") && ((declared.get(id)?.args as { required?: string[] } | undefined)?.required?.length ?? 0) > 0);
    expect(prompting).toEqual([]);
  });
});

// Example and sample plugins load at the dev tier from their folders; their
// contributions must validate the same way, and their menu and sidebar rows
// must point at commands they declare, with when-clauses that compile.
describe("example and sample manifests", () => {
  const repo = fileURLToPath(new URL("../../..", import.meta.url));
  const external = ["examples", "samples"].flatMap((root) =>
    readdirSync(join(repo, root))
      .filter((d) => existsSync(join(repo, root, d, "atomo-plugin.json")))
      .map((d) => JSON.parse(readFileSync(join(repo, root, d, "atomo-plugin.json"), "utf8")) as Manifest),
  );
  type Row = { command?: string; when?: string; children?: Row[] };
  const rows = (items: readonly Row[]): Row[] => items.flatMap((r) => [r, ...rows(r.children ?? [])]);

  it.each(external.map((m) => [m.id, m] as const))("%s contributes valid values to existing points", (_id, m) => {
    for (const [point, value] of Object.entries(m.contributes ?? {})) {
      if (KERNEL_POINTS.has(point)) continue;
      const schema = pointSchema(point);
      expect(schema ?? manifests.has(point.split("/")[0]!), `${point} does not exist`).toBeTruthy();
      if (schema) expect(ajv.validate(schema as object, value), `${point}: ${ajv.errorsText(ajv.errors)}`).toBe(true);
    }
  });

  it.each(external.map((m) => [m.id, m] as const))("%s: menu and sidebar rows run declared commands under compiling when-clauses", async (_id, m) => {
    const engine = await whenEngine();
    const c = m.contributes ?? {};
    const declared = new Set(((c.commands ?? []) as Array<{ id: string }>).map((x) => x.id));
    const items: Row[] = [...Object.values((c["atomo.workbench/menus"] ?? {}) as Record<string, Row[]>).flat(), ...rows((c["atomo.workbench/sidebarItems"] ?? []) as Row[])];
    for (const item of items) {
      if (item.command) expect(declared.has(item.command) || item.command.startsWith("atomo."), `${item.command} is not declared`).toBe(true);
      if (item.when) expect(() => engine.compile(item.when!)).not.toThrow();
    }
  });

  it("example.git offers Open in Git UI on the folder you are in and on a selected folder", () => {
    const git = external.find((m) => m.id === "example.git")!;
    const c = git.contributes as { commands: Array<{ id: string; title: string; access?: string[] }>; "atomo.workbench/menus": Record<string, Row[]> };
    const open = c.commands.find((x) => x.id === "example.git.open")!;
    expect(open.title).toBe("Open in Git UI");
    expect(open.access).toEqual(expect.arrayContaining(["location:read", "location:write", "selection:read", "selection:write"]));
    for (const menu of ["location/context", "resource/context"]) expect(c["atomo.workbench/menus"][menu]?.some((i) => i.command === open.id), menu).toBe(true);
  });
});
