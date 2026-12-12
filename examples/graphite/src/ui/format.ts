// Pure helpers that turn the stacks into what the panels show.

import type { PullRequest } from "../gt/parse";
import type { StackNode, Stacks } from "../gt/stack";

export type Tone = "neutral" | "accent" | "success" | "warning" | "danger" | "info";

/** A PR's state in a word or two, and the badge colour for it. */
export function prStatus(pr: PullRequest): { label: string; tone: Tone } {
  if (pr.state === "MERGED") return { label: "Merged", tone: "accent" };
  if (pr.state === "CLOSED") return { label: "Closed", tone: "neutral" };
  if (pr.draft) return { label: "Draft", tone: "neutral" };
  if (pr.review === "APPROVED") return { label: "Approved", tone: "success" };
  if (pr.review === "CHANGES_REQUESTED") return { label: "Changes requested", tone: "danger" };
  return { label: "In review", tone: "info" };
}

/** What follows a branch in the stack tree: its PR and whether it needs a restack. */
export function branchTrailing(node: StackNode): string {
  return [node.pr ? `#${node.pr.number} ${prStatus(node.pr).label}` : "", node.needsRestack ? "needs restack" : ""].filter(Boolean).join(" · ");
}

export interface BranchTreeNode {
  id: string;
  label: string;
  icon: string;
  trailing?: string;
  children?: BranchTreeNode[];
}

/** The stacks as tree nodes, trunks at the top level. */
export function stackTree(stacks: Stacks, current: string | null): BranchTreeNode[] {
  const seen = new Set<string>();
  const toNode = (name: string): BranchTreeNode | null => {
    const node = stacks.nodes.get(name);
    if (!node || seen.has(name)) return null;
    seen.add(name);
    const children = node.children.map(toNode).filter((n): n is BranchTreeNode => n !== null);
    const trailing = branchTrailing(node);
    return {
      id: name,
      label: name === current ? `${name}  (current)` : name,
      icon: name === current ? "check" : node.trunk ? "git-commit" : node.needsRestack ? "warning" : "git-branch",
      ...(trailing ? { trailing } : {}),
      ...(children.length ? { children } : {}),
    };
  };
  return stacks.trunks.map(toNode).filter((n): n is BranchTreeNode => n !== null);
}

/** Branches with children (the ones a tree can expand). */
export function parentIds(nodes: readonly BranchTreeNode[], out: string[] = []): string[] {
  for (const n of nodes) {
    if (n.children?.length) {
      out.push(n.id);
      parentIds(n.children, out);
    }
  }
  return out;
}

export function relativeTime(seconds: number, now = Date.now()): string {
  if (!seconds) return "";
  const diff = Math.round((seconds * 1000 - now) / 1000);
  const abs = Math.abs(diff);
  const rtf = new Intl.RelativeTimeFormat("en", { numeric: "auto" });
  if (abs < 60) return rtf.format(diff, "second");
  if (abs < 3600) return rtf.format(Math.round(diff / 60), "minute");
  if (abs < 86_400) return rtf.format(Math.round(diff / 3600), "hour");
  if (abs < 30 * 86_400) return rtf.format(Math.round(diff / 86_400), "day");
  return new Date(seconds * 1000).toLocaleDateString("en", { year: "numeric", month: "short", day: "numeric" });
}

/** `↑2 ↓1`, `gone`, or "". */
export function trackLabel(b: { ahead: number; behind: number; gone: boolean }): string {
  if (b.gone) return "gone";
  return [b.ahead ? `↑${b.ahead}` : "", b.behind ? `↓${b.behind}` : ""].filter(Boolean).join(" ");
}

export function basename(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  return trimmed.slice(trimmed.lastIndexOf("/") + 1);
}
