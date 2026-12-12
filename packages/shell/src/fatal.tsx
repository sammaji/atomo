// Last-resort error handling for the shell: frontend errors are written to the
// app's log (stdout), and a crash anywhere in the tree shows a recovery screen
// instead of an empty window.

import { Component, type ErrorInfo, type ReactNode } from "react";
import { kernelPort } from "./kernel";
import { errorText } from "./core/kernelPort";

let ready = false;
const pending: string[] = [];

function describe(error: unknown): string {
  if (error instanceof Error) return `${error.name}: ${error.message}${error.stack ? `\n${error.stack}` : ""}`;
  return errorText(error);
}

function safeJson(v: unknown): string {
  try {
    return JSON.stringify(v);
  } catch {
    return String(v);
  }
}

function send(line: string) {
  void kernelPort.call("app.log", line).catch(() => {});
}

function forward(line: string) {
  if (ready) send(line);
  else pending.push(line);
}

const original = { warn: console.warn.bind(console), error: console.error.bind(console) };

/** Write a frontend error to the app's log; buffered until the kernel handshake is done. */
export function reportError(context: string, error: unknown): void {
  const line = `frontend ${context}: ${describe(error)}`;
  original.error(line);
  forward(line);
}

/** Call once the kernel handshake succeeded: flushes errors reported before it. */
export function kernelReady(): void {
  ready = true;
  for (const line of pending.splice(0)) send(line);
}

export function installGlobalErrorReporting(): void {
  // Plugin and shell warnings land in the app's log too, where they can be read
  // without the webview's developer tools.
  for (const level of ["warn", "error"] as const) {
    console[level] = (...args: unknown[]) => {
      original[level](...args);
      forward(`frontend ${level}: ${args.map((a) => (a instanceof Error ? describe(a) : typeof a === "string" ? a : safeJson(a))).join(" ")}`);
    };
  }
  window.addEventListener("error", (e) => reportError("error", e.error ?? e.message));
  window.addEventListener("unhandledrejection", (e) => reportError("unhandled rejection", e.reason));
}

/** Forget the saved window session (open tabs and their state) and reload. */
async function resetSession(): Promise<void> {
  try {
    await kernelPort.call("storage.set", { plugin: "atomo.workbench", key: "session", value: null });
  } finally {
    location.reload();
  }
}

export function FatalScreen({ error, onRetry }: { error: unknown; onRetry?: () => void }) {
  return (
    <div role="alert" className="flex h-full flex-col items-center justify-center gap-4 p-8 text-center">
      <div className="text-base font-semibold">Atomo could not show this window</div>
      <pre className="max-h-60 max-w-2xl overflow-auto whitespace-pre-wrap rounded-md bg-muted p-3 text-left text-xs text-muted-foreground">
        {errorText(error)}
      </pre>
      <div className="flex gap-2">
        {onRetry && (
          <button className="rounded-md border px-3 py-1.5 text-sm" onClick={onRetry}>
            Try Again
          </button>
        )}
        <button className="rounded-md border px-3 py-1.5 text-sm" onClick={() => void resetSession()}>
          Reset Open Tabs and Reload
        </button>
      </div>
    </div>
  );
}

interface BoundaryState {
  error: unknown;
}

/** Catches render errors in the whole shell tree. */
export class RootErrorBoundary extends Component<{ children: ReactNode }, BoundaryState> {
  state: BoundaryState = { error: null };

  static getDerivedStateFromError(error: unknown): BoundaryState {
    return { error };
  }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    reportError(`render${info.componentStack ? ` (${info.componentStack.trim().split("\n")[0]})` : ""}`, error);
  }

  render() {
    if (this.state.error !== null) return <FatalScreen error={this.state.error} onRetry={() => this.setState({ error: null })} />;
    return this.props.children;
  }
}
