// The default layout: every region is a named slot filled from
// contributions (honouring `workbench.slots`). This file only arranges them.
//
//   toolbar          ← atomo.workbench/toolbarItems (navigation | location | view | search)
//   sidebar.primary  ← atomo.workbench/sidebarSections + views with slot "sidebar.primary"
//   main             ← the tab strip and the tab in front
//   inspector        ← views with slot "inspector"
//   panel            ← views with slot "panel"
//   statusbar        ← atomo.workbench/statusBarItems (left | right)

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { shallowEqual, usePluginContext, useSlotItems, useWorkbench, type SlotItem, type ViewProps } from "@atomo/sdk";
import { EmptyState, Split, Text, cn } from "@atomo/ui";
import { TabBar } from "./TabBar";

interface Sizes {
  sidebar: number;
  inspector: number;
  panel: number;
}

const DEFAULT_SIZES: Sizes = { sidebar: 220, inspector: 290, panel: 220 };
const SAVE_SIZES_MS = 300;

function isSizes(v: unknown): v is Partial<Sizes> {
  return !!v && typeof v === "object" && Object.values(v).every((n) => typeof n === "number" && Number.isFinite(n));
}

function useSizes(): [Sizes, (patch: Partial<Sizes>) => void] {
  const ctx = usePluginContext();
  const [sizes, setSizes] = useState<Sizes>(DEFAULT_SIZES);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    let live = true;
    void ctx.storage
      .get("sizes")
      .then((s) => live && isSizes(s) && setSizes((prev) => ({ ...prev, ...s })))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [ctx]);
  const update = useCallback(
    (patch: Partial<Sizes>) =>
      setSizes((prev) => {
        const next = { ...prev, ...patch };
        if (shallowEqual(next, prev)) return prev;
        if (timer.current) clearTimeout(timer.current);
        timer.current = setTimeout(() => void ctx.storage.set("sizes", next).catch(() => {}), SAVE_SIZES_MS);
        return next;
      }),
    [ctx],
  );
  return [sizes, update];
}

const GROUP_ORDER = ["navigation", "location", "view", "other", "search"] as const;
type Group = (typeof GROUP_ORDER)[number];

const GROUP_CLASS: Record<Group, string> = {
  navigation: "gap-0.5",
  location: "min-w-0 flex-1 *:min-w-0 *:flex-1",
  view: "gap-1",
  other: "gap-0.5",
  search: "w-56 shrink *:w-full",
};

function Toolbar() {
  const ctx = usePluginContext();
  const items = useSlotItems("toolbar");
  const groups = new Map<Group, SlotItem[]>();
  for (const it of items) {
    const g = typeof it.value.group === "string" ? it.value.group : "";
    const key: Group = (GROUP_ORDER as readonly string[]).includes(g) ? (g as Group) : "other";
    const list = groups.get(key) ?? [];
    list.push(it);
    groups.set(key, list);
  }
  const { Item } = ctx.slots;
  return (
    <header className="flex h-12 shrink-0 items-center gap-3 border-b bg-chrome px-3" data-focus-part="toolbar" role="toolbar" aria-label="Toolbar">
      {GROUP_ORDER.map((key) => {
        const list = groups.get(key);
        if (!list?.length) return null;
        return (
          <div key={key} className={cn("flex min-w-0 items-center", GROUP_CLASS[key])}>
            {list.map((it) => (
              <Item key={it.id} item={it} />
            ))}
          </div>
        );
      })}
    </header>
  );
}

function Main() {
  const ctx = usePluginContext();
  const hasTabs = useWorkbench((s) => s.tabs.length > 0);
  const { TabContent } = ctx.slots;
  if (!hasTabs) {
    return <EmptyState icon="folder" title="Nothing to show" description="The workbench plugin (atomo.workbench) is not active." />;
  }
  return (
    <>
      <TabBar />
      <div className="flex min-h-0 min-w-0 flex-1 flex-col">
        <TabContent />
      </div>
    </>
  );
}

function SlotRegion({ name, empty, className, label }: { name: string; empty?: ReactNode; className: string; label: string }) {
  const ctx = usePluginContext();
  const { Slot } = ctx.slots;
  return (
    <aside className={className} data-focus-part={name.split(".")[0]} aria-label={label}>
      <Slot name={name} empty={empty} />
    </aside>
  );
}

function StatusBar() {
  const ctx = usePluginContext();
  const items = useSlotItems("statusbar");
  const { Item } = ctx.slots;
  const left = items.filter((i) => i.value.alignment !== "right");
  const right = items.filter((i) => i.value.alignment === "right");
  return (
    <footer className="flex h-6 shrink-0 items-center justify-between gap-4 overflow-hidden border-t bg-chrome px-3 text-2xs whitespace-nowrap text-muted-foreground" role="status" aria-label="Status bar">
      <div className="flex min-w-0 items-center gap-3 overflow-hidden">
        {left.map((it) => (
          <Item key={it.id} item={it} />
        ))}
      </div>
      <div className="flex min-w-0 items-center justify-end gap-3 overflow-hidden">
        {right.map((it) => (
          <Item key={it.id} item={it} />
        ))}
      </div>
    </footer>
  );
}

export function Layout(_: ViewProps) {
  const parts = useWorkbench((s) => s.parts, shallowEqual);
  const [sizes, setSizes] = useSizes();
  const inspectorEmpty = <EmptyState icon="inspector" title="No selection" description="Select an item to see its details." />;
  const panelEmpty = (
    <div className="flex h-full items-center justify-center p-4">
      <Text tone="muted" size="s">
        Nothing here yet. Plugins add panels with views in the “panel” slot.
      </Text>
    </div>
  );
  return (
    <div className="flex h-full min-h-0 flex-col bg-background">
      <Toolbar />
      <Split
        className="min-h-0 flex-1"
        primary="start"
        size={sizes.sidebar}
        defaultSize={DEFAULT_SIZES.sidebar}
        minSize={160}
        maxSize={420}
        onSizeChange={(sidebar) => setSizes({ sidebar })}
        primaryHidden={!parts.sidebar}
        separatorLabel="Resize sidebar"
      >
        <SlotRegion name="sidebar.primary" label="Sidebar" className="h-full overflow-x-hidden overflow-y-auto overscroll-contain bg-sidebar py-1 text-sidebar-foreground" />
        <Split
          primary="end"
          size={sizes.inspector}
          defaultSize={DEFAULT_SIZES.inspector}
          minSize={220}
          maxSize={560}
          onSizeChange={(inspector) => setSizes({ inspector })}
          primaryHidden={!parts.inspector}
          separatorLabel="Resize inspector"
        >
          <Split
            orientation="vertical"
            primary="end"
            size={sizes.panel}
            defaultSize={DEFAULT_SIZES.panel}
            minSize={100}
            maxSize={640}
            onSizeChange={(panel) => setSizes({ panel })}
            primaryHidden={!parts.panel}
            separatorLabel="Resize panel"
          >
            <main className="flex h-full min-h-0 min-w-0 flex-col" aria-label="Content">
              <Main />
            </main>
            <SlotRegion name="panel" label="Panel" empty={panelEmpty} className="h-full overflow-auto bg-card" />
          </Split>
          <SlotRegion name="inspector" label="Inspector" empty={inspectorEmpty} className="h-full overflow-y-auto bg-card" />
        </Split>
      </Split>
      <StatusBar />
    </div>
  );
}
