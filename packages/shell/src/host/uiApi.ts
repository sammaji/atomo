// `ctx.ui`: host-rendered notifications, dialogs, quick picks, forms,
// progress and context menus, attributed to the calling plugin.

import { lazy, type ComponentType } from "react";
import { AtomoError, type OverlayHandle, type OverlayOptions, type OverlayProps, type UiApi } from "@atomo/sdk";
import type { JsonSchema } from "@atomo/ui";
import type { CommandService } from "../core/commands";
import type { MenuService } from "../core/menus";
import type { OverlayStore } from "../core/overlays";
// Host dialogs load on first use, keeping them out of the boot bundle.
const dialogs = () => import("./dialogs");
const ConfirmDialog = lazy(() => dialogs().then((m) => ({ default: m.ConfirmDialog })));
const PromptDialog = lazy(() => dialogs().then((m) => ({ default: m.PromptDialog })));
const QuickPickDialog = lazy(() => dialogs().then((m) => ({ default: m.QuickPickDialog })));
const FormDialog = lazy(() => dialogs().then((m) => ({ default: m.FormDialog })));

export interface UiDeps {
  overlays: OverlayStore;
  menus: MenuService;
  commands: CommandService;
}

type AnyComponent = ComponentType<OverlayProps & Record<string, unknown>>;

export function createUiApi(deps: UiDeps, plugin: string | null): UiApi {
  const { overlays } = deps;
  const open = <P extends object>(component: ComponentType<P & OverlayProps>, props: P, options: OverlayOptions = {}): OverlayHandle => {
    let id = 0;
    const close = () => overlays.close(id);
    id = overlays.open({ plugin, component: component as unknown as AnyComponent, props: props as Record<string, unknown>, options });
    return { close, dispose: close };
  };
  const ask = <T,>(component: AnyComponent, props: Record<string, unknown>): Promise<T> =>
    new Promise<T>((resolve) => {
      open(component, { ...props, resolve });
    });

  return {
    notify(message) {
      const o = typeof message === "string" ? { message } : message;
      const kind = o.kind ?? "info";
      overlays.toast({ kind, message: o.message, detail: o.detail, actions: o.actions, plugin }, o.timeoutMs ?? (kind === "error" ? 8000 : 5000));
    },
    confirm: (options) => ask<boolean>(ConfirmDialog as unknown as AnyComponent, { options }),
    prompt: (options) => ask<string | undefined>(PromptDialog as unknown as AnyComponent, { options }),
    quickPick: (items, options) =>
      ask(QuickPickDialog as unknown as AnyComponent, { items, placeholder: options?.placeholder, title: options?.title }) as Promise<never>,
    showForm: (schema, options) =>
      ask(FormDialog as unknown as AnyComponent, {
        schema: schema as JsonSchema,
        title: options.title,
        description: options.description,
        initial: options.value,
        submitLabel: options.submitLabel,
      }) as Promise<never>,
    async withProgress(options, task) {
      const controller = new AbortController();
      const toastId = overlays.toast(
        {
          kind: "info",
          message: options.title,
          progress: null,
          plugin,
          actions: options.cancellable ? [{ label: "Cancel", run: () => controller.abort() }] : undefined,
        },
        0,
      );
      try {
        return await task({
          signal: controller.signal,
          report: ({ message, fraction }) =>
            overlays.toast(
              {
                id: toastId,
                kind: "info",
                message: options.title,
                detail: message,
                progress: fraction ?? null,
                plugin,
                actions: options.cancellable ? [{ label: "Cancel", run: () => controller.abort() }] : undefined,
              },
              0,
            ),
        });
      } finally {
        overlays.dismissToast(toastId);
      }
    },
    openOverlay: open,
    showContextMenu(menuId, at, options) {
      const items = deps.menus.build(menuId);
      if (items.length === 0) return;
      overlays.showMenu({ menuId, items, position: at, resources: options?.resources, restoreFocus: document.activeElement });
    },
  };
}

/** Run the command a context-menu item stands for, as a `menu` gesture. */
export function runMenuCommand(commands: CommandService, command: string, args: unknown, resources: string[] | undefined): void {
  commands.execute(command, args, { source: "menu", resources, reportErrors: true }).catch((e: unknown) => {
    if (!(e instanceof AtomoError)) console.error(e);
  });
}
