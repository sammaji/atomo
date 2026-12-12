// The CodeMirror 6 implementation behind `CodeEditor` (a lazily loaded chunk).
// The view is created once per mount; props reconfigure it through
// compartments, and `value` goes through `DocumentSync` so the owner's echoes
// never replace what the user is typing.

import { useEffect, useRef } from "react";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { HighlightStyle, bracketMatching, syntaxHighlighting } from "@codemirror/language";
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";
import { Annotation, Compartment, EditorState, type Extension } from "@codemirror/state";
import { EditorView, drawSelection, highlightActiveLine, highlightActiveLineGutter, keymap, lineNumbers } from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { cn } from "../../lib/utils";
import { DocumentSync, checkEdit, debounced } from "./sync";
import type { CodeEditorProps, CodeLanguage, EditorSelection } from "./types";

const theme = EditorView.theme({
  "&": { height: "100%", fontSize: "13px", color: "var(--foreground)", backgroundColor: "var(--background)" },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: 'ui-monospace, "SF Mono", Menlo, Consolas, monospace', lineHeight: "1.55" },
  ".cm-content": { caretColor: "var(--primary)", padding: "8px 0" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--primary)" },
  ".cm-gutters": { backgroundColor: "var(--background)", color: "var(--muted-foreground)", border: "none", borderRight: "1px solid var(--border)" },
  ".cm-activeLine": { backgroundColor: "color-mix(in srgb, var(--muted) 60%, transparent)" },
  ".cm-activeLineGutter": { backgroundColor: "transparent", color: "var(--foreground)" },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground, ::selection": {
    backgroundColor: "color-mix(in srgb, var(--primary) 25%, transparent)",
  },
  ".cm-panels": { backgroundColor: "var(--chrome)", color: "var(--foreground)", borderColor: "var(--border)" },
  ".cm-searchMatch": { backgroundColor: "color-mix(in srgb, var(--warning) 30%, transparent)" },
});

const highlight = HighlightStyle.define([
  { tag: tags.heading1, fontWeight: "700", fontSize: "1.25em" },
  { tag: tags.heading2, fontWeight: "700", fontSize: "1.12em" },
  { tag: [tags.heading3, tags.heading4, tags.heading5, tags.heading6], fontWeight: "600" },
  { tag: tags.strong, fontWeight: "700" },
  { tag: tags.emphasis, fontStyle: "italic" },
  { tag: tags.strikethrough, textDecoration: "line-through" },
  { tag: [tags.link, tags.url], color: "var(--primary)" },
  { tag: tags.monospace, color: "var(--code)" },
  { tag: [tags.quote, tags.comment], color: "var(--muted-foreground)" },
  { tag: [tags.processingInstruction, tags.meta], color: "var(--muted-foreground)" },
  { tag: [tags.keyword, tags.list], color: "var(--primary)" },
]);

/** Marks transactions that apply the owner's `value`: they are not reported back. */
const External = Annotation.define<boolean>();

function languageExtension(language: CodeLanguage | undefined): Extension {
  return language === "markdown" ? markdown() : [];
}

export default function CodeMirrorEditor({
  value,
  onChange,
  changeDelay = 0,
  onSave,
  onSelectionChange,
  edit,
  language,
  readOnly = false,
  lineNumbers: showNumbers = true,
  wrap = false,
  revision,
  className,
  ...rest
}: CodeEditorProps) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  const sync = useRef(new DocumentSync(revision));
  // Callbacks change every render; the view's listeners read the latest ones.
  const latest = useRef({ onChange, onSave, onSelectionChange });
  latest.current = { onChange, onSave, onSelectionChange };
  const compartments = useRef({ language: new Compartment(), readOnly: new Compartment(), numbers: new Compartment(), wrap: new Compartment() });
  const notifier = (delay: number) =>
    debounced((text: string) => {
      sync.current.report(text);
      latest.current.onChange?.(text);
    }, delay);
  const notify = useRef<ReturnType<typeof notifier> | null>(null);
  notify.current ??= notifier(changeDelay);
  // Same delay as text changes and started after them, so the owner always
  // gets the text a selection refers to first.
  const selectionNotifier = (delay: number) => debounced((s: EditorSelection) => latest.current.onSelectionChange?.(s), delay);
  const notifySelection = useRef<ReturnType<typeof selectionNotifier> | null>(null);
  notifySelection.current ??= selectionNotifier(changeDelay);
  const flush = () => {
    notify.current?.flush();
    notifySelection.current?.flush();
  };
  const lastEdit = useRef(edit?.id);

  useEffect(() => {
    const parent = host.current;
    if (!parent) return;
    const c = compartments.current;
    const save = (v: EditorView) => {
      flush();
      latest.current.onSave?.(v.state.doc.toString());
      return true;
    };
    const editor = new EditorView({
      parent,
      state: EditorState.create({
        doc: value,
        extensions: [
          history(),
          drawSelection(),
          highlightActiveLine(),
          highlightActiveLineGutter(),
          bracketMatching(),
          highlightSelectionMatches(),
          syntaxHighlighting(highlight),
          keymap.of([{ key: "Mod-s", run: save, preventDefault: true }, ...defaultKeymap, ...historyKeymap, ...searchKeymap, indentWithTab]),
          theme,
          c.language.of(languageExtension(language)),
          c.readOnly.of([EditorState.readOnly.of(readOnly), EditorView.editable.of(!readOnly)]),
          c.numbers.of(showNumbers ? lineNumbers() : []),
          c.wrap.of(wrap ? EditorView.lineWrapping : []),
          EditorView.contentAttributes.of({ "aria-label": rest["aria-label"], "aria-multiline": "true" }),
          EditorView.updateListener.of((u) => {
            if (u.docChanged && !u.transactions.some((t) => t.annotation(External) === true)) notify.current?.call(u.state.doc.toString());
            if ((u.selectionSet || u.docChanged) && latest.current.onSelectionChange) {
              const { anchor, head } = u.state.selection.main;
              notifySelection.current?.call({ anchor, head });
            }
            if (u.focusChanged && !u.view.hasFocus) flush();
          }),
        ],
      }),
    });
    view.current = editor;
    return () => {
      flush();
      editor.destroy();
      view.current = null;
    };
    // Created once; later prop changes reconfigure it below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const v = view.current;
    if (!v) return;
    const current = v.state.doc.toString();
    if (!sync.current.accept(value, current, revision)) return;
    // Keep the cursor where it was, clamped to the new length.
    const head = Math.min(v.state.selection.main.head, value.length);
    v.dispatch({ changes: { from: 0, to: current.length, insert: value }, selection: { anchor: head }, annotations: External.of(true) });
  }, [value, revision]);

  // After the `value` effect: an edit refers to the text the owner last saw.
  useEffect(() => {
    const v = view.current;
    if (!v || !edit || edit.id === lastEdit.current) return;
    lastEdit.current = edit.id;
    if (readOnly) return;
    const change = checkEdit(v.state.doc.toString(), edit);
    if (!change) return;
    v.dispatch({
      changes: { from: change.from, to: change.to, insert: change.insert },
      selection: { anchor: change.anchor, head: change.head },
      userEvent: "input",
      scrollIntoView: true,
    });
    // Report at once: the owner computes its next edit from the text it was told about.
    flush();
    v.focus();
    // Keyed by the edit's ID only: a re-sent edit object with the same ID is the same edit.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [edit?.id]);

  useEffect(() => {
    view.current?.dispatch({ effects: compartments.current.language.reconfigure(languageExtension(language)) });
  }, [language]);
  useEffect(() => {
    view.current?.dispatch({ effects: compartments.current.readOnly.reconfigure([EditorState.readOnly.of(readOnly), EditorView.editable.of(!readOnly)]) });
  }, [readOnly]);
  useEffect(() => {
    view.current?.dispatch({ effects: compartments.current.numbers.reconfigure(showNumbers ? lineNumbers() : []) });
  }, [showNumbers]);
  useEffect(() => {
    view.current?.dispatch({ effects: compartments.current.wrap.reconfigure(wrap ? EditorView.lineWrapping : []) });
  }, [wrap]);
  const delay = useRef(changeDelay);
  useEffect(() => {
    if (delay.current === changeDelay) return;
    delay.current = changeDelay;
    // A new delay applies to the next change; flush what is pending under the old one.
    flush();
    notify.current = notifier(changeDelay);
    notifySelection.current = selectionNotifier(changeDelay);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [changeDelay]);

  return <div ref={host} className={cn("min-h-0 min-w-0 flex-1 overflow-hidden", className)} data-language={language ?? "plain"} />;
}
