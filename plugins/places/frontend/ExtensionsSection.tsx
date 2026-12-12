// The Extensions group of the sidebar. Rows are declarative contributions, so
// sandboxed plugins get them too: a click runs the row's command through the
// command service as a pointer gesture (the plugin receives the intent grants
// its command declares), or opens the row's URI.

import { useSyncExternalStore } from "react";
import { sameLocation, useActiveTab, useRegistry, useWhen, type PluginContext, type PluginInfo, type ViewProps } from "@atomo/sdk";
import { Badge, Disclosure, Icon, cn } from "@atomo/ui";
import { extensionRows, pendingApproval, rowResources, rowTooltip, type ExpandedRows, type ExtensionRow } from "./extensions";

const ROW = "flex h-7 min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-left text-sm text-sidebar-foreground outline-none focus-visible:ring-2 focus-visible:ring-sidebar-ring/50";
const INDENT_PX = 14;

function useLocation(): string | null {
  const tab = useActiveTab();
  return tab?.kind === "location" ? tab.uri : null;
}

interface RowProps {
  ctx: PluginContext;
  row: ExtensionRow;
  depth: number;
  expanded: ReadonlySet<string>;
  rows: ExpandedRows;
  location: string | null;
}

function ExtensionItem({ ctx, row, depth, expanded, rows, location }: RowProps) {
  const visible = useWhen(row.item.when);
  if (!visible) return null;
  const { item } = row;
  const hasChildren = row.children.length > 0;
  const open = hasChildren && expanded.has(row.key);
  const active = !!item.uri && !!location && sameLocation(item.uri, location);
  const run = () => {
    if (item.command) {
      const resources = rowResources(item, location, ctx.env.homeUri);
      ctx.commands.execute(item.command, item.args, { source: "pointer", resources }).catch(() => {
        // Reported to the user by the command service.
      });
    } else if (item.uri) {
      void ctx.workbench.navigate(item.uri);
    } else if (hasChildren) {
      rows.toggle(row.key);
    }
  };
  const title = rowTooltip(row, item.command ? ctx.commands.get(item.command)?.title : undefined);
  return (
    <li role="treeitem" aria-expanded={hasChildren ? open : undefined} aria-level={depth + 1} aria-selected={active} className="flex flex-col">
      <div className={cn("group/ext flex items-center rounded-md", active ? "bg-sidebar-accent" : "hover:bg-sidebar-accent/60")} style={{ paddingLeft: depth * INDENT_PX }}>
        {hasChildren ? (
          <button
            type="button"
            className="flex h-7 w-5 shrink-0 items-center justify-center rounded-sm text-muted-foreground outline-none focus-visible:ring-2 focus-visible:ring-sidebar-ring/50"
            aria-label={open ? `Collapse ${item.title}` : `Expand ${item.title}`}
            onClick={() => rows.toggle(row.key)}
          >
            <Icon name="chevron-right" size={12} className={cn("transition-transform", open && "rotate-90")} />
          </button>
        ) : (
          <span className="w-5 shrink-0" aria-hidden />
        )}
        <button type="button" className={cn(ROW, "pl-0.5", active && "font-medium")} title={title} aria-current={active ? "location" : undefined} onClick={run} data-sidebar-item={row.key}>
          {item.icon && <Icon name={item.icon} size={16} className="text-sidebar-primary" />}
          <span className="truncate">{item.title}</span>
        </button>
      </div>
      {open && (
        <ul role="group" className="m-0 flex list-none flex-col gap-px p-0">
          {row.children.map((child) => (
            <ExtensionItem key={child.key} ctx={ctx} row={child} depth={depth + 1} expanded={expanded} rows={rows} location={location} />
          ))}
        </ul>
      )}
    </li>
  );
}

function PendingItem({ ctx, plugin }: { ctx: PluginContext; plugin: PluginInfo }) {
  const name = plugin.displayName || plugin.id;
  const review = () => {
    ctx.commands.execute("atomo.permissions.review", { plugin: plugin.id }, { source: "pointer" }).catch(() => {
      // Reported to the user by the command service.
    });
  };
  return (
    <li role="treeitem" aria-level={1} aria-selected={false} className="flex items-center rounded-md hover:bg-sidebar-accent/60">
      <span className="w-5 shrink-0" aria-hidden />
      <button type="button" className={cn(ROW, "pl-0.5")} title={`${name} is off until you review its permissions`} onClick={review} data-pending-plugin={plugin.id}>
        <Icon name="plugin" size={16} className="text-muted-foreground" />
        <span className="min-w-0 flex-1 truncate">{name}</span>
        <Badge tone="warning" className="shrink-0">
          Needs approval
        </Badge>
      </button>
    </li>
  );
}

/** The sidebar section; renders nothing while no plugin contributes a row or waits for approval. */
export function extensionsSection(ctx: PluginContext, rows: ExpandedRows) {
  return function Extensions(_: ViewProps) {
    const items = useRegistry(extensionRows);
    const pending = useRegistry(pendingApproval);
    const expanded = useSyncExternalStore(rows.subscribe, rows.get);
    const location = useLocation();
    if (items.length === 0 && pending.length === 0) return null;
    return (
      <Disclosure title="Extensions" variant="section" defaultExpanded>
        <ul className="m-0 flex list-none flex-col gap-px px-2 pb-2" role="tree" aria-label="Extensions">
          {pending.map((p) => (
            <PendingItem key={p.id} ctx={ctx} plugin={p} />
          ))}
          {items.map((row) => (
            <ExtensionItem key={row.key} ctx={ctx} row={row} depth={0} expanded={expanded} rows={rows} location={location} />
          ))}
        </ul>
      </Disclosure>
    );
  };
}
