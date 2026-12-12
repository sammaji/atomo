// Context keys and when-clauses.
//
// One store merges the kernel's context (`context.get` + `context.changed`),
// settings as `config.<key>`, and the shell's own keys (`pane.*`,
// `selection.*`, `focus.part`, …). Clauses are compiled once by the wasm
// engine (the same Rust engine the kernel uses); a watcher re-evaluates only
// when one of `program.keys` changes.

import type { ContextValue, Disposable } from "@atomo/sdk";
import type { WhenContext, WhenProgram } from "@atomo/when";

/** The subset of `@atomo/when`'s engine the shell uses (tests may stub it). */
export interface WhenEngineLike {
  compile(source: string): WhenProgram;
  patchContext(ctx: WhenContext): void;
  eval(program: WhenProgram): boolean;
  evalMany(programs: readonly WhenProgram[]): boolean[];
}

export interface CompiledWhen {
  source: string;
  /** null: empty clause (always true) or invalid clause (always false). */
  program: WhenProgram | null;
  keys: readonly string[];
  error: string | null;
}

const ALWAYS: CompiledWhen = { source: "", program: null, keys: [], error: null };

type Listener = (changed: readonly string[]) => void;

export class ContextKeyService {
  private values = new Map<string, ContextValue>();
  /** Changes not yet pushed into the engine (pushed lazily before evaluation). */
  private pending: Record<string, ContextValue> = {};
  private hasPending = false;
  private byKey = new Map<string, Set<Listener>>();
  private anyKey = new Set<Listener>();
  private compiled = new Map<string, CompiledWhen>();
  private warned = new Set<string>();

  constructor(private readonly engine: WhenEngineLike | null) {}

  get(key: string): ContextValue {
    return this.values.get(key);
  }

  snapshot(): Record<string, ContextValue> {
    return Object.fromEntries(this.values);
  }

  set(key: string, value: unknown): void {
    this.patch({ [key]: value });
  }

  /** Merge many keys; listeners fire once with every key that actually changed. */
  patch(record: Readonly<Record<string, unknown>>): void {
    const changed: string[] = [];
    for (const [key, raw] of Object.entries(record)) {
      const value = normalize(raw);
      const prev = this.values.get(key);
      if (sameValue(prev, value)) continue;
      if (value === undefined) this.values.delete(key);
      else this.values.set(key, value);
      this.pending[key] = value ?? null;
      this.hasPending = true;
      changed.push(key);
    }
    if (changed.length === 0) return;
    const notified = new Set<Listener>();
    for (const key of changed) {
      for (const l of this.byKey.get(key) ?? []) notified.add(l);
    }
    for (const l of this.anyKey) notified.add(l);
    for (const l of notified) {
      try {
        l(changed);
      } catch (e) {
        console.error("[atomo] context listener failed", e);
      }
    }
  }

  onDidChange(keys: readonly string[] | null, listener: Listener): Disposable {
    if (!keys) {
      this.anyKey.add(listener);
      return { dispose: () => void this.anyKey.delete(listener) };
    }
    for (const k of keys) {
      let set = this.byKey.get(k);
      if (!set) this.byKey.set(k, (set = new Set()));
      set.add(listener);
    }
    return {
      dispose: () => {
        for (const k of keys) {
          const set = this.byKey.get(k);
          set?.delete(listener);
          if (set?.size === 0) this.byKey.delete(k);
        }
      },
    };
  }

  /** Compile once (cached by source). Invalid clauses compile to "false". */
  compile(source: string | undefined | null): CompiledWhen {
    const src = source?.trim() ?? "";
    if (!src) return ALWAYS;
    let c = this.compiled.get(src);
    if (c) return c;
    if (!this.engine) {
      c = { source: src, program: null, keys: [], error: null };
    } else {
      try {
        const program = this.engine.compile(src);
        c = { source: src, program, keys: program.keys, error: null };
      } catch (e) {
        c = { source: src, program: null, keys: [], error: String(e instanceof Error ? e.message : e) };
        if (!this.warned.has(src)) {
          this.warned.add(src);
          console.warn(`[atomo] invalid when-clause "${src}": ${c.error}`);
        }
      }
    }
    this.compiled.set(src, c);
    return c;
  }

  private flush() {
    if (!this.hasPending || !this.engine) return;
    this.engine.patchContext(this.pending);
    this.pending = {};
    this.hasPending = false;
  }

  evaluate(clause: string | CompiledWhen | undefined | null): boolean {
    const c = typeof clause === "object" && clause !== null ? clause : this.compile(clause);
    if (c.error) return false;
    if (!c.program || !this.engine) return true; // empty clause, or no engine (degraded: show everything)
    this.flush();
    return this.engine.eval(c.program);
  }

  /** A whole menu's clauses in one call into the engine. */
  evaluateMany(clauses: readonly CompiledWhen[]): boolean[] {
    this.flush();
    const programs: WhenProgram[] = [];
    const slots: number[] = [];
    const out = clauses.map((c, i) => {
      if (c.error) return false;
      if (!c.program || !this.engine) return true;
      programs.push(c.program);
      slots.push(i);
      return true;
    });
    if (programs.length && this.engine) {
      const results = this.engine.evalMany(programs);
      slots.forEach((slot, j) => (out[slot] = results[j] ?? false));
    }
    return out;
  }

  /**
   * Re-evaluate `clause` only when one of its keys changes; the listener fires
   * when the result flips. The current value is returned by `value()`.
   */
  watch(clause: string | undefined, listener: (value: boolean) => void): Disposable & { value(): boolean } {
    const c = this.compile(clause);
    let current = this.evaluate(c);
    const sub = c.keys.length
      ? this.onDidChange(c.keys, () => {
          const next = this.evaluate(c);
          if (next !== current) {
            current = next;
            listener(next);
          }
        })
      : { dispose() {} };
    return { dispose: () => sub.dispose(), value: () => current };
  }
}

function normalize(raw: unknown): ContextValue {
  if (raw === null || raw === undefined) return undefined;
  if (typeof raw === "boolean" || typeof raw === "number" || typeof raw === "string") return raw;
  if (Array.isArray(raw)) return raw.filter((v) => v !== null && v !== undefined && typeof v !== "object").map(String);
  return undefined; // objects are not context values
}

function sameValue(a: ContextValue, b: ContextValue): boolean {
  if (Object.is(a, b)) return true;
  if (Array.isArray(a) && Array.isArray(b)) return a.length === b.length && a.every((v, i) => v === b[i]);
  return false;
}

/** Flatten settings into `config.<key>` context keys (primitives and string arrays only). */
export function configKeys(settings: Readonly<Record<string, unknown>>): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(settings)) out[`config.${k}`] = v;
  return out;
}
