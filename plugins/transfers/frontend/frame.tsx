// The inside of a dialog this plugin opens with `ctx.ui.openOverlay`: the
// shell draws the dialog itself (backdrop, focus trap, Escape), the plugin
// only its title, body and buttons.

import type { ReactNode } from "react";

export function DialogFrame({ title, children, actions }: { title: ReactNode; children?: ReactNode; actions: ReactNode }) {
  return (
    <div className="flex min-h-0 flex-col">
      <h2 className="m-0 px-5 pt-4 pb-1 text-[15px] leading-snug font-semibold">{title}</h2>
      <div className="flex min-h-0 flex-col gap-3 overflow-auto px-5 pt-2 pb-4 select-text">{children}</div>
      <div className="flex shrink-0 justify-end gap-2 border-t bg-muted/40 px-5 py-3">{actions}</div>
    </div>
  );
}
