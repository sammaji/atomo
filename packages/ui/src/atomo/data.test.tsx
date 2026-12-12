import { describe, expect, it } from "vitest";
import { renderToStaticMarkup } from "react-dom/server";
import { DataTable, nextSelection, sortRows, type TableColumn } from "./data";

interface Row {
  name: string;
  size: number;
}
const rows: Row[] = [
  { name: "b10", size: 3 },
  { name: "b9", size: 1 },
  { name: "a", size: 2 },
];
const columns: TableColumn<Row>[] = [
  { id: "name", header: "Name", cell: (r) => r.name, sortValue: (r) => r.name },
  { id: "size", header: "Size", cell: (r) => r.size, sortValue: (r) => r.size },
];

describe("Table", () => {
  it("sorts naturally by a column's sort value, both ways", () => {
    expect(sortRows(rows, columns, { column: "name", direction: "asc" }).map((r) => r.name)).toEqual(["a", "b9", "b10"]);
    expect(sortRows(rows, columns, { column: "size", direction: "desc" }).map((r) => r.size)).toEqual([3, 2, 1]);
    expect(sortRows(rows, columns, { column: "nope", direction: "asc" })).toBe(rows);
  });

  it("selects one, or toggles with the modifier in multiple mode", () => {
    expect(nextSelection("none", new Set(), "a", false)).toBeNull();
    expect([...nextSelection("single", new Set(["a"]), "b", true)!]).toEqual(["b"]);
    expect([...nextSelection("multiple", new Set(["a"]), "b", true)!]).toEqual(["a", "b"]);
    expect([...nextSelection("multiple", new Set(["a", "b"]), "a", true)!]).toEqual(["b"]);
    expect([...nextSelection("multiple", new Set(["a", "b"]), "c", false)!]).toEqual(["c"]);
  });

  it("renders a data table with sortable headers, selection state and text cells", () => {
    const html = renderToStaticMarkup(
      <DataTable
        aria-label="Files"
        columns={[{ id: "name", title: "Name", sortable: true }, { id: "size", title: "Size", align: "end" }]}
        rows={[{ id: "1", cells: { name: "z <b>x</b>", size: 2 } }, { id: "2", cells: { name: "a", size: 1 } }]}
        defaultSort={{ column: "name", direction: "asc" }}
        selectionMode="multiple"
        selectedKeys={["1"]}
      />,
    );
    expect(html).toContain('aria-label="Files"');
    expect(html).toContain('aria-sort="ascending"');
    expect(html).toContain("z &lt;b&gt;x&lt;/b&gt;");
    expect(html.indexOf(">a<")).toBeLessThan(html.indexOf("&lt;b&gt;"));
    expect(html).toContain('aria-selected="true"');
    expect(html).toContain("<button");
  });
});
