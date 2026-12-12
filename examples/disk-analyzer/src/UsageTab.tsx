// The analyzer tab: a ring chart or treemap of the scanned folder, the focused
// folder's contents, the selected item and the insights.

import { usePluginContext, type TabViewData, type UsageNode } from "@atomo/sdk";
import { Banner, Button, Card, DataTable, EmptyState, Inline, Link, PropertyList, Spinner, Split, Stack, Sunburst, Tabs, Text, Toolbar, Treemap } from "@atomo/ui";
import { useEffect, useMemo, useRef, useState } from "react";
import { bar, formatBytes, formatCount, formatDuration, formatPercent, plural, uriName } from "./format";
import { InsightsPanel } from "./InsightsPanel";
import { CATEGORY_LABELS, categoryOf } from "./insights";
import { useScan, useTicker } from "./scan";
import { chartOf, withChart, type ChartKind, type Config } from "./settings";
import { indexUsage, isFolder, isOther, removeNode, toChartData, type UsageIndex } from "./tree";
import { breadcrumb, initialView, reduceView, revalidate, tableRowFor, type ViewAction, type ViewState } from "./zoom";

export interface UsageTabProps {
  tab: TabViewData;
  config: Config;
  /** Opened with write access: offer "Move to Trash". */
  cleanup: boolean;
}

function nodeDetail(node: UsageNode): string | undefined {
  if (isOther(node)) return `${plural(node.count, "small item")} grouped`;
  if (isFolder(node)) return plural(node.count, "item");
  return CATEGORY_LABELS[categoryOf(node.name)];
}

function nodeLabel(node: UsageNode): string {
  return isOther(node) ? plural(node.count, "smaller item") : node.name;
}

export function UsageTab({ tab, config, cleanup }: UsageTabProps) {
  const ctx = usePluginContext();
  const resource = tab.resource;
  const uri = resource?.granted ? resource.uri : null;
  const scan = useScan(ctx, uri, config);
  const chart = chartOf(tab.state, config.chart);

  // Scan as soon as the tab has access (again).
  const { start } = scan;
  useEffect(() => {
    if (uri) start();
  }, [uri, start]);

  const index = useMemo(() => (scan.result ? indexUsage(scan.result.root) : null), [scan.result]);
  const chartRoot = useMemo(() => (index ? toChartData(index, { detail: nodeDetail }) : null), [index]);

  const [state, setView] = useState<ViewState | null>(null);
  const previousIndex = useRef<UsageIndex | null>(null);
  useEffect(() => {
    if (!index) return;
    const previous = previousIndex.current;
    previousIndex.current = index;
    setView((v) => (v ? revalidate(index, v, previous) : initialView(index)));
  }, [index]);

  const [panel, setPanel] = useState("contents");
  const scanning = scan.status.phase === "scanning";
  const now = useTicker(scanning);

  if (!resource) return <EmptyState icon="chart-pie" title="No folder" description="Run “Analyze Disk Usage” in a folder to open this tab." />;
  if (!resource.granted)
    return <EmptyState icon="lock" title="No access" description="Atomo does not keep access across restarts. Use the bar above to let Disk Usage read this folder again." />;

  const act = (action: ViewAction) => {
    if (index) setView((v) => reduceView(index, v ?? initialView(index), action));
  };
  const setChart = (next: ChartKind) => ctx.workbench.updateTab(tab.tabId, { state: withChart(tab.state, next) });

  const status = scan.status;
  const result = scan.result;
  const statusText =
    status.phase === "scanning"
      ? `Scanning… ${plural(status.scanned, "item")}, ${formatBytes(status.bytes)} · ${formatDuration(now - status.startedAt)}`
      : result
        ? `${formatBytes(result.root.size)} in ${plural(result.root.count, "item")} · scanned in ${formatDuration(result.elapsedMs)}`
        : "";

  const toolbar = (
    <Toolbar aria-label="Disk usage">
      <Button icon="refresh" size="s" variant="ghost" onPress={scan.start} isDisabled={scanning}>
        Rescan
      </Button>
      {scanning && (
        <Button icon="close" size="s" variant="ghost" onPress={scan.cancel}>
          Cancel
        </Button>
      )}
      <Button icon="chart-pie" size="s" variant={chart === "sunburst" ? "secondary" : "ghost"} onPress={() => setChart("sunburst")}>
        Ring Chart
      </Button>
      <Button icon="grid" size="s" variant={chart === "treemap" ? "secondary" : "ghost"} onPress={() => setChart("treemap")}>
        Treemap
      </Button>
      <Button icon="zoom-out" size="s" variant="ghost" aria-label="Zoom out" isDisabled={!index || !state || state.focusId === index.rootId} onPress={() => act({ type: "zoomOut" })}>
        Zoom Out
      </Button>
      <Text tone="muted" size="s" truncate>
        {statusText}
      </Text>
    </Toolbar>
  );

  const notices = (
    <>
      {status.phase === "failed" && (
        <Banner tone="danger" title="The scan failed" actions={<Button size="s" onPress={scan.start}>Try Again</Button>}>
          {status.message}
        </Banner>
      )}
      {status.phase === "cancelled" && (
        <Banner tone="info" title="Scan cancelled" actions={<Button size="s" onPress={scan.start}>Scan Again</Button>}>
          {result ? "Showing the previous scan." : "Nothing was scanned."}
        </Banner>
      )}
      {result && result.errors > 0 && status.phase !== "scanning" && (
        <Banner tone="warning" title={`${plural(result.errors, "item")} could not be read`}>
          They are missing from the totals (no permission, or they vanished during the scan).
        </Banner>
      )}
    </>
  );

  if (!index || !chartRoot) {
    return (
      <Stack gap="s" padding="m" grow>
        {toolbar}
        {notices}
        {scanning && (
          <Stack align="center" gap="s" padding="xl">
            <Spinner size="l" label="Scanning" />
            <Text tone="muted">{statusText}</Text>
          </Stack>
        )}
      </Stack>
    );
  }

  // The view state catches up with a new scan one render later.
  const view = state && index.nodes.has(state.focusId) ? state : initialView(index);
  const focus = index.nodes.get(view.focusId)!;
  const total = index.nodes.get(index.rootId)!.node.size;
  const crumbs = breadcrumb(index, view.focusId);

  const moveToTrash = async (id: string) => {
    const entry = index.nodes.get(id);
    if (!entry || !scan.result) return;
    const ok = await ctx.ui.confirm({
      title: `Move “${entry.node.name}” to the Trash?`,
      message: `${formatBytes(entry.node.size)}${isFolder(entry.node) ? `, ${plural(entry.node.count, "item")}` : ""}. You can put it back from the Trash.`,
      confirmLabel: "Move to Trash",
      destructive: true,
    });
    if (!ok) return;
    try {
      await ctx.commands.execute("atomo.ops.trash", undefined, { resources: [entry.node.uri], reportErrors: false });
    } catch (e) {
      ctx.ui.notify({ kind: "error", message: `Could not move “${entry.node.name}” to the Trash`, detail: e instanceof Error ? e.message : String(e) });
      return;
    }
    const root = removeNode(index, id);
    scan.replace({ ...scan.result, root, bytes: root.size });
    ctx.ui.notify({ kind: "success", message: `Moving “${entry.node.name}” to the Trash`, detail: `${formatBytes(entry.node.size)} will be freed when the Trash is emptied.` });
  };

  const chartProps = {
    root: chartRoot,
    focusId: view.focusId,
    selectedId: view.selectedId,
    valueFormat: "bytes" as const,
    "aria-label": `Disk usage of ${uriName(resource.uri)}`,
    onFocusChange: (id: string) => act({ type: "focus", id }),
    onSelect: (id: string) => act({ type: "select", id }),
    onActivate: (id: string) => act({ type: "open", id }),
  };

  const tableRow = tableRowFor(index, view);
  const contents = (
    <DataTable
      aria-label={`Contents of ${focus.node.name}`}
      columns={[
        { id: "name", title: "Name" },
        { id: "size", title: "Size", align: "end" },
        { id: "share", title: "%", align: "end" },
        { id: "bar", title: "" },
        { id: "items", title: "Items", align: "end" },
      ]}
      rows={focus.children.map((id) => {
        const n = index.nodes.get(id)!.node;
        return {
          id,
          cells: {
            name: nodeLabel(n),
            size: formatBytes(n.size),
            share: formatPercent(n.size, focus.node.size),
            bar: bar(focus.node.size > 0 ? n.size / focus.node.size : 0),
            items: isFolder(n) || isOther(n) ? formatCount(n.count) : "",
          },
        };
      })}
      selectionMode="single"
      selectedKeys={tableRow ? [tableRow] : []}
      onSelectionChange={(keys) => act({ type: "select", id: [...keys][0] ?? null })}
      onRowAction={(id) => act({ type: "open", id })}
      empty="This folder is empty."
    />
  );

  return (
    <Stack gap="s" padding="m" grow>
      {toolbar}
      {notices}
      <Inline gap="xs" wrap>
        {crumbs.map((c, i) =>
          i < crumbs.length - 1 ? (
            <Inline key={c.id} gap="xs">
              <Link onPress={() => act({ type: "focus", id: c.id })}>{c.label}</Link>
              <Text tone="subtle">›</Text>
            </Inline>
          ) : (
            <Text key={c.id} weight="semibold">
              {c.label}
            </Text>
          ),
        )}
      </Inline>
      <Split primary="end" defaultSize={440} minSize={300} maxSize={900} separatorLabel="Resize the details">
        <Stack grow>{chart === "sunburst" ? <Sunburst {...chartProps} /> : <Treemap {...chartProps} />}</Stack>
        <Stack gap="s" grow>
          {view.selectedId && (
            <SelectionCard index={index} id={view.selectedId} total={total} focusId={view.focusId} cleanup={cleanup} act={act} onTrash={(id) => void moveToTrash(id)} />
          )}
          <Tabs
            aria-label="Details"
            selectedKey={panel}
            onSelectionChange={setPanel}
            items={[
              { id: "contents", title: "Contents", icon: "list", content: contents },
              {
                id: "insights",
                title: "Insights",
                icon: "sparkles",
                content: <InsightsPanel index={index} result={scan.result ?? undefined} config={config} onShow={(id) => act({ type: "show", id })} />,
              },
            ]}
          />
        </Stack>
      </Split>
    </Stack>
  );
}

interface SelectionCardProps {
  index: UsageIndex;
  id: string;
  total: number;
  focusId: string;
  cleanup: boolean;
  act(action: ViewAction): void;
  onTrash(id: string): void;
}

function SelectionCard({ index, id, total, focusId, cleanup, act, onTrash }: SelectionCardProps) {
  const ctx = usePluginContext();
  const entry = index.nodes.get(id);
  if (!entry) return null;
  const { node } = entry;
  const parent = entry.parent ? index.nodes.get(entry.parent)!.node : null;
  const other = isOther(node);
  const folder = isFolder(node);
  const items = [
    { label: "Size", value: formatBytes(node.size) },
    ...(parent ? [{ label: "Of parent", value: formatPercent(node.size, parent.size) }] : []),
    { label: "Of total", value: formatPercent(node.size, total) },
    ...(folder || other ? [{ label: "Items", value: formatCount(node.count) }] : [{ label: "Type", value: CATEGORY_LABELS[categoryOf(node.name)] }]),
  ];
  return (
    <Card title={nodeLabel(node)} description={entry.path || "The scanned folder"}>
      <Stack gap="s">
        <PropertyList items={items} />
        {other && <Text tone="muted" size="s">Items smaller than the minimum fraction of their folder are grouped. Lower “Minimum fraction” in the settings to list them.</Text>}
        {folder && entry.children.length === 0 && node.count > 0 && (
          <Text tone="muted" size="s">
            Deeper than the scan's depth limit: counted, not broken down. Raise “Maximum depth” or analyze this folder on its own.
          </Text>
        )}
        <Inline gap="s" wrap>
          {folder && entry.children.length > 0 && id !== focusId && (
            <Button size="s" icon="zoom-in" onPress={() => act({ type: "focus", id })}>
              Zoom In
            </Button>
          )}
          {!other && entry.parent !== null && (
            <Button size="s" icon="folder-open" onPress={() => void ctx.workbench.reveal(node.uri)}>
              Reveal in Atomo
            </Button>
          )}
          {other && (
            <Button size="s" icon="folder-open" onPress={() => void ctx.workbench.navigate(node.uri, { newTab: true })}>
              Open Folder
            </Button>
          )}
          {cleanup && !other && entry.parent !== null && (
            <Button size="s" icon="trash" variant="danger" onPress={() => onTrash(id)}>
              Move to Trash
            </Button>
          )}
        </Inline>
      </Stack>
    </Card>
  );
}
