// The tab strip: location tabs and plugin tabs in one row. Shown once a
// second tab opens, like Finder. Middle click closes, right click opens
// `tab/context`, arrow keys move between tabs.

import { useRef, type KeyboardEvent } from "react";
import { usePluginContext, useWorkbench, type TabState, type WorkbenchState } from "@atomo/sdk";
import { Icon, IconButton, cn } from "@atomo/ui";

interface TabSummary {
  id: string;
  title: string;
  icon: string;
  hint: string;
}

interface Strip {
  activeTabId: string;
  tabs: TabSummary[];
}

function summarize(t: TabState): TabSummary {
  return t.kind === "location" ? { id: t.id, title: t.title, icon: "folder", hint: t.uri } : { id: t.id, title: t.title, icon: t.icon ?? "plugin", hint: t.title };
}

/** Only what the strip shows: selection changes must not re-render it. */
const selectStrip = (s: WorkbenchState): Strip => ({ activeTabId: s.activeTabId, tabs: s.tabs.map(summarize) });

function sameStrip(a: Strip, b: Strip): boolean {
  return (
    a.activeTabId === b.activeTabId &&
    a.tabs.length === b.tabs.length &&
    a.tabs.every((t, i) => {
      const o = b.tabs[i]!;
      return t.id === o.id && t.title === o.title && t.icon === o.icon && t.hint === o.hint;
    })
  );
}

export function TabBar() {
  const ctx = usePluginContext();
  const strip = useWorkbench(selectStrip, sameStrip);
  const list = useRef<HTMLDivElement>(null);
  if (strip.tabs.length < 2) return null;

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const at = strip.tabs.findIndex((t) => t.id === strip.activeTabId);
    let next: number | null = null;
    if (e.key === "ArrowRight") next = (at + 1) % strip.tabs.length;
    else if (e.key === "ArrowLeft") next = (at - 1 + strip.tabs.length) % strip.tabs.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = strip.tabs.length - 1;
    if (next === null) return;
    e.preventDefault();
    const id = strip.tabs[next]!.id;
    ctx.workbench.activateTab(id);
    list.current?.querySelector<HTMLElement>(`[data-tab="${CSS.escape(id)}"]`)?.focus();
  };

  return (
    <div className="flex h-8 shrink-0 items-center gap-1 border-b bg-chrome px-2">
      <div ref={list} role="tablist" aria-label="Tabs" className="scrollbar-none flex min-w-0 flex-1 items-center gap-1 overflow-x-auto" onKeyDown={onKeyDown}>
        {strip.tabs.map((t) => {
          const active = t.id === strip.activeTabId;
          return (
            <div
              key={t.id}
              data-tab={t.id}
              role="tab"
              aria-selected={active}
              tabIndex={active ? 0 : -1}
              title={t.hint}
              className={cn(
                "group/tab flex h-6 min-w-24 flex-[0_1_200px] items-center gap-1.5 rounded-md pr-1 pl-2.5 text-xs outline-none focus-visible:ring-2 focus-visible:ring-ring/50",
                active ? "bg-background text-foreground shadow-xs ring-1 ring-border" : "text-muted-foreground hover:bg-accent/70 hover:text-foreground",
              )}
              onMouseDown={(e) => {
                if (e.button === 1) {
                  e.preventDefault();
                  ctx.workbench.closeTab(t.id);
                } else if (e.button === 0) ctx.workbench.activateTab(t.id);
              }}
              onContextMenu={(e) => {
                e.preventDefault();
                ctx.workbench.activateTab(t.id);
                ctx.ui.showContextMenu("tab/context", { x: e.clientX, y: e.clientY });
              }}
            >
              <Icon name={t.icon} size={13} className={t.icon === "folder" ? "text-folder" : "text-muted-foreground"} />
              <span className="min-w-0 flex-1 truncate">{t.title}</span>
              <button
                type="button"
                tabIndex={-1}
                aria-label={`Close ${t.title}`}
                className={cn(
                  "flex size-4 shrink-0 items-center justify-center rounded-sm text-muted-foreground hover:bg-accent hover:text-foreground",
                  !active && "opacity-0 group-hover/tab:opacity-100",
                )}
                onMouseDown={(e) => e.stopPropagation()}
                onClick={() => ctx.workbench.closeTab(t.id)}
              >
                <Icon name="close" size={11} />
              </button>
            </div>
          );
        })}
      </div>
      <IconButton icon="plus" label="New Tab" size="s" onPress={() => void ctx.commands.execute("atomo.workbench.newTab", undefined, { source: "toolbar" })} />
    </div>
  );
}
