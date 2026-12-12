// Markdown from a string, rendered as host elements by the in-repo parser:
// raw HTML stays text, images show their alt text and are never fetched, and
// links report their target through `onLinkClick` instead of navigating.

import { useMemo } from "react";
import { cn } from "../../lib/utils";
import { parseMarkdown } from "./parse";
import { renderBlocks } from "./render";

export interface MarkdownProps {
  source: string;
  /** A link was activated; without it links are inert. `javascript:`-like targets never fire. */
  onLinkClick?(href: string): void;
  /** Smaller type and padding (inspector panes). */
  compact?: boolean;
  /** Stop after this many top-level blocks (default 5000). */
  maxBlocks?: number;
  "aria-label"?: string;
  className?: string;
}

const MAX_BLOCKS = 5000;

export function Markdown({ source, onLinkClick, compact, maxBlocks = MAX_BLOCKS, className, ...rest }: MarkdownProps) {
  const blocks = useMemo(() => parseMarkdown(source), [source]);
  return (
    <div className={cn("atomo-md min-h-0 overflow-auto bg-background select-text", compact && "compact", className)} aria-label={rest["aria-label"]}>
      <article className="atomo-md-doc">
        {renderBlocks(blocks, { onLink: onLinkClick, maxBlocks })}
        {blocks.length > maxBlocks && <p className="text-muted-foreground">… {blocks.length - maxBlocks} more blocks not shown.</p>}
      </article>
    </div>
  );
}
