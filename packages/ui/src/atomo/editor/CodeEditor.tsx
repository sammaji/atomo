// The public CodeEditor. CodeMirror is a sizeable dependency, so it lives in
// its own chunk that loads the first time an editor is shown.

import { lazy, Suspense } from "react";
import { cn } from "../../lib/utils";
import type { CodeEditorProps } from "./types";

const CodeMirrorEditor = lazy(() => import("./codemirror"));

export type { CodeEditorProps, CodeLanguage, EditorEdit, EditorSelection } from "./types";

export function CodeEditor(props: CodeEditorProps) {
  return (
    <Suspense
      fallback={
        <div className={cn("flex min-h-0 flex-1 items-center justify-center bg-background text-xs text-muted-foreground", props.className)} role="status" aria-label={props["aria-label"]}>
          Loading editor…
        </div>
      }
    >
      <CodeMirrorEditor {...props} />
    </Suspense>
  );
}
