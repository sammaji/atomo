// Keybindings: parsing, the effective table, and a dispatcher
// that respects focus.
//
// The table is the active base keymap (`atomo.workbench/keymaps`, exclusive,
// setting `workbench.keymap`, following `extends`), then every
// `atomo.workbench/keybindings` contribution, then the user's
// `workbench.keybindings` setting; later entries win. Bindings whose command
// isn't declared are skipped silently.
//
// Focus rules: plain keys never fire while typing in an input or inside a
// menu/dialog; modified keys fire unless they are standard text-editing
// combos. A binding whose when-clause mentions `focus.part` takes
// responsibility for focus itself and is always considered.

import type { KeybindingContribution, KeymapContribution } from "@atomo/sdk";
import type { CompiledWhen, ContextKeyService } from "./context";
import type { RegistryStore } from "./registry";

export type Platform = "macos" | "windows" | "linux";

export interface KeyStroke {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  meta: boolean;
  key: string;
}

export function platformOf(os: string): Platform {
  const o = os.toLowerCase();
  if (o.startsWith("mac") || o === "darwin" || o === "ios") return "macos";
  if (o.startsWith("win")) return "windows";
  return "linux";
}

const KEY_ALIASES: Record<string, string> = {
  arrowup: "up",
  arrowdown: "down",
  arrowleft: "left",
  arrowright: "right",
  " ": "space",
  spacebar: "space",
  esc: "escape",
  return: "enter",
  del: "delete",
  pgup: "pageup",
  pgdn: "pagedown",
  plus: "=",
  period: ".",
  comma: ",",
  backslash: "\\",
  slash: "/",
  bracketleft: "[",
  bracketright: "]",
  ins: "insert",
};

const CODE_KEYS: Record<string, string> = {
  Period: ".",
  Comma: ",",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Slash: "/",
  Semicolon: ";",
  Quote: "'",
  Backquote: "`",
  Minus: "-",
  Equal: "=",
  Space: "space",
};

function normalizeKeyName(k: string): string {
  const lower = k.toLowerCase();
  return KEY_ALIASES[lower] ?? lower;
}

/** `cmd+shift+.` → stroke. `mod`/`ctrlcmd` are ⌘ on macOS and Ctrl elsewhere. */
export function parseStroke(text: string, platform: Platform): KeyStroke | null {
  const parts = text.trim().toLowerCase().split("+");
  // "cmd++" → the key is "+"
  if (parts.length > 1 && parts[parts.length - 1] === "" && parts[parts.length - 2] === "") parts.splice(-2, 2, "=");
  const stroke: KeyStroke = { ctrl: false, alt: false, shift: false, meta: false, key: "" };
  for (let i = 0; i < parts.length; i++) {
    const p = parts[i]!.trim();
    const last = i === parts.length - 1;
    if (!last) {
      if (p === "ctrl" || p === "control") stroke.ctrl = true;
      else if (p === "shift") stroke.shift = true;
      else if (p === "alt" || p === "option" || p === "opt") stroke.alt = true;
      else if (p === "cmd" || p === "meta" || p === "win" || p === "super") stroke.meta = true;
      else if (p === "mod" || p === "ctrlcmd") {
        if (platform === "macos") stroke.meta = true;
        else stroke.ctrl = true;
      } else return null;
    } else {
      if (!p) return null;
      stroke.key = normalizeKeyName(p);
    }
  }
  return stroke.key ? stroke : null;
}

export function parseSequence(text: string, platform: Platform): KeyStroke[] | null {
  const strokes = text.trim().split(/\s+/).map((s) => parseStroke(s, platform));
  return strokes.length > 0 && strokes.every((s): s is KeyStroke => s !== null) ? strokes : null;
}

export function strokeId(s: KeyStroke): string {
  return `${s.ctrl ? "ctrl+" : ""}${s.alt ? "alt+" : ""}${s.shift ? "shift+" : ""}${s.meta ? "meta+" : ""}${s.key}`;
}

export interface KeyEventLike {
  key: string;
  code?: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

/** Physical-key based for letters, digits and punctuation (layout- and shift-independent). */
export function eventToStroke(e: KeyEventLike): KeyStroke | null {
  if (["Shift", "Control", "Alt", "Meta", "CapsLock", "Fn", "Dead", "Process", "Unidentified"].includes(e.key)) return null;
  let key: string | undefined;
  const code = e.code ?? "";
  if (/^Key[A-Z]$/.test(code)) key = code.slice(3).toLowerCase();
  else if (/^Digit[0-9]$/.test(code)) key = code.slice(5);
  else key = CODE_KEYS[code];
  key ??= normalizeKeyName(e.key);
  return { ctrl: e.ctrlKey, alt: e.altKey, shift: e.shiftKey, meta: e.metaKey, key };
}

const MAC_GLYPHS: Record<string, string> = {
  up: "↑",
  down: "↓",
  left: "←",
  right: "→",
  enter: "↩",
  escape: "⎋",
  backspace: "⌫",
  delete: "⌦",
  tab: "⇥",
  space: "Space",
  pageup: "⇞",
  pagedown: "⇟",
  home: "↖",
  end: "↘",
};

const OTHER_NAMES: Record<string, string> = {
  up: "Up",
  down: "Down",
  left: "Left",
  right: "Right",
  enter: "Enter",
  escape: "Esc",
  backspace: "Backspace",
  delete: "Delete",
  tab: "Tab",
  space: "Space",
  pageup: "PageUp",
  pagedown: "PageDown",
  home: "Home",
  end: "End",
};

export function formatStroke(s: KeyStroke, platform: Platform): string {
  if (platform === "macos") {
    const key = MAC_GLYPHS[s.key] ?? s.key.toUpperCase();
    return `${s.ctrl ? "⌃" : ""}${s.alt ? "⌥" : ""}${s.shift ? "⇧" : ""}${s.meta ? "⌘" : ""}${key}`;
  }
  const key = OTHER_NAMES[s.key] ?? s.key.toUpperCase();
  return [s.ctrl && "Ctrl", s.alt && "Alt", s.shift && "Shift", s.meta && (platform === "windows" ? "Win" : "Super"), key].filter(Boolean).join("+");
}

export function formatSequence(seq: readonly KeyStroke[], platform: Platform): string {
  return seq.map((s) => formatStroke(s, platform)).join(" ");
}

export interface ResolvedBinding {
  command: string;
  strokes: KeyStroke[];
  when: CompiledWhen;
  args?: unknown;
  /** The when-clause reads `focus.part`: it decides about focus itself. */
  focusAware: boolean;
  source: string;
}

/** The key text for this platform, or null when the binding has none. */
export function platformKey(b: KeybindingContribution, platform: Platform): string | null {
  const specific = platform === "macos" ? b.mac : platform === "windows" ? b.win : b.linux;
  return specific ?? b.key ?? null;
}

const TEXT_EDITING = new Set(["a", "c", "v", "x", "z", "y", "left", "right", "up", "down", "backspace", "delete", "home", "end"]);

/** Combos an input needs for itself (select all, clipboard, undo, word/line navigation). */
export function isTextEditingStroke(s: KeyStroke): boolean {
  if (!s.ctrl && !s.meta && !s.alt) return true; // plain typing, Enter, arrows, F-keys…
  if ((s.ctrl || s.meta) && TEXT_EDITING.has(s.key)) return true;
  if (s.alt && !s.ctrl && !s.meta && ["left", "right", "backspace", "delete"].includes(s.key)) return true;
  return false;
}

export interface DispatchTarget {
  editable: boolean;
  /** Inside a menu, dialog or listbox overlay that handles its own keys. */
  inOverlay: boolean;
}

export function describeTarget(target: EventTarget | null): DispatchTarget {
  const el = target as HTMLElement | null;
  if (!el || typeof el.closest !== "function") return { editable: false, inOverlay: false };
  const tag = el.tagName;
  const type = (el as HTMLInputElement).type;
  const editable =
    el.isContentEditable ||
    tag === "TEXTAREA" ||
    tag === "SELECT" ||
    (tag === "INPUT" && !["checkbox", "radio", "button", "submit", "range", "color", "file"].includes(type));
  const inOverlay = !!el.closest('[role="menu"], [role="dialog"], [role="alertdialog"], [role="listbox"], [data-overlay]');
  return { editable, inOverlay };
}

const CHORD_TIMEOUT_MS = 1500;

export class KeybindingService {
  private bindings: ResolvedBinding[] = [];
  private byFirst = new Map<string, ResolvedBinding[]>();
  private labels = new Map<string, string>();
  private pending: { candidates: ResolvedBinding[]; at: number } | null = null;

  constructor(
    private readonly platform: Platform,
    private readonly context: ContextKeyService,
    private readonly run: (command: string, args: unknown) => void,
  ) {}

  rebuild(registry: RegistryStore, settings: { get<T>(key: string): T | undefined }): void {
    const out: ResolvedBinding[] = [];
    const add = (b: KeybindingContribution, source: string) => {
      if (!b || typeof b.command !== "string") return;
      if (!registry.command(b.command)) return; // skipped silently
      const key = platformKey(b, this.platform);
      if (!key) return;
      const strokes = parseSequence(key, this.platform);
      if (!strokes) {
        console.warn(`[atomo] ${source}: cannot parse key "${key}" for ${b.command}`);
        return;
      }
      const when = this.context.compile(b.when);
      out.push({ command: b.command, strokes, when, args: b.args, focusAware: when.keys.includes("focus.part"), source });
    };

    const keymaps = registry.items<KeymapContribution>("atomo.workbench/keymaps");
    const wanted = settings.get<string>("workbench.keymap");
    const active = keymaps.find((k) => k.value.id === wanted) ?? keymaps[0];
    const chain: Array<{ plugin: string; value: KeymapContribution }> = [];
    for (let k = active, guard = 0; k && guard < 8; guard++) {
      chain.unshift(k);
      const parent = k.value.extends;
      k = parent ? keymaps.find((x) => x.value.id === parent) : undefined;
    }
    for (const k of chain) for (const b of k.value.bindings ?? []) add(b, k.plugin);
    for (const c of registry.items<KeybindingContribution>("atomo.workbench/keybindings")) add(c.value, c.plugin);
    const user = settings.get<Array<KeybindingContribution & { command: string }>>("workbench.keybindings") ?? [];
    for (const b of Array.isArray(user) ? user : []) {
      if (typeof b?.command === "string" && b.command.startsWith("-")) {
        const id = b.command.slice(1);
        const key = platformKey(b, this.platform);
        const strokes = key ? parseSequence(key, this.platform) : null;
        const sid = strokes?.map(strokeId).join(" ");
        for (let i = out.length - 1; i >= 0; i--) {
          if (out[i]!.command === id && (!sid || out[i]!.strokes.map(strokeId).join(" ") === sid)) out.splice(i, 1);
        }
      } else add(b, "user");
    }

    this.bindings = out;
    this.byFirst = new Map();
    this.labels = new Map();
    for (const b of out) {
      const first = strokeId(b.strokes[0]!);
      let list = this.byFirst.get(first);
      if (!list) this.byFirst.set(first, (list = []));
      list.push(b);
    }
    // Label: the last (winning) binding per command.
    for (const b of out) this.labels.set(b.command, formatSequence(b.strokes, this.platform));
  }

  all(): readonly ResolvedBinding[] {
    return this.bindings;
  }

  label(command: string): string | null {
    return this.labels.get(command) ?? null;
  }

  private allowed(b: ResolvedBinding, stroke: KeyStroke, target: DispatchTarget): boolean {
    if (b.focusAware) return true;
    if (target.inOverlay) return false;
    if (target.editable && isTextEditingStroke(stroke)) return false;
    return true;
  }

  /** Handle a keydown; returns true when a binding consumed it. */
  dispatch(e: KeyEventLike & { defaultPrevented?: boolean; isComposing?: boolean; target?: EventTarget | null }, now = Date.now()): boolean {
    if (e.defaultPrevented || e.isComposing) return false;
    const stroke = eventToStroke(e);
    if (!stroke) return false;
    const target = describeTarget(e.target ?? null);
    const id = strokeId(stroke);

    let candidates: ResolvedBinding[];
    let depth: number;
    if (this.pending && now - this.pending.at < CHORD_TIMEOUT_MS) {
      depth = 1;
      candidates = this.pending.candidates.filter((b) => b.strokes[1] && strokeId(b.strokes[1]) === id);
      this.pending = null;
      if (candidates.length === 0) return true; // swallow the failed chord's second key
    } else {
      this.pending = null;
      depth = 0;
      candidates = this.byFirst.get(id) ?? [];
    }
    if (candidates.length === 0) return false;

    const live = candidates.filter((b) => this.allowed(b, stroke, target));
    if (live.length === 0) return false;
    const enabled = this.context.evaluateMany(live.map((b) => b.when));
    // Later bindings win.
    for (let i = live.length - 1; i >= 0; i--) {
      if (!enabled[i]) continue;
      const b = live[i]!;
      if (b.strokes.length > depth + 1) {
        this.pending = { candidates: live.filter((x, j) => enabled[j] && x.strokes.length > depth + 1), at: now };
        return true;
      }
      this.run(b.command, b.args);
      return true;
    }
    return false;
  }
}
