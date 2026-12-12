// The Open With section: applications that can open the selected file
// (`os.openers`, ranked; the default first).

import { useEffect, useState } from "react";
import { useActivePane, usePluginContext, useSelection, type OsOpener } from "@atomo/sdk";
import { Badge, Disclosure, Text } from "@atomo/ui";
import { openItemWith } from "./actions";

export function OpenWith() {
  const ctx = usePluginContext();
  const pane = useActivePane();
  const selection = useSelection();
  const [state, setState] = useState<{ uri: string; openers: OsOpener[] } | null>(null);
  useEffect(() => {
    if (!pane) return;
    let live = true;
    const timer = setTimeout(async () => {
      try {
        const [uri] = await ctx.workbench.resolveSelection();
        if (!uri || !live) return;
        const openers = await ctx.kernel.call<OsOpener[]>("os.openers", { uris: [uri] });
        if (live) setState({ uri, openers });
      } catch {
        if (live) setState(null);
      }
    }, 150);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [ctx, pane, selection]);
  if (!state) return null;
  return (
    <Disclosure title="Open With" variant="section" defaultExpanded>
      {state.openers.length === 0 ? (
        <Text size="s" tone="muted" className="block px-3 pb-2">
          No applications found.
        </Text>
      ) : (
        <ul className="m-0 flex list-none flex-col gap-px px-2 pb-2" role="list">
          {state.openers.map((o) => (
            <li key={o.id}>
              <button
                type="button"
                className="flex h-7 w-full items-center justify-between gap-2 rounded-md px-2 text-left text-sm outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50"
                onClick={() => void openItemWith(ctx, state.uri, o.id)}
                title={o.label}
              >
                <span className="truncate">{o.label}</span>
                {o.isDefault && <Badge>default</Badge>}
              </button>
            </li>
          ))}
        </ul>
      )}
    </Disclosure>
  );
}
