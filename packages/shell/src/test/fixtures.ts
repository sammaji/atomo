// Test helpers: a registry snapshot builder and the real when engine (wasm, loaded from disk).

import { readFileSync } from "node:fs";
import { loadWhenEngine, type WhenEngine } from "@atomo/when";
import type { CommandInfo, PluginInfo, RegistrySnapshot } from "@atomo/sdk";
import { RegistryStore } from "../core/registry";
import { packagePath } from "./harness";

let engine: Promise<WhenEngine> | null = null;

export function whenEngine(): Promise<WhenEngine> {
  engine ??= loadWhenEngine(readFileSync(packagePath("../when/wasm/atomo_when.wasm")));
  return engine;
}

export function plugin(id: string, patch: Partial<PluginInfo> = {}): PluginInfo {
  return {
    id,
    version: "0.1.0",
    displayName: id,
    description: "",
    tier: "core",
    state: "resolved",
    error: null,
    warnings: [],
    hasBackend: false,
    frontend: "in-realm",
    dependencies: [],
    activationEvents: [],
    ...patch,
  };
}

export function command(id: string, patch: Partial<CommandInfo> = {}): CommandInfo {
  return { id, title: id, plugin: id.split(".").slice(0, 2).join("."), half: "frontend", hidden: false, ...patch };
}

let hash = 0;

export function snapshot(parts: Partial<RegistrySnapshot> = {}): RegistrySnapshot {
  return { hash: `h${++hash}`, plugins: [], extensionPoints: [], contributions: {}, commands: [], settings: {}, ...parts };
}

export function registry(parts: Partial<RegistrySnapshot> = {}): RegistryStore {
  return new RegistryStore(snapshot(parts));
}
