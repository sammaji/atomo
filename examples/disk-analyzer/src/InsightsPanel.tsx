// Largest folders and files, space by file type, caches and build output,
// and what the scan did not itemize. Rows bring the item into the chart.

import type { DiskUsageResult } from "@atomo/sdk";
import { Badge, Card, DataTable, PropertyList, Stack, Text } from "@atomo/ui";
import { useMemo } from "react";
import { bar, formatBytes, formatCount, formatDuration, formatPercent, plural } from "./format";
import { categoryBreakdown, findCaches, largestFiles, largestFolders, unitemized, type Ranked } from "./insights";
import type { Config } from "./settings";
import type { UsageIndex } from "./tree";

const TOP = 10;

export interface InsightsPanelProps {
  index: UsageIndex;
  result: DiskUsageResult | undefined;
  config: Config;
  onShow(id: string): void;
}

function RankedTable({ label, items, total, onShow, empty }: { label: string; items: Ranked[]; total: number; onShow(id: string): void; empty: string }) {
  return (
    <DataTable
      aria-label={label}
      columns={[
        { id: "path", title: "Path" },
        { id: "size", title: "Size", align: "end" },
        { id: "share", title: "Of total", align: "end" },
      ]}
      rows={items.map((r) => ({ id: r.id, cells: { path: r.path, size: formatBytes(r.size), share: formatPercent(r.size, total) } }))}
      selectionMode="single"
      onSelectionChange={(keys) => {
        const id = [...keys][0];
        if (id) onShow(id);
      }}
      onRowAction={onShow}
      empty={empty}
    />
  );
}

export function InsightsPanel({ index, result, config, onShow }: InsightsPanelProps) {
  const insights = useMemo(
    () => ({
      folders: largestFolders(index, TOP),
      files: largestFiles(index, TOP),
      types: categoryBreakdown(index),
      caches: findCaches(index, config.cacheFolders),
      hidden: unitemized(index),
    }),
    [index, config.cacheFolders],
  );
  const root = index.nodes.get(index.rootId)!.node;
  const total = root.size;
  const { folders, files, types, caches, hidden } = insights;

  return (
    <Stack gap="m">
      <Card title="Summary">
        <PropertyList
          items={[
            { label: "Total", value: formatBytes(total) },
            { label: "Items", value: formatCount(root.count) },
            ...(result ? [{ label: "Scanned", value: `${plural(result.scanned, "entry", "entries")} in ${formatDuration(result.elapsedMs)}` }] : []),
            ...(result && result.errors > 0 ? [{ label: "Unreadable", value: formatCount(result.errors) }] : []),
          ]}
        />
      </Card>

      <Card
        title="Caches and build output"
        description="Folders named like caches or build output (Settings › Disk Usage › Cache folders). Usually safe to delete: the tools that made them recreate them."
        action={caches.folders.length > 0 ? <Badge tone="warning">{formatBytes(caches.bytes)}</Badge> : undefined}
      >
        <RankedTable label="Caches and build folders" items={caches.folders.slice(0, 50)} total={total} onShow={onShow} empty="None found within the scanned depth." />
      </Card>

      <Card title="Largest folders" description="A folder that is almost entirely one subfolder is listed as that subfolder.">
        <RankedTable label="Largest folders" items={folders} total={total} onShow={onShow} empty="No subfolders." />
      </Card>

      <Card title="Largest files">
        <RankedTable label="Largest files" items={files} total={total} onShow={onShow} empty="No files were itemized." />
      </Card>

      <Card title="By file type" description="Approximate: classified by file name extension, over the files the scan itemized.">
        <Stack gap="s">
          <DataTable
            aria-label="Space by file type"
            columns={[
              { id: "type", title: "Type" },
              { id: "size", title: "Size", align: "end" },
              { id: "share", title: "%", align: "end" },
              { id: "bar", title: "" },
              { id: "files", title: "Files", align: "end" },
            ]}
            rows={[
              ...types.rows.map((r) => ({
                id: r.category,
                cells: { type: r.label, size: formatBytes(r.bytes), share: formatPercent(r.bytes, total), bar: bar(total > 0 ? r.bytes / total : 0), files: formatCount(r.files) },
              })),
              ...(types.notItemized > 0
                ? [{ id: "unclassified", cells: { type: "Not itemized", size: formatBytes(types.notItemized), share: formatPercent(types.notItemized, total), bar: bar(total > 0 ? types.notItemized / total : 0), files: "" } }]
                : []),
            ]}
            empty="No files were itemized."
          />
          {types.notItemized > 0 && (
            <Text tone="muted" size="s">
              “Not itemized” is space the scan counted without listing each file: {describeHidden(hidden)}
            </Text>
          )}
        </Stack>
      </Card>
    </Stack>
  );
}

function describeHidden(h: ReturnType<typeof unitemized>): string {
  const parts: string[] = [];
  if (h.otherGroups > 0)
    parts.push(
      `${plural(h.otherItems, "small item")} in ${plural(h.otherGroups, "“(other)” group")} (${formatBytes(h.otherBytes)}; lower “Minimum fraction” in the settings to list them)`,
    );
  if (h.deepFolders > 0) parts.push(`${plural(h.deepFolders, "folder")} past the depth limit (${formatBytes(h.deepBytes)}; raise “Maximum depth”)`);
  parts.push("and the folders' own entries");
  return `${parts.join(", ")}.`;
}
