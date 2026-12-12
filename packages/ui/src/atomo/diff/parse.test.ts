import { describe, expect, it } from "vitest";
import { diffStats, hunkPatch, linesPatch, parseUnifiedDiff, splitRows } from "./parse";

const GIT = [
  "diff --git a/src/app.ts b/src/app.ts",
  "index 1111111..2222222 100644",
  "--- a/src/app.ts",
  "+++ b/src/app.ts",
  "@@ -1,4 +1,5 @@ function main()",
  " const a = 1;",
  "-const b = 2;",
  "+const b = 3;",
  "+const c = 4;",
  " const d = 5;",
  " end();",
  "@@ -10 +11 @@",
  "-old",
  "+new",
  "\\ No newline at end of file",
  "diff --git a/new.txt b/new.txt",
  "new file mode 100644",
  "index 0000000..3333333",
  "--- /dev/null",
  "+++ b/new.txt",
  "@@ -0,0 +1,2 @@",
  "+hello",
  "+world",
  "diff --git a/gone.txt b/gone.txt",
  "deleted file mode 100644",
  "index 4444444..0000000",
  "--- a/gone.txt",
  "+++ /dev/null",
  "@@ -1 +0,0 @@",
  "-bye",
  "diff --git a/old name.md b/new name.md",
  "similarity index 90%",
  "rename from old name.md",
  "rename to new name.md",
  "diff --git a/img.png b/img.png",
  "index 5555555..6666666 100644",
  "Binary files a/img.png and b/img.png differ",
  "",
].join("\r\n");

describe("parseUnifiedDiff", () => {
  const files = parseUnifiedDiff(GIT);

  it("reads every file with its status and paths", () => {
    expect(files.map((f) => [f.path, f.status])).toEqual([
      ["src/app.ts", "modified"],
      ["new.txt", "added"],
      ["gone.txt", "deleted"],
      ["new name.md", "renamed"],
      ["img.png", "binary"],
    ]);
    expect(files[1]!.oldPath).toBeNull();
    expect(files[2]!.newPath).toBeNull();
    expect(files[3]!.oldPath).toBe("old name.md");
    expect(files[3]!.hunks).toEqual([]);
  });

  it("numbers lines and reads hunk headers, defaulting omitted counts to 1", () => {
    const [h1, h2] = files[0]!.hunks;
    expect(h1).toMatchObject({ oldStart: 1, oldLines: 4, newStart: 1, newLines: 5, section: "function main()" });
    expect(h1!.lines.map((l) => [l.kind, l.oldNo, l.newNo])).toEqual([
      ["context", 1, 1],
      ["del", 2, null],
      ["add", null, 2],
      ["add", null, 3],
      ["context", 3, 4],
      ["context", 4, 5],
    ]);
    expect(h2).toMatchObject({ oldStart: 10, oldLines: 1, newStart: 11, newLines: 1 });
    expect(h2!.lines.map((l) => l.kind)).toEqual(["del", "add", "meta"]);
    expect(h2!.lines[2]!.text).toBe("\\ No newline at end of file");
  });

  it("counts additions and deletions", () => {
    expect(diffStats(files)).toEqual({ files: 5, additions: 5, deletions: 3 });
  });

  it("reads plain diff -u output and quoted git paths", () => {
    const plain = parseUnifiedDiff("--- a.txt\t2024-01-01 10:00:00\n+++ b.txt\t2024-01-02 10:00:00\n@@ -1 +1 @@\n-x\n+y\n");
    expect(plain).toHaveLength(1);
    expect(plain[0]).toMatchObject({ oldPath: "a.txt", newPath: "b.txt", status: "renamed" });
    const quoted = parseUnifiedDiff('diff --git "a/sp\\303\\244ce.txt" "b/sp\\303\\244ce.txt"\nindex 1..2 100644\n--- "a/sp\\303\\244ce.txt"\n+++ "b/sp\\303\\244ce.txt"\n@@ -1 +1 @@\n-a\n+b\n');
    expect(quoted[0]).toMatchObject({ path: "späce.txt", status: "modified" });
  });

  it("keeps a removed line that looks like a header inside a hunk", () => {
    const [f] = parseUnifiedDiff("--- a/x\n+++ b/x\n@@ -1,2 +1,1 @@\n--- not a header\n keep\n");
    expect(f!.hunks[0]!.lines.map((l) => [l.kind, l.text])).toEqual([
      ["del", "-- not a header"],
      ["context", "keep"],
    ]);
  });

  it("never throws on garbage", () => {
    for (const junk of ["", "hello\nworld", "@@ nonsense @@", "diff --git", "+++ b/x", "@@ -1,99999 +1 @@\n+a", "\\ stray"]) {
      expect(() => parseUnifiedDiff(junk)).not.toThrow();
    }
    expect(parseUnifiedDiff("random text\nmore")).toEqual([]);
    expect(parseUnifiedDiff(undefined as unknown as string)).toEqual([]);
  });
});

describe("patches", () => {
  const [app, added] = parseUnifiedDiff(GIT);

  it("builds a one-hunk patch with the file header", () => {
    expect(hunkPatch(app!, 0)).toBe(
      [
        "diff --git a/src/app.ts b/src/app.ts",
        "index 1111111..2222222 100644",
        "--- a/src/app.ts",
        "+++ b/src/app.ts",
        "@@ -1,4 +1,5 @@ function main()",
        " const a = 1;",
        "-const b = 2;",
        "+const b = 3;",
        "+const c = 4;",
        " const d = 5;",
        " end();",
        "",
      ].join("\n"),
    );
    expect(hunkPatch(added!, 0)).toContain("new file mode 100644\nindex 0000000..3333333\n--- /dev/null\n+++ b/new.txt\n@@ -0,0 +1,2 @@\n+hello\n+world\n");
    expect(hunkPatch(app!, 9)).toBe("");
  });

  it("builds a patch of selected lines: unchosen additions dropped, unchosen deletions kept as context", () => {
    // Choose the deletion and the second addition only.
    expect(linesPatch(app!, 0, [1, 3])).toBe(
      [
        "diff --git a/src/app.ts b/src/app.ts",
        "index 1111111..2222222 100644",
        "--- a/src/app.ts",
        "+++ b/src/app.ts",
        "@@ -1,4 +1,4 @@ function main()",
        " const a = 1;",
        "-const b = 2;",
        "+const c = 4;",
        " const d = 5;",
        " end();",
        "",
      ].join("\n"),
    );
    // Only an addition: the deletion stays as context.
    expect(linesPatch(app!, 0, [2])).toContain("@@ -1,4 +1,5 @@ function main()\n const a = 1;\n const b = 2;\n+const b = 3;\n const d = 5;\n end();\n");
    expect(linesPatch(app!, 0, [0, 4])).toBe("");
  });

  it("keeps the no-newline marker only with the line it belongs to", () => {
    expect(linesPatch(app!, 1, [1])).toContain("@@ -10,1 +11,2 @@\n old\n+new\n\\ No newline at end of file\n");
    expect(linesPatch(app!, 1, [0])).toMatch(/@@ -10,1 \+11,0 @@\n-old\n$/);
  });
});

describe("splitRows", () => {
  it("pairs deletions with the additions that follow them", () => {
    const [app] = parseUnifiedDiff(GIT);
    const rows = splitRows(app!.hunks[0]!);
    expect(rows.map((r) => [r.left?.text ?? null, r.right?.text ?? null])).toEqual([
      ["const a = 1;", "const a = 1;"],
      ["const b = 2;", "const b = 3;"],
      [null, "const c = 4;"],
      ["const d = 5;", "const d = 5;"],
      ["end();", "end();"],
    ]);
  });
});
