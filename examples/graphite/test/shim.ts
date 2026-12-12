// Test helpers: gt and git through child_process, shaped like `ctx.exec.run`
// (no shell, a scrubbed environment, timeout), and throwaway repos with a
// throwaway HOME so neither the user's git config nor their Graphite login
// can change results.

import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Exec, ExecResult, Program } from "../src/gt/repo";

export const hasGit = spawnSync("git", ["--version"]).status === 0;
export const hasGt = hasGit && spawnSync("gt", ["--version"]).status === 0;

const env = (home: string) => ({ HOME: home, PATH: process.env.PATH ?? "/usr/bin:/bin", LANG: "C", GIT_CONFIG_NOSYSTEM: "1" });

export function makeHome(): string {
  const home = mkdtempSync(join(tmpdir(), "atomo-gt-home-"));
  writeFileSync(join(home, ".gitconfig"), "[user]\n\tname = Test User\n\temail = test@example.com\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n");
  // Without this gt checks for updates (through Homebrew, when installed with it) in the background.
  mkdirSync(join(home, ".config", "graphite"), { recursive: true });
  writeFileSync(join(home, ".config", "graphite", "user_config"), JSON.stringify({ updateAutomatically: false }));
  return home;
}

/** Like the exec API: the program with verbatim args in `cwd`, minimal env, stdin closed. `rename` maps a program to another binary. */
export function nodeExec(cwd: string, home: string, rename: Partial<Record<Program, string>> = {}): Exec {
  return (program, args, options = {}) =>
    new Promise<ExecResult>((resolve, reject) => {
      const child = spawn(rename[program] ?? program, [...args], { cwd, env: env(home), stdio: ["pipe", "pipe", "pipe"] });
      let stdout = "";
      let stderr = "";
      let timedOut = false;
      const timer = setTimeout(() => {
        timedOut = true;
        child.kill("SIGKILL");
      }, options.timeoutMs ?? 60_000);
      child.stdout.on("data", (d: Buffer) => (stdout += d.toString("utf8")));
      child.stderr.on("data", (d: Buffer) => (stderr += d.toString("utf8")));
      child.on("error", (e: NodeJS.ErrnoException) => {
        clearTimeout(timer);
        reject(e.code === "ENOENT" ? Object.assign(new Error(`\`${program}\` is not installed`), { code: "not_found" }) : e);
      });
      child.on("close", (code) => {
        clearTimeout(timer);
        resolve({ code: timedOut ? null : code, stdout, stderr, timedOut, truncated: false });
      });
      child.stdin.end();
    });
}

/** Run a program for fixtures (throws on failure). */
export function run(program: Program, cwd: string, home: string, ...args: string[]): string {
  const r = spawnSync(program, args, { cwd, env: env(home), encoding: "utf8", input: "" });
  if (r.status !== 0) throw new Error(`${program} ${args.join(" ")}: ${r.stderr}${r.stdout}`);
  return r.stdout;
}

export interface TempRepo {
  dir: string;
  home: string;
  write(path: string, text: string): void;
  git(...args: string[]): string;
  gt(...args: string[]): string;
  dispose(): void;
}

/** A repository with one commit on `main`. */
export function tempRepo(): TempRepo {
  const home = makeHome();
  const dir = mkdtempSync(join(tmpdir(), "atomo-gt-repo-"));
  const repo: TempRepo = {
    dir,
    home,
    write(path, text) {
      const full = join(dir, path);
      mkdirSync(join(full, ".."), { recursive: true });
      writeFileSync(full, text);
    },
    git: (...args) => run("git", dir, home, ...args),
    gt: (...args) => run("gt", dir, home, ...args, "--no-interactive"),
    dispose() {
      rmSync(dir, { recursive: true, force: true });
      rmSync(home, { recursive: true, force: true, maxRetries: 5 });
    },
  };
  repo.git("init", "--quiet");
  repo.write("README.md", "hello\n");
  repo.git("add", "README.md");
  repo.git("commit", "--quiet", "-m", "init");
  return repo;
}
