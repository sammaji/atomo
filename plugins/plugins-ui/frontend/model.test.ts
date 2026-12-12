import { describe, expect, it } from "vitest";
import type { PluginInfo } from "@atomo/sdk";
import { activityOf, byApprovalThenName } from "./model";

describe("activityOf", () => {
  it("merges the plugin's operations and broker decisions, newest first", () => {
    const rows = activityOf(
      "acme.sync",
      [
        { id: 1, timeMs: 10, principal: "acme.sync", right: "fs.read", resource: "file:///a", decision: "allow" },
        { id: 2, timeMs: 30, principal: "acme.other", right: "fs.read", resource: "file:///b", decision: "deny" },
      ],
      [{ id: 7, timeMs: 20, principal: "acme.sync", source: "plugin", summary: "Move 3 items", kind: "move", jobId: "j1", state: "completed", items: 3, undoable: true }],
      10,
    );
    expect(rows.map((r) => r.key)).toEqual(["op:7", "a:1"]);
  });
});

describe("byApprovalThenName", () => {
  it("lists plugins waiting for approval first", () => {
    const p = (id: string, needsConsent?: boolean) => ({ id, displayName: id, needsConsent }) as unknown as PluginInfo;
    const sorted = [p("b"), p("z", true), p("a"), p("c", true)].sort(byApprovalThenName);
    expect(sorted.map((x) => x.id)).toEqual(["c", "z", "a", "b"]);
  });
});
