// The overlay layer: above every slot, owned by the shell. Modal overlays are
// framed by the host's Dialog (plugins only supply the content); context
// menus and toasts are host chrome too.

import { Suspense, useEffect, useRef, useSyncExternalStore } from "react";
import { PluginContextProvider } from "@atomo/sdk";
import { ContextMenu, Dialog, Toaster, isIconName, toast, type IconName, type MenuEntry } from "@atomo/ui";
import type { BuiltMenuEntry } from "../core/menus";
import type { OverlayEntry, ToastEntry } from "../core/overlays";
import type { Shell } from "../shell";
import { ContributionBoundary } from "./render";
import { runMenuCommand } from "./uiApi";

const iconOf = (name: string | null | undefined): IconName | undefined => (name && isIconName(name) ? name : undefined);

export function toMenuEntries(items: readonly BuiltMenuEntry[]): MenuEntry[] {
  return items.map((e): MenuEntry => {
    if (e.kind === "separator") return { type: "separator", id: e.key };
    if (e.kind === "submenu") return { id: e.key, label: e.title, icon: iconOf(e.icon), attribution: e.attribution, children: toMenuEntries(e.items) };
    return { id: e.key, label: e.title, icon: iconOf(e.icon), shortcut: e.shortcut ?? undefined, disabled: !e.enabled, attribution: e.attribution };
  });
}

function findEntry(items: readonly BuiltMenuEntry[], key: string): BuiltMenuEntry | undefined {
  for (const e of items) {
    if (e.key === key) return e;
    if (e.kind === "submenu") {
      const inner = findEntry(e.items, key);
      if (inner) return inner;
    }
  }
  return undefined;
}

function OverlayView({ shell, entry }: { shell: Shell; entry: OverlayEntry }) {
  const close = () => shell.overlays.close(entry.id);
  const Comp = entry.component;
  const ctx = entry.plugin ? shell.host.context(entry.plugin) : null;
  let body = <Comp {...entry.props} close={close} />;
  if (ctx) body = <PluginContextProvider ctx={ctx}>{body}</PluginContextProvider>;
  if (entry.plugin) {
    body = (
      <ContributionBoundary shell={shell} plugin={entry.plugin} label="overlay">
        <Suspense fallback={null}>{body}</Suspense>
      </ContributionBoundary>
    );
  }
  if (entry.options.modal === false) return <div data-overlay>{body}</div>;
  if (!entry.plugin) return <Suspense fallback={null}>{body}</Suspense>; // host dialogs frame themselves
  return (
    <Dialog onClose={close} size={entry.options.size ?? "medium"} placement={entry.options.placement ?? "center"} aria-label={entry.options.label ?? "Dialog"} bodyClassName="p-0">
      {body}
    </Dialog>
  );
}

function toastDetail(t: ToastEntry): string | undefined {
  if (t.progress === undefined) return t.detail;
  const progress = t.progress === null ? "Working…" : `${Math.round(t.progress * 100)}%`;
  return [t.detail, progress].filter(Boolean).join(" · ");
}

/** Mirrors the overlay store's toasts into sonner; the store owns timeouts. */
function ToastSync({ shell, toasts }: { shell: Shell; toasts: readonly ToastEntry[] }) {
  const shown = useRef(new Map<string, ToastEntry>());
  useEffect(() => {
    const current = new Set(toasts.map((t) => t.id));
    for (const id of shown.current.keys()) {
      if (!current.has(id)) {
        toast.dismiss(id);
        shown.current.delete(id);
      }
    }
    for (const t of toasts) {
      if (shown.current.get(t.id) === t) continue;
      shown.current.set(t.id, t);
      const action = t.actions?.[0];
      const cancel = t.actions?.[1];
      const show = t.progress !== undefined ? toast.loading : t.kind === "error" ? toast.error : t.kind === "warning" ? toast.warning : t.kind === "success" ? toast.success : toast.info;
      show(t.message, {
        id: t.id,
        description: toastDetail(t),
        duration: Number.POSITIVE_INFINITY,
        closeButton: true,
        action: action ? { label: action.label, onClick: () => action.run() } : undefined,
        cancel: cancel ? { label: cancel.label, onClick: () => cancel.run() } : undefined,
        onDismiss: () => {
          shown.current.delete(t.id);
          shell.overlays.dismissToast(t.id);
        },
      });
    }
  }, [shell, toasts]);
  return null;
}

export function OverlayLayer({ shell }: { shell: Shell }) {
  const snap = useSyncExternalStore(shell.overlays.subscribe, shell.overlays.getSnapshot);
  const menu = snap.menu;
  return (
    <>
      {snap.overlays.map((o) => (
        <OverlayView key={o.id} shell={shell} entry={o} />
      ))}
      <ContextMenu
        aria-label="Context menu"
        items={menu ? toMenuEntries(menu.items) : []}
        position={menu?.position ?? null}
        onClose={shell.overlays.closeMenu}
        onAction={(key) => {
          if (!menu) return;
          const entry = findEntry(menu.items, key);
          if (entry?.kind === "command" && entry.enabled) runMenuCommand(shell.commands, entry.command, entry.args, menu.resources);
        }}
      />
      <Toaster position="bottom-right" offset={{ bottom: 36, right: 16 }} visibleToasts={5} />
      <ToastSync shell={shell} toasts={snap.toasts} />
    </>
  );
}
