// Test helpers: git through child_process, shaped like `ctx.exec.run`
// (no shell, a scrubbed environment, stdin, timeout), and throwaway repos.

import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { ExecResult, GitExec } from "../src/git/repo";

export const hasGit = spawnSync("git", ["--version"]).status === 0;

/** A HOME with only an identity in its git config, so the user's own config can't change results. */
export function makeHome(): string {
  const home = mkdtempSync(join(tmpdir(), "atomo-git-home-"));
  writeFileSync(join(home, ".gitconfig"), "[user]\n\tname = Test User\n\temail = test@example.com\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n");
  return home;
}

/** Like the exec API: `git` with verbatim args in `cwd`, minimal env, stdin closed unless given. */
export function nodeExec(cwd: string, home: string): GitExec {
  return (args, options = {}) =>
    new Promise<ExecResult>((resolve, reject) => {
      const child = spawn("git", [...args], {
        cwd,
        env: { HOME: home, PATH: process.env.PATH ?? "/usr/bin:/bin", LANG: "C", GIT_CONFIG_NOSYSTEM: "1" },
        stdio: ["pipe", "pipe", "pipe"],
      });
      let stdout = "";
      let stderr = "";
      let timedOut = false;
      const timer = setTimeout(() => {
        timedOut = true;
        child.kill("SIGKILL");
      }, options.timeoutMs ?? 30_000);
      child.stdout.on("data", (d: Buffer) => (stdout += d.toString("utf8")));
      child.stderr.on("data", (d: Buffer) => (stderr += d.toString("utf8")));
      child.on("error", (e: NodeJS.ErrnoException) => {
        clearTimeout(timer);
        reject(e.code === "ENOENT" ? Object.assign(new Error("`git` is not installed"), { code: "not_found" }) : e);
      });
      child.on("close", (code) => {
        clearTimeout(timer);
        resolve({ code: timedOut ? null : code, stdout, stderr, timedOut, truncated: false });
      });
      child.stdin.end(options.stdin ?? "");
    });
}

/** Plain git for setting up fixtures (throws on failure). */
export function git(cwd: string, home: string, ...args: string[]): string {
  const r = spawnSync("git", args, { cwd, env: { HOME: home, PATH: process.env.PATH ?? "/usr/bin:/bin", LANG: "C", GIT_CONFIG_NOSYSTEM: "1" }, encoding: "utf8" });
  if (r.status !== 0) throw new Error(`git ${args.join(" ")}: ${r.stderr}`);
  return r.stdout;
}

export interface TempRepo {
  dir: string;
  home: string;
  write(path: string, text: string): void;
  git(...args: string[]): string;
  dispose(): void;
}

export function tempRepo(init = true): TempRepo {
  const home = makeHome();
  const dir = mkdtempSync(join(tmpdir(), "atomo-git-repo-"));
  if (init) git(dir, home, "init", "--quiet");
  return {
    dir,
    home,
    write(path, text) {
      const full = join(dir, path);
      mkdirSync(join(full, ".."), { recursive: true });
      writeFileSync(full, text);
    },
    git: (...args) => git(dir, home, ...args),
    dispose() {
      rmSync(dir, { recursive: true, force: true });
      rmSync(home, { recursive: true, force: true });
    },
  };
}
