import { describe, expect, it } from "vitest";
import { bar, formatBytes, formatCount, formatDuration, formatPercent, plural, uriName } from "./format";
import { chartOf, DEFAULT_CONFIG, readConfig, SETTING, withChart } from "./settings";

describe("formatting", () => {
  it("formats sizes in decimal units", () => {
    expect(formatBytes(0)).toBe("0 bytes");
    expect(formatBytes(1)).toBe("1 byte");
    expect(formatBytes(1500)).toBe("1.5 KB");
    expect(formatBytes(123_456_789)).toBe("123 MB");
    expect(formatBytes(-5)).toBe("0 bytes");
  });

  it("groups counts", () => {
    expect(formatCount(0)).toBe("0");
    expect(formatCount(999)).toBe("999");
    expect(formatCount(1234567)).toBe("1,234,567");
  });

  it("pluralizes", () => {
    expect(plural(1, "item")).toBe("1 item");
    expect(plural(1200, "item")).toBe("1,200 items");
    expect(plural(0, "entry", "entries")).toBe("0 entries");
  });

  it("formats percentages", () => {
    expect(formatPercent(1, 3)).toBe("33 %");
    expect(formatPercent(5, 100)).toBe("5.0 %");
    expect(formatPercent(1, 10_000)).toBe("<0.1 %");
    expect(formatPercent(0, 10)).toBe("0 %");
    expect(formatPercent(10, 0)).toBe("0 %");
    expect(formatPercent(9999.9, 10_000)).toBe("100 %");
  });

  it("formats durations", () => {
    expect(formatDuration(0)).toBe("0 s");
    expect(formatDuration(420)).toBe("420 ms");
    expect(formatDuration(2340)).toBe("2.3 s");
    expect(formatDuration(42_000)).toBe("42 s");
    expect(formatDuration(65_000)).toBe("1 min 05 s");
  });

  it("draws bars in eighths", () => {
    expect(bar(1, 4)).toBe("████");
    expect(bar(0.5, 4)).toBe("██");
    expect(bar(0.25 + 2 / 32, 4)).toBe("█▎");
    expect(bar(0, 4)).toBe("");
    expect(bar(0.0001, 4)).toBe("▏");
    expect(bar(2, 4)).toBe("████");
    expect(bar(Number.NaN, 4)).toBe("");
  });

  it("names URIs", () => {
    expect(uriName("file:///Users/me/My%20Files/")).toBe("My Files");
    expect(uriName("file:///Users/me")).toBe("me");
    expect(uriName("file:///")).toBe("/");
    expect(uriName("gdrive:///My%20Drive")).toBe("My Drive");
  });
});

describe("settings", () => {
  const from = (values: Record<string, unknown>) => readConfig((key) => values[key]);

  it("falls back to the defaults", () => {
    expect(from({})).toEqual(DEFAULT_CONFIG);
  });

  it("clamps and validates values", () => {
    const c = from({ [SETTING.maxDepth]: 99, [SETTING.minFraction]: -1, [SETTING.chart]: "pie", [SETTING.cacheFolders]: ["a", 3, " ", "b"] });
    expect(c).toEqual({ maxDepth: 32, minFraction: 0, chart: "sunburst", cacheFolders: ["a", "b"] });
    expect(from({ [SETTING.maxDepth]: 2.6, [SETTING.chart]: "treemap" })).toMatchObject({ maxDepth: 3, chart: "treemap" });
  });

  it("remembers the chart per tab", () => {
    expect(chartOf(undefined, "treemap")).toBe("treemap");
    expect(chartOf({ chart: "sunburst" }, "treemap")).toBe("sunburst");
    expect(chartOf({ chart: "bogus" }, "sunburst")).toBe("sunburst");
    expect(withChart({ chart: "sunburst", other: 1 }, "treemap")).toEqual({ chart: "treemap", other: 1 });
    expect(withChart(null, "treemap")).toEqual({ chart: "treemap" });
  });
});
