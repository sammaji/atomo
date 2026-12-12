// @atomo/when: the shell's handle on the when-clause engine.
// The Rust `atomo-when` crate compiled to wasm32 (crates/atomo-when-wasm), driven
// over its raw C ABI. Semantics are documented in crates/atomo-when/src/lib.rs;
// crates/atomo-when/tests/cases.json is the parity table both sides run.

/** A context value. `null`/`undefined` mean the key is undefined. */
export type ContextValue = boolean | number | string | readonly string[] | null | undefined;

export type WhenContext = Readonly<Record<string, ContextValue>>;

export class WhenSyntaxError extends Error {
  override readonly name = "WhenSyntaxError";
  constructor(
    message: string,
    /** The clause that failed to compile. */
    readonly source: string,
    /** UTF-16 offset into `source` (use for `source.slice`). */
    readonly position: number,
    /** Byte offset into the UTF-8 source, as reported by the engine. */
    readonly bytePosition: number,
  ) {
    super(`${message} at ${position}: ${source}`);
  }
}

/** A compiled clause. Owned by the engine that compiled it. */
export interface WhenProgram {
  readonly source: string;
  /** Every context key the clause reads; re-evaluate only when one changes. */
  readonly keys: readonly string[];
}

interface Exports {
  memory: WebAssembly.Memory;
  alloc(len: number): number;
  dealloc(ptr: number, len: number): void;
  compile(ptr: number, len: number): number;
  drop_program(h: number): number;
  program_keys(h: number): number;
  keys_ptr(): number;
  set_context(ptr: number, len: number): number;
  patch_context(ptr: number, len: number): number;
  eval(h: number): number;
  eval_many(handles: number, n: number, out: number): number;
  last_error_ptr(): number;
  last_error_len(): number;
  last_error_position(): number;
}

class Program implements WhenProgram {
  constructor(
    readonly source: string,
    readonly keys: readonly string[],
    /** -1 once disposed. */
    public handle: number,
    readonly engine: WhenEngine,
  ) {}
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export class WhenEngine {
  readonly #x: Exports;
  readonly #cache = new Map<string, Program>();

  /** Use {@link loadWhenEngine}. */
  constructor(instance: WebAssembly.Instance) {
    this.#x = instance.exports as unknown as Exports;
  }

  /** Compiles (or returns the cached program for) `source`. Throws {@link WhenSyntaxError}. */
  compile(source: string): WhenProgram {
    const cached = this.#cache.get(source);
    if (cached) return cached;
    const handle = this.#withBytes(encoder.encode(source), (p, n) => this.#x.compile(p, n));
    if (handle < 0) {
      const bytePosition = this.#x.last_error_position();
      throw new WhenSyntaxError(
        this.#lastError(),
        source,
        utf16Offset(source, bytePosition),
        bytePosition,
      );
    }
    const len = this.#x.program_keys(handle);
    const keysStr = len > 0 ? this.#readString(this.#x.keys_ptr(), len) : "";
    const program = new Program(source, keysStr ? keysStr.split("\n") : [], handle, this);
    this.#cache.set(source, program);
    return program;
  }

  /** Replaces the whole context. */
  setContext(ctx: WhenContext): void {
    this.#sendContext(ctx, false);
  }

  /** Merges `ctx` into the context; `null`/`undefined` values delete keys. */
  patchContext(ctx: WhenContext): void {
    this.#sendContext(ctx, true);
  }

  eval(program: WhenProgram): boolean {
    const r = this.#x.eval(this.#handle(program));
    if (r < 0) throw new Error("atomo-when: invalid program handle");
    return r === 1;
  }

  /** Evaluates a whole menu's clauses in one call into the engine. */
  evalMany(programs: readonly WhenProgram[]): boolean[] {
    const n = programs.length;
    if (n === 0) return [];
    const x = this.#x;
    const handles = x.alloc(n * 4);
    const out = x.alloc(n);
    try {
      const view = new Uint32Array(x.memory.buffer, handles, n);
      programs.forEach((p, i) => (view[i] = this.#handle(p)));
      if (x.eval_many(handles, n, out) < 0) throw new Error("atomo-when: invalid program handle");
      return Array.from(new Uint8Array(x.memory.buffer, out, n), (b) => b === 1);
    } finally {
      x.dealloc(handles, n * 4);
      x.dealloc(out, n);
    }
  }

  /** Frees one program; it is also evicted from the cache. */
  release(program: WhenProgram): void {
    const p = program as Program;
    if (p.engine !== this || p.handle < 0) return;
    this.#x.drop_program(p.handle);
    p.handle = -1;
    if (this.#cache.get(p.source) === p) this.#cache.delete(p.source);
  }

  /** Frees every compiled program. The engine stays usable. */
  dispose(): void {
    for (const p of this.#cache.values()) {
      this.#x.drop_program(p.handle);
      p.handle = -1;
    }
    this.#cache.clear();
  }

  #handle(program: WhenProgram): number {
    const p = program as Program;
    if (!(p instanceof Program) || p.engine !== this || p.handle < 0) {
      throw new Error("atomo-when: program belongs to another engine or was released");
    }
    return p.handle;
  }

  #sendContext(ctx: WhenContext, patch: boolean): void {
    // JSON.stringify drops `undefined`; a patch must see it as a deletion.
    const json = JSON.stringify(ctx, (_k, v: unknown) => (v === undefined ? null : v));
    const r = this.#withBytes(encoder.encode(json), (p, n) =>
      patch ? this.#x.patch_context(p, n) : this.#x.set_context(p, n),
    );
    if (r < 0) throw new Error(`atomo-when: ${this.#lastError()}`);
  }

  #withBytes(bytes: Uint8Array, f: (ptr: number, len: number) => number): number {
    const x = this.#x;
    const ptr = x.alloc(bytes.length);
    try {
      new Uint8Array(x.memory.buffer, ptr, bytes.length).set(bytes);
      return f(ptr, bytes.length);
    } finally {
      x.dealloc(ptr, bytes.length);
    }
  }

  #lastError(): string {
    return this.#readString(this.#x.last_error_ptr(), this.#x.last_error_len());
  }

  #readString(ptr: number, len: number): string {
    // Memory may have grown during the call: always take a fresh view.
    return decoder.decode(new Uint8Array(this.#x.memory.buffer, ptr, len));
  }
}

/** UTF-8 byte offset → UTF-16 offset. */
function utf16Offset(source: string, bytePos: number): number {
  if (bytePos < 0) return -1;
  let bytes = 0;
  let i = 0;
  for (const ch of source) {
    if (bytes >= bytePos) break;
    const cp = ch.codePointAt(0)!;
    bytes += cp < 0x80 ? 1 : cp < 0x800 ? 2 : cp < 0x10000 ? 3 : 4;
    i += ch.length;
  }
  return i;
}

/**
 * Instantiates the engine. In a browser pass a `URL` (e.g.
 * `new URL("@atomo/when/wasm/atomo_when.wasm", import.meta.url)` or a Vite `?url`
 * import) or a `Response`; in Node pass the file's bytes. The module has no imports.
 */
export async function loadWhenEngine(
  wasm: BufferSource | URL | Response | WebAssembly.Module,
): Promise<WhenEngine> {
  let instance: WebAssembly.Instance;
  if (wasm instanceof WebAssembly.Module) {
    instance = await WebAssembly.instantiate(wasm, {});
  } else if (isResponseLike(wasm) || wasm instanceof URL) {
    const res = isResponseLike(wasm) ? wasm : await fetch(wasm);
    instance = await instantiateResponse(res);
  } else {
    instance = (await WebAssembly.instantiate(wasm, {})).instance;
  }
  return new WhenEngine(instance);
}

function isResponseLike(x: unknown): x is Response {
  return typeof Response !== "undefined" && x instanceof Response;
}

async function instantiateResponse(res: Response): Promise<WebAssembly.Instance> {
  if (!res.ok) throw new Error(`atomo-when: failed to fetch wasm (${res.status})`);
  if (typeof WebAssembly.instantiateStreaming === "function") {
    try {
      // Needs `Content-Type: application/wasm`; fall back to bytes otherwise.
      return (await WebAssembly.instantiateStreaming(res.clone(), {})).instance;
    } catch {
      /* fall through */
    }
  }
  return (await WebAssembly.instantiate(await res.arrayBuffer(), {})).instance;
}
