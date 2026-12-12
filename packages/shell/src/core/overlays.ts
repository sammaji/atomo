// The overlay manager (trusted chrome): dialogs, the
// palette, toasts and context menus are owned by the shell and rendered above
// every slot. Plugins ask for them through `ctx.ui`.

import type { ComponentType } from "react";
import type { NotifyKind, OverlayOptions, OverlayProps } from "@atomo/sdk";
import type { BuiltMenuEntry } from "./menus";

export interface OverlayEntry {
  id: number;
  plugin: string | null;
  component: ComponentType<OverlayProps & Record<string, unknown>>;
  props: Record<string, unknown>;
  options: OverlayOptions;
}

export interface ToastEntry {
  id: string;
  kind: NotifyKind;
  message: string;
  detail?: string;
  actions?: ReadonlyArray<{ label: string; run(): void }>;
  /** 0..1, or null for indeterminate (progress toasts). */
  progress?: number | null;
  plugin: string | null;
}

export interface ContextMenuState {
  menuId: string;
  items: BuiltMenuEntry[];
  position: { x: number; y: number };
  resources?: string[];
  /** Element to restore focus to on close. */
  restoreFocus: Element | null;
}

export interface OverlaySnapshot {
  overlays: readonly OverlayEntry[];
  toasts: readonly ToastEntry[];
  menu: ContextMenuState | null;
}

export class OverlayStore {
  private snap: OverlaySnapshot = { overlays: [], toasts: [], menu: null };
  private listeners = new Set<() => void>();
  private nextId = 1;
  private timers = new Map<string, ReturnType<typeof setTimeout>>();

  subscribe = (l: () => void): (() => void) => {
    this.listeners.add(l);
    return () => this.listeners.delete(l);
  };

  getSnapshot = (): OverlaySnapshot => this.snap;

  private update(patch: Partial<OverlaySnapshot>) {
    this.snap = { ...this.snap, ...patch };
    for (const l of this.listeners) l();
  }

  open(entry: Omit<OverlayEntry, "id">): number {
    const id = this.nextId++;
    this.update({ overlays: [...this.snap.overlays, { ...entry, id }] });
    return id;
  }

  close(id: number): void {
    if (!this.snap.overlays.some((o) => o.id === id)) return;
    this.update({ overlays: this.snap.overlays.filter((o) => o.id !== id) });
  }

  /** Close every overlay a plugin opened (on deactivation). */
  closeAllFor(plugin: string): void {
    this.update({ overlays: this.snap.overlays.filter((o) => o.plugin !== plugin), toasts: this.snap.toasts.filter((t) => t.plugin !== plugin) });
  }

  toast(t: Omit<ToastEntry, "id"> & { id?: string }, timeoutMs: number): string {
    const id = t.id ?? `t${this.nextId++}`;
    const entry: ToastEntry = { ...t, id };
    const existing = this.snap.toasts.some((x) => x.id === id);
    this.update({ toasts: existing ? this.snap.toasts.map((x) => (x.id === id ? entry : x)) : [...this.snap.toasts.slice(-4), entry] });
    const old = this.timers.get(id);
    if (old) clearTimeout(old);
    if (timeoutMs > 0) this.timers.set(id, setTimeout(() => this.dismissToast(id), timeoutMs));
    return id;
  }

  dismissToast = (id: string): void => {
    const t = this.timers.get(id);
    if (t) clearTimeout(t);
    this.timers.delete(id);
    if (this.snap.toasts.some((x) => x.id === id)) this.update({ toasts: this.snap.toasts.filter((x) => x.id !== id) });
  };

  showMenu(menu: ContextMenuState): void {
    this.update({ menu });
  }

  closeMenu = (): void => {
    const restore = this.snap.menu?.restoreFocus as HTMLElement | null | undefined;
    if (this.snap.menu) this.update({ menu: null });
    if (restore && typeof restore.focus === "function" && document.contains(restore)) restore.focus();
  };
}
