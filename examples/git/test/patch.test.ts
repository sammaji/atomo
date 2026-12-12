import { spawnSync } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
// The component's own parser: line indices from DiffView events must mean the same lines here.
import { parseUnifiedDiff } from "../../../packages/ui/src/atomo/diff/parse";
import { buildPatch, filePatch, parsePatch, truncateDiff, unquotePath } from "../src/git/patch";
import { hasGit, tempRepo, type TempRepo } from "./shim";

const DIFF = `diff --git a/f.txt b/f.txt
index 1111111..2222222 100644
--- a/f.txt
+++ b/f.txt
@@ -1,4 +1,4 @@ section
 a
-b
+B
 c
 d
@@ -10,3 +10,4 @@
 j
 k
 l
+m
\\ No newline at end of file
`;

describe("parsePatch", () => {
  it("reads files, headers and hunks", () => {
    const [f] = parsePatch(DIFF);
    expect(f!.path).toBe("f.txt");
    expect(f!.header).toEqual(["diff --git a/f.txt b/f.txt", "index 1111111..2222222 100644", "--- a/f.txt", "+++ b/f.txt"]);
    expect(f!.hunks.map((h) => [h.oldStart, h.oldLines, h.newStart, h.newLines, h.section])).toEqual([
      [1, 4, 1, 4, "section"],
      [10, 3, 10, 4, ""],
    ]);
  });

  it("numbers lines exactly like the DiffView parser", () => {
    const samples = [DIFF, readFixture()];
    for (const text of samples) {
      const ours = parsePatch(text);
      const theirs = parseUnifiedDiff(text);
      expect(ours.map((f) => f.path)).toEqual(theirs.map((f) => f.path));
      ours.forEach((f, fi) => {
        expect(f.hunks.map((h) => h.lines.map((l) => l.kind))).toEqual(theirs[fi]!.hunks.map((h) => h.lines.map((l) => l.kind)));
      });
    }
  });

  it("reads binary, renamed, new and quoted files", () => {
    const files = parsePatch(readFixture());
    expect(files.map((f) => [f.path, f.binary])).toEqual([
      ["img.png", true],
      ["new name.txt", false],
      ["tab\there.txt", false],
      ["mode.sh", false],
    ]);
  });

  it("unquotes C-style paths", () => {
    expect(unquotePath('"sp\\303\\244ce \\"q\\".txt"')).toBe('späce "q".txt');
    expect(unquotePath("plain.txt")).toBe("plain.txt");
  });
});

function readFixture(): string {
  return `diff --git a/img.png b/img.png
index 1111111..2222222 100644
Binary files a/img.png and b/img.png differ
diff --git a/old.txt b/new name.txt
similarity index 90%
rename from old.txt
rename to new name.txt
index 1111111..2222222 100644
--- a/old.txt
+++ b/new name.txt
@@ -1,2 +1,2 @@
 x
-y
+z
diff --git "a/tab\\there.txt" "b/tab\\there.txt"
new file mode 100644
index 0000000..3333333
--- /dev/null
+++ "b/tab\\there.txt"
@@ -0,0 +1 @@
+hello
diff --git a/mode.sh b/mode.sh
old mode 100644
new mode 100755
`;
}

describe("buildPatch", () => {
  const [f] = parsePatch(DIFF);

  it("builds a whole hunk", () => {
    expect(buildPatch(f!, 0, "all", "forward")).toBe("diff --git a/f.txt b/f.txt\nindex 1111111..2222222 100644\n--- a/f.txt\n+++ b/f.txt\n@@ -1,4 +1,4 @@ section\n a\n-b\n+B\n c\n d\n");
  });

  it("forward: an unchosen deletion stays as context, an unchosen addition is left out", () => {
    // Lines of hunk 0: 0 " a", 1 "-b", 2 "+B", 3 " c", 4 " d".
    expect(buildPatch(f!, 0, [2], "forward").split("\n").slice(4)).toEqual(["@@ -1,4 +1,5 @@ section", " a", " b", "+B", " c", " d", ""]);
    expect(buildPatch(f!, 0, [1], "forward").split("\n").slice(4)).toEqual(["@@ -1,4 +1,3 @@ section", " a", "-b", " c", " d", ""]);
  });

  it("reverse: an unchosen addition stays as context, an unchosen deletion is left out", () => {
    expect(buildPatch(f!, 0, [2], "reverse").split("\n").slice(4)).toEqual(["@@ -1,3 +1,4 @@ section", " a", "+B", " c", " d", ""]);
    expect(buildPatch(f!, 0, [1], "reverse").split("\n").slice(4)).toEqual(["@@ -1,5 +1,4 @@ section", " a", "-b", " B", " c", " d", ""]);
  });

  it("keeps the no-newline marker with its line", () => {
    expect(buildPatch(f!, 1, [3], "forward").split("\n").slice(4)).toEqual(["@@ -10,3 +10,4 @@", " j", " k", " l", "+m", "\\ No newline at end of file", ""]);
  });

  it("is empty when no change line is chosen", () => {
    expect(buildPatch(f!, 0, [0, 3], "forward")).toBe("");
    expect(buildPatch(f!, 9, "all", "forward")).toBe("");
  });

  it("joins every hunk for a file patch", () => {
    expect(filePatch(f!)).toBe(DIFF);
  });
});

describe("truncateDiff", () => {
  it("leaves short diffs alone", () => {
    expect(truncateDiff(DIFF, 100)).toEqual({ text: DIFF, truncated: false, totalLines: 16, shownLines: 16 });
  });
  it("cuts where a hunk starts", () => {
    const t = truncateDiff(DIFF, 12);
    expect(t.truncated).toBe(true);
    expect(t.text.endsWith(" d\n")).toBe(true);
    expect(parsePatch(t.text)[0]!.hunks).toHaveLength(1);
  });
  it("cuts inside a lone huge hunk rather than show nothing", () => {
    const big = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -0,0 +1,100 @@\n" + Array.from({ length: 100 }, (_, i) => `+${i}`).join("\n") + "\n";
    const t = truncateDiff(big, 10);
    expect(t.shownLines).toBe(10);
  });
});

// Round trips through real git: every patch must apply, and undo itself.
describe.skipIf(!hasGit)("patches against git", () => {
  let repo: TempRepo;
  afterEach(() => repo?.dispose());

  const BASE = Array.from({ length: 30 }, (_, i) => `line ${i + 1}`).join("\n") + "\n";
  const CHANGED = BASE.replace("line 2\n", "line two\nline 2b\n").replace("line 15\n", "").replace("line 28\n", "line 28\nline 28.5\n").replace(/line 30\n$/, "line 30 (no newline)");

  function setup(): TempRepo {
    repo = tempRepo();
    repo.write("f.txt", BASE);
    repo.git("add", "f.txt");
    repo.git("commit", "-qm", "base");
    repo.write("f.txt", CHANGED);
    return repo;
  }

  const show = (spec: string) => repo.git("show", spec);
  const changeLines = (h: { lines: { kind: string }[] }) => h.lines.flatMap((l, i) => (l.kind === "add" || l.kind === "del" ? [i] : []));

  it("stages and unstages each changed line on its own", () => {
    setup();
    const [file] = parsePatch(repo.git("diff", "--no-color"));
    expect(file!.hunks.length).toBeGreaterThan(1);
    file!.hunks.forEach((h, hi) => {
      for (const li of changeLines(h)) {
        const stage = buildPatch(file!, hi, [li], "forward");
        applyStdin(["apply", "--cached"], stage);
        // Unstage the same line from the staged diff: back to HEAD.
        const [staged] = parsePatch(repo.git("diff", "--cached", "--no-color"));
        expect(staged!.hunks).toHaveLength(1);
        const idx = changeLines(staged!.hunks[0]!);
        expect(idx.length).toBe(1);
        applyStdin(["apply", "--cached", "--reverse"], buildPatch(staged!, 0, idx, "reverse"));
        expect(repo.git("diff", "--cached", "--name-only")).toBe("");
      }
    });
  });

  it("stages a whole hunk and leaves the others", () => {
    setup();
    const [file] = parsePatch(repo.git("diff", "--no-color"));
    applyStdin(["apply", "--cached"], buildPatch(file!, 0, "all", "forward"));
    const staged = show(":f.txt");
    expect(staged).toContain("line two\nline 2b\n");
    expect(staged).toContain("line 15\n");
  });

  it("unstages some lines of a staged hunk and keeps the rest staged", () => {
    setup();
    repo.git("add", "f.txt");
    const [staged] = parsePatch(repo.git("diff", "--cached", "--no-color"));
    const h0 = staged!.hunks[0]!;
    // Hunk 0 replaces "line 2" with "line two" + "line 2b"; unstage only "line 2b".
    const li = h0.lines.findIndex((l) => l.raw === "+line 2b");
    applyStdin(["apply", "--cached", "--reverse"], buildPatch(staged!, 0, [li], "reverse"));
    const index = show(":f.txt");
    expect(index).toContain("line two\nline 3\n");
    expect(index).not.toContain("line 2b");
    expect(index).not.toContain("line 15\n");
  });

  it("discards one line in the worktree", () => {
    setup();
    const [file] = parsePatch(repo.git("diff", "--no-color"));
    const hi = file!.hunks.findIndex((h) => h.lines.some((l) => l.raw === "-line 15"));
    const li = file!.hunks[hi]!.lines.findIndex((l) => l.raw === "-line 15");
    applyStdin(["apply", "--reverse"], buildPatch(file!, hi, [li], "reverse"));
    const text = readFileSync(join(repo.dir, "f.txt"), "utf8");
    expect(text).toContain("line 14\nline 15\nline 16\n");
    expect(text).toContain("line two\n");
  });

  it("stages part of a brand-new staged file's removal (unstage lines of an added file)", () => {
    repo = tempRepo();
    repo.write("n.txt", "one\ntwo\nthree\n");
    repo.git("add", "n.txt");
    const [staged] = parsePatch(repo.git("diff", "--cached", "--no-color"));
    applyStdin(["apply", "--cached", "--reverse"], buildPatch(staged!, 0, [1], "reverse"));
    expect(show(":n.txt")).toBe("one\nthree\n");
  });

  it("stages some lines of a deleted file", () => {
    repo = tempRepo();
    repo.write("d.txt", "a\nb\nc\n");
    repo.git("add", "d.txt");
    repo.git("commit", "-qm", "base");
    repo.git("rm", "-q", "--cached", "d.txt");
    repo.git("reset", "-q");
    rmSync(join(repo.dir, "d.txt"));
    const [file] = parsePatch(repo.git("diff", "--no-color"));
    applyStdin(["apply", "--cached"], buildPatch(file!, 0, [1], "forward"));
    expect(show(":d.txt")).toBe("a\nc\n");
  });

  it("stages some lines of an intent-to-add file", () => {
    repo = tempRepo();
    repo.write("base.txt", "x\n");
    repo.git("add", "base.txt");
    repo.git("commit", "-qm", "base");
    repo.write("n.txt", "one\ntwo\nthree\n");
    repo.git("add", "--intent-to-add", "n.txt");
    const [file] = parsePatch(repo.git("diff", "--no-color"));
    applyStdin(["apply", "--cached"], buildPatch(file!, 0, [0, 2], "forward"));
    expect(show(":n.txt")).toBe("one\nthree\n");
  });

  function applyStdin(args: string[], patch: string) {
    expect(patch).not.toBe("");
    const env = { HOME: repo.home, PATH: process.env.PATH ?? "/usr/bin:/bin", GIT_CONFIG_NOSYSTEM: "1" };
    const check = spawnSync("git", [...args, "--check", "-"], { cwd: repo.dir, input: patch, encoding: "utf8", env });
    expect(check.stderr, patch).toBe("");
    expect(check.status).toBe(0);
    const r = spawnSync("git", [...args, "-"], { cwd: repo.dir, input: patch, encoding: "utf8", env });
    expect(r.status, r.stderr).toBe(0);
  }
});
