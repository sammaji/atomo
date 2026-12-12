// @vitest-environment happy-dom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ConsentView, PromptView } from "./dialogs";
import { GRANT_DELAY_MS } from "./guard";
import type { PermissionSummary, PromptRequest } from "./model";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const summary: PermissionSummary = {
  plugin: "example.git",
  displayName: "Git (example)",
  version: "0.1.0",
  tier: "dev",
  lines: [{ text: "Run git", kind: "required", right: "exec", risk: "high", reason: "Runs git in the repositories you open" }],
  needsNoPermissions: false,
  needsConsent: true,
  added: [],
  dependencies: [],
  addedDependencies: [],
};

const prompt: PromptRequest = {
  promptId: "p1",
  plugin: "acme.reader",
  displayName: "Reader",
  tier: "community",
  right: "fs.read",
  resources: ["file:///Users/me/notes"],
  text: "Reads notes",
  sensitive: false,
  createdMs: 0,
};

const button = (label: string) => [...document.querySelectorAll("button")].find((b) => b.textContent === label)!;

function press(el: HTMLElement, key: string) {
  el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
  // A focused button turns Enter into a click; mirror that.
  if (key === "Enter" && document.activeElement === el) el.click();
}

describe("permission dialogs", () => {
  let root: Root;
  let container: HTMLElement;
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
  });
  afterEach(() => {
    act(() => root.unmount());
    container.remove();
    vi.useRealTimers();
  });

  it("consent: focuses Later, keeps Allow inert at first, and Enter never grants", async () => {
    const decide = vi.fn(async () => {});
    await act(async () => root.render(<ConsentView close={() => {}} summary={summary} decide={decide} />));
    const allow = button("Allow");
    expect(document.activeElement).toBe(button("Later"));
    expect(document.activeElement).not.toBe(allow);
    expect(allow.disabled).toBe(true);

    await act(async () => allow.click());
    expect(decide).not.toHaveBeenCalled();
    await act(async () => press(document.activeElement as HTMLElement, "Enter"));
    expect(decide).toHaveBeenCalledWith("later");
    expect(decide).not.toHaveBeenCalledWith("allow");
  });

  it("consent: the guard starts over when the window comes back", async () => {
    const decide = vi.fn(async () => {});
    await act(async () => root.render(<ConsentView close={() => {}} summary={summary} decide={decide} />));
    await act(async () => void vi.advanceTimersByTime(GRANT_DELAY_MS));
    expect(button("Allow").disabled).toBe(false);

    await act(async () => void window.dispatchEvent(new Event("blur")));
    expect(button("Allow").disabled).toBe(true);
    await act(async () => void window.dispatchEvent(new Event("focus")));
    button("Allow").click();
    expect(decide).not.toHaveBeenCalled();
    await act(async () => void vi.advanceTimersByTime(GRANT_DELAY_MS));
    await act(async () => button("Allow").click());
    expect(decide).toHaveBeenCalledWith("allow");
  });

  it("prompt: focuses Deny; Allow once and Always allow are inert at first", async () => {
    const answer = vi.fn();
    await act(async () => root.render(<PromptView close={() => {}} prompt={prompt} homeUri="file:///Users/me/" answer={answer} />));
    expect(document.activeElement).toBe(button("Deny"));
    button("Allow once").click();
    button("Always allow").click();
    expect(answer).not.toHaveBeenCalled();
    await act(async () => void vi.advanceTimersByTime(GRANT_DELAY_MS));
    await act(async () => button("Allow once").click());
    expect(answer).toHaveBeenCalledWith("once");
  });
});
