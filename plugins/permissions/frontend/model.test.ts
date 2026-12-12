import { describe, expect, it } from "vitest";
import { DialogQueue, consentTitle, describeGrant, displayResource, grantLifetime, promptTitle, tierLabel, type Grant, type Item, type PermissionSummary, type PromptRequest } from "./model";

const prompt = (id: string): PromptRequest => ({
  promptId: id,
  plugin: "acme.sync",
  displayName: "Sync",
  tier: "dev",
  right: "fs.read",
  resources: ["file:///home/me/Docs"],
  text: "Reads files in ~/Docs",
  sensitive: false,
  createdMs: 0,
});

const consent = (plugin: string, extra: Partial<PermissionSummary> = {}): PermissionSummary => ({
  plugin,
  displayName: plugin,
  version: "1.0.0",
  tier: "dev",
  lines: [],
  needsNoPermissions: true,
  needsConsent: true,
  added: [],
  dependencies: [],
  addedDependencies: [],
  ...extra,
});

describe("wording", () => {
  it("phrases prompts and consents", () => {
    expect(promptTitle(prompt("p1"))).toBe("Sync wants to read files in ~/Docs");
    expect(consentTitle(consent("acme.a"))).toBe("Allow acme.a?");
    expect(consentTitle(consent("acme.a", { addedDependencies: ["acme.b"] }))).toBe("acme.a 1.0.0 asks for more");
    expect(tierLabel("dev").tone).toBe("danger");
    expect(tierLabel("core").label).toBe("Built in");
  });

  it("shows resources relative to home", () => {
    expect(displayResource("file:///home/me/My%20Docs/a.txt", "file:///home/me/")).toBe("~/My Docs/a.txt");
    expect(displayResource("file:///home/meow", "file:///home/me")).toBe("/home/meow");
    expect(displayResource("sftp://host/x%20y")).toBe("sftp://host/x y");
  });

  it("describes grants", () => {
    const g: Grant = {
      id: "s1",
      principal: "acme.sync",
      right: "fs.read",
      scope: { kind: "tree", value: "file:///home/me/Docs" },
      kind: "standing",
      source: "manifest",
      binding: { kind: "persistent" },
      overridesDenylist: false,
      createdMs: 0,
    };
    expect(describeGrant(g, "file:///home/me")).toBe("Read ~/Docs");
    expect(grantLifetime(g)).toBe("since install");
    expect(grantLifetime({ ...g, binding: { kind: "job", id: "j3" } })).toBe("until job j3 ends");
    expect(describeGrant({ ...g, right: "secrets", scope: { kind: "any" } })).toBe("Keep secrets");
  });
});

describe("DialogQueue", () => {
  it("shows one at a time, prompts first, without duplicates", () => {
    const shown: Item[] = [];
    const q = new DialogQueue((i) => shown.push(i));
    q.push({ kind: "consent", summary: consent("acme.a") });
    q.push({ kind: "consent", summary: consent("acme.b") });
    q.push({ kind: "prompt", prompt: prompt("p1") });
    q.push({ kind: "prompt", prompt: prompt("p1") });
    expect(shown).toHaveLength(1);
    q.done();
    expect(shown[1]).toEqual({ kind: "prompt", prompt: prompt("p1") });
    // Resolved elsewhere (timeout) while showing.
    expect(q.drop("p1")).toBe(true);
    q.done();
    expect(shown.map((i) => (i.kind === "consent" ? i.summary.plugin : i.prompt.promptId))).toEqual(["acme.a", "p1", "acme.b"]);
    expect(q.pending).toBe(0);
  });
});
