// One scan at a time per tab: start, progress, cancel, result.

import type { DiskUsageResult, PluginContext } from "@atomo/sdk";
import { useCallback, useEffect, useRef, useState } from "react";

export type ScanStatus =
  | { phase: "idle" }
  | { phase: "scanning"; startedAt: number; scanned: number; bytes: number }
  | { phase: "done" }
  | { phase: "cancelled" }
  | { phase: "failed"; message: string };

export interface Scan {
  status: ScanStatus;
  /** The latest completed result (kept while a rescan runs or after it is cancelled). */
  result: DiskUsageResult | null;
  start(): void;
  cancel(): void;
  /** Replace the result (after moving something to the Trash). */
  replace(result: DiskUsageResult): void;
}

export interface ScanOptions {
  maxDepth: number;
  minFraction: number;
}

function errorMessage(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

export function useScan(ctx: PluginContext, uri: string | null, options: ScanOptions): Scan {
  const [status, setStatus] = useState<ScanStatus>({ phase: "idle" });
  const [result, setResult] = useState<DiskUsageResult | null>(null);
  const running = useRef<AbortController | null>(null);
  const { maxDepth, minFraction } = options;

  const start = useCallback(() => {
    if (!uri) return;
    running.current?.abort();
    const controller = new AbortController();
    running.current = controller;
    const startedAt = Date.now();
    setStatus({ phase: "scanning", startedAt, scanned: 0, bytes: 0 });
    ctx.vfs
      .diskUsage(uri, {
        maxDepth,
        minFraction,
        signal: controller.signal,
        onProgress: ({ scanned, bytes }) => {
          if (running.current === controller) setStatus({ phase: "scanning", startedAt, scanned, bytes });
        },
      })
      .then(
        (r) => {
          if (running.current !== controller) return;
          running.current = null;
          setResult(r);
          setStatus({ phase: "done" });
        },
        (e: unknown) => {
          if (running.current !== controller) return;
          running.current = null;
          const cancelled = controller.signal.aborted || (e as { code?: unknown } | null)?.code === "cancelled";
          setStatus(cancelled ? { phase: "cancelled" } : { phase: "failed", message: errorMessage(e) });
        },
      );
  }, [ctx, uri, maxDepth, minFraction]);

  const cancel = useCallback(() => {
    const controller = running.current;
    if (!controller) return;
    running.current = null;
    controller.abort();
    setStatus({ phase: "cancelled" });
  }, []);

  useEffect(() => () => running.current?.abort(), []);

  return { status, result, start, cancel, replace: setResult };
}

/** Re-render every `ms` while `on` (the elapsed time of a running scan). */
export function useTicker(on: boolean, ms = 500): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!on) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), ms);
    return () => clearInterval(timer);
  }, [on, ms]);
  return now;
}
