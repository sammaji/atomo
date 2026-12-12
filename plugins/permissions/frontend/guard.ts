// Grant buttons ignore activation for a moment after the dialog appears and
// after the window comes back to the front. Otherwise a click or a key press
// aimed at something else (a plugin can time a dialog to land under the
// pointer or the user's typing) would grant permissions the user never saw.

import { useCallback, useEffect, useRef, useState } from "react";

export const GRANT_DELAY_MS = 600;

type Clock = () => number;

const defaultClock: Clock = () => (typeof performance !== "undefined" ? performance.now() : Date.now());

/** When grant buttons may be activated again. Pure; the hook below drives it. */
export class ActivationGuard {
  private armedAt: number;
  private suspended = false;

  constructor(
    private readonly now: Clock = defaultClock,
    private readonly delay = GRANT_DELAY_MS,
  ) {
    this.armedAt = now() + delay;
  }

  /** The window lost focus or was hidden: nothing is granted until it is back. */
  suspend(): void {
    this.suspended = true;
  }

  /** Shown again (window focused, dialog re-shown): wait the full delay once more. */
  rearm(): void {
    this.suspended = false;
    this.armedAt = this.now() + this.delay;
  }

  get armed(): boolean {
    return !this.suspended && this.now() >= this.armedAt;
  }

  /** Milliseconds until `armed` turns true; Infinity while suspended. */
  remaining(): number {
    return this.suspended ? Number.POSITIVE_INFINITY : Math.max(0, this.armedAt - this.now());
  }
}

/**
 * `armed` for rendering (grant buttons stay disabled until then) and
 * `guarded(fn)`, which drops an activation that arrives before the guard is
 * armed: the check happens at the moment of the click, not at the last render.
 */
export function useActivationGuard(delay = GRANT_DELAY_MS): { armed: boolean; guarded<A extends unknown[]>(fn: (...args: A) => void): (...args: A) => void } {
  const guard = useRef<ActivationGuard | null>(null);
  guard.current ??= new ActivationGuard(defaultClock, delay);
  const [armed, setArmed] = useState(false);

  useEffect(() => {
    const g = guard.current!;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const schedule = () => {
      if (timer) clearTimeout(timer);
      timer = null;
      setArmed(g.armed);
      const wait = g.remaining();
      if (Number.isFinite(wait) && wait > 0) timer = setTimeout(schedule, wait);
    };
    const suspend = () => {
      g.suspend();
      schedule();
    };
    const resume = () => {
      g.rearm();
      schedule();
    };
    const visibility = () => (document.visibilityState === "hidden" ? suspend() : resume());
    g.rearm();
    schedule();
    window.addEventListener("blur", suspend);
    window.addEventListener("focus", resume);
    document.addEventListener("visibilitychange", visibility);
    return () => {
      if (timer) clearTimeout(timer);
      window.removeEventListener("blur", suspend);
      window.removeEventListener("focus", resume);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, []);

  const guarded = useCallback(
    <A extends unknown[]>(fn: (...args: A) => void) =>
      (...args: A) => {
        if (guard.current?.armed) fn(...args);
      },
    [],
  );
  return { armed, guarded };
}
