// Pure helpers for the consent UI: wording, tones, and the queue that shows
// one host dialog at a time (prompts first: a plugin is waiting on them).

import type { Grant } from "../../../packages/shell/src/protocol/generated/Grant";
import type { PermissionLine } from "../../../packages/shell/src/protocol/generated/PermissionLine";
import type { PermissionSummary } from "../../../packages/shell/src/protocol/generated/PermissionSummary";
import type { PromptRequest } from "../../../packages/shell/src/protocol/generated/PromptRequest";
import type { Tier } from "../../../packages/shell/src/protocol/generated/Tier";

export type { Grant, PermissionLine, PermissionSummary, PromptRequest, Tier };

export type Tone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";

/** The tier badge: only core is part of the app. */
export function tierLabel(tier: Tier | null | undefined): { label: string; tone: Tone } {
  switch (tier) {
    case "core":
      return { label: "Built in", tone: "success" };
    case "verified":
      return { label: "Verified publisher", tone: "info" };
    case "community":
      return { label: "Community", tone: "warning" };
    case "dev":
      return { label: "Unverified (developer)", tone: "danger" };
    default:
      return { label: "Unknown", tone: "danger" };
  }
}

export function riskTone(risk: PermissionLine["risk"]): Tone {
  return risk === "high" ? "danger" : risk === "medium" ? "warning" : "neutral";
}

/** A resource as a person reads it: `file:///Users/me/a%20b` → `~/a b`. */
export function displayResource(uri: string, homeUri?: string): string {
  if (homeUri && (uri === homeUri.replace(/\/$/, "") || uri.startsWith(homeUri.endsWith("/") ? homeUri : `${homeUri}/`))) {
    return `~${safeDecode(uri.slice(homeUri.replace(/\/$/, "").length))}`;
  }
  if (uri.startsWith("file://")) return safeDecode(uri.slice("file://".length));
  return safeDecode(uri);
}

function safeDecode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

/** The dialog title of an in-context request. */
export function promptTitle(p: Pick<PromptRequest, "displayName" | "text">): string {
  const what = p.text ? p.text.charAt(0).toLowerCase() + p.text.slice(1) : "use a permission";
  return `${p.displayName} wants to ${what.replace(/^reads /, "read ").replace(/^changes /, "change ").replace(/^creates /, "create ").replace(/^connects /, "connect ").replace(/^uses /, "use ")}`;
}

/** The dialog title of an install or update consent. */
export function consentTitle(s: Pick<PermissionSummary, "displayName" | "version" | "added" | "addedDependencies">): string {
  return s.added.length || s.addedDependencies.length ? `${s.displayName} ${s.version} asks for more` : `Allow ${s.displayName}?`;
}

/** What a grant covers, in words. */
export function describeGrant(g: Grant, homeUri?: string): string {
  const scope = g.scope.kind === "any" ? "everything" : displayResource(g.scope.value, homeUri);
  const verb: Record<string, string> = {
    "fs.read": "Read",
    "fs.write": "Change",
    "fs.create": "Create in",
    net: "Connect to",
    exec: "Run",
    secrets: "Keep secrets",
  };
  const v = verb[g.right] ?? g.right;
  return g.scope.kind === "any" ? v : `${v} ${scope}`;
}

/** Why a grant exists and how long it lives. */
export function grantLifetime(g: Grant): string {
  switch (g.binding.kind) {
    case "persistent":
      return g.source === "manifest" ? "since install" : g.source === "prompt" ? "you chose “Always allow”" : "granted by you";
    case "timed":
      return "allowed once";
    case "invocation":
      return "while its command runs";
    case "job":
      return `until job ${g.binding.id} ends`;
    case "view":
      return "while its view shows your selection";
    case "resource":
      return "while the item is open in its tab";
  }
}

export type Item = { kind: "prompt"; prompt: PromptRequest } | { kind: "consent"; summary: PermissionSummary };

/** One dialog at a time: prompts (a call is waiting) before consents. */
export class DialogQueue {
  private items: Item[] = [];
  private current: Item | null = null;
  constructor(private readonly show: (item: Item) => void) {}

  private key(i: Item): string {
    return i.kind === "prompt" ? `p:${i.prompt.promptId}` : `c:${i.summary.plugin}`;
  }

  push(item: Item): void {
    const k = this.key(item);
    if ((this.current && this.key(this.current) === k) || this.items.some((i) => this.key(i) === k)) return;
    if (item.kind === "prompt") {
      const at = this.items.findIndex((i) => i.kind === "consent");
      this.items.splice(at < 0 ? this.items.length : at, 0, item);
    } else this.items.push(item);
    this.next();
  }

  /** Forget a prompt that was answered or timed out elsewhere. Returns true if it was showing. */
  drop(promptId: string): boolean {
    this.items = this.items.filter((i) => !(i.kind === "prompt" && i.prompt.promptId === promptId));
    return this.current?.kind === "prompt" && this.current.prompt.promptId === promptId;
  }

  /** The current dialog closed. */
  done(): void {
    this.current = null;
    this.next();
  }

  get showing(): Item | null {
    return this.current;
  }

  get pending(): number {
    return this.items.length;
  }

  private next(): void {
    if (this.current) return;
    const item = this.items.shift();
    if (!item) return;
    this.current = item;
    this.show(item);
  }
}
