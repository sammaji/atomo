// @vitest-environment happy-dom
import { afterEach, describe, expect, it, vi } from "vitest";
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { EditorView, runScopeHandlers } from "@codemirror/view";
import CodeMirrorEditor from "./codemirror";
import type { CodeEditorProps } from "./types";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let container: HTMLElement | null = null;

function mount(props: CodeEditorProps) {
  container = document.createElement("div");
  document.body.appendChild(container);
  root = createRoot(container);
  act(() => root!.render(<CodeMirrorEditor {...props} />));
  const view = EditorView.findFromDOM(container.querySelector(".cm-editor") as HTMLElement)!;
  return {
    view,
    rerender: (next: CodeEditorProps) => act(() => root!.render(<CodeMirrorEditor {...next} />)),
    type: (text: string) => act(() => view.dispatch(view.state.update({ changes: { from: view.state.doc.length, insert: text }, selection: { anchor: view.state.doc.length + text.length }, userEvent: "input.type" }))),
  };
}

afterEach(() => {
  act(() => root?.unmount());
  container?.remove();
  root = null;
});

describe("CodeEditor", () => {
  it("reports edits after the delay and ignores their echo while the user keeps typing", () => {
    vi.useFakeTimers();
    const onChange = vi.fn();
    const props = { value: "# T", onChange, changeDelay: 100, language: "markdown" as const, "aria-label": "Source" };
    const e = mount(props);
    expect(container!.querySelector('[aria-label="Source"]')).toBeTruthy();
    e.type("i");
    act(() => vi.advanceTimersByTime(100));
    expect(onChange).toHaveBeenLastCalledWith("# Ti");
    e.type("tle");
    // The owner's echo of the first change arrives late: it must not undo "tle".
    e.rerender({ ...props, value: "# Ti" });
    expect(e.view.state.doc.toString()).toBe("# Title");
    expect(e.view.state.selection.main.head).toBe(7);
    act(() => vi.advanceTimersByTime(100));
    expect(onChange).toHaveBeenLastCalledWith("# Title");
    // A different value (loaded from disk) replaces the text, and is not reported back.
    e.rerender({ ...props, value: "fresh" });
    expect(e.view.state.doc.toString()).toBe("fresh");
    act(() => vi.advanceTimersByTime(200));
    expect(onChange).toHaveBeenCalledTimes(2);
    vi.useRealTimers();
  });

  it("saves with the current text, flushing a pending change first", () => {
    const onChange = vi.fn();
    const onSave = vi.fn();
    const e = mount({ value: "a", onChange, onSave, changeDelay: 5000, "aria-label": "Source" });
    e.type("b");
    const mac = /Mac/.test(navigator.platform);
    const saveKey = new KeyboardEvent("keydown", { key: "s", metaKey: mac, ctrlKey: !mac, bubbles: true, cancelable: true });
    act(() => void runScopeHandlers(e.view, saveKey, "editor"));
    expect(onChange).toHaveBeenCalledWith("ab");
    expect(onSave).toHaveBeenCalledWith("ab");
  });

  it("follows readOnly", () => {
    const props = { value: "x", readOnly: true, "aria-label": "Source" };
    const e = mount(props);
    expect(e.view.state.readOnly).toBe(true);
    e.rerender({ ...props, readOnly: false });
    expect(e.view.state.readOnly).toBe(false);
  });

  it("applies an edit once per ID, keeps it undoable, and reports text before selection", () => {
    const events: string[] = [];
    const props: CodeEditorProps = {
      value: "say hi",
      onChange: (t) => events.push(`text:${t}`),
      onSelectionChange: (s) => events.push(`sel:${s.anchor}-${s.head}`),
      "aria-label": "Source",
    };
    const e = mount(props);
    e.rerender({ ...props, edit: { id: 1, from: 4, to: 6, insert: "**hi**", expect: "hi", anchor: 6, head: 8 } });
    expect(e.view.state.doc.toString()).toBe("say **hi**");
    expect(e.view.state.selection.main).toMatchObject({ anchor: 6, head: 8 });
    // Focusing the editor may report intermediate selections; the text comes first, the final selection last.
    expect(events[0]).toBe("text:say **hi**");
    expect(events.at(-1)).toBe("sel:6-8");
    // The same edit again (any re-render) does nothing; a stale one is dropped.
    e.rerender({ ...props, edit: { id: 1, from: 4, to: 6, insert: "**hi**" } });
    e.rerender({ ...props, edit: { id: 2, from: 0, to: 3, insert: "", expect: "yell" } });
    expect(e.view.state.doc.toString()).toBe("say **hi**");
    act(() => void runScopeHandlers(e.view, new KeyboardEvent("keydown", { key: "z", metaKey: /Mac/.test(navigator.platform), ctrlKey: !/Mac/.test(navigator.platform), bubbles: true, cancelable: true }), "editor"));
    expect(e.view.state.doc.toString()).toBe("say hi");
  });

  it("does not replay the edit it was mounted with, and ignores edits while read-only", () => {
    const props: CodeEditorProps = { value: "a", edit: { id: 7, from: 0, to: 1, insert: "b" }, "aria-label": "Source" };
    const e = mount(props);
    expect(e.view.state.doc.toString()).toBe("a");
    e.rerender({ ...props, readOnly: true, edit: { id: 8, from: 0, to: 1, insert: "b" } });
    expect(e.view.state.doc.toString()).toBe("a");
  });
});
