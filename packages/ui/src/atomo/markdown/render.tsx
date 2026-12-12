// Markdown AST → React elements. Only text nodes and a fixed set of
// elements; no `href`, no `src`, no `dangerouslySetInnerHTML`. A link is a
// focusable span that reports its target to `onLink` (nothing navigates the
// webview); script-bearing targets (`javascript:`, `data:`…) are inert.

import { Fragment, type ReactNode } from "react";
import { isFollowableLink, type Block, type Inline } from "./parse";

export interface RenderOptions {
  /** Without it, links are inert text. */
  onLink?(href: string): void;
  /** Stop after this many top-level blocks (huge documents). */
  maxBlocks?: number;
}

export function renderBlocks(blocks: readonly Block[], opts: RenderOptions): ReactNode[] {
  const list = opts.maxBlocks ? blocks.slice(0, opts.maxBlocks) : blocks;
  return list.map((b, i) => renderBlock(b, i, opts));
}

function renderBlock(b: Block, key: number, opts: RenderOptions): ReactNode {
  switch (b.t) {
    case "h": {
      const H = `h${b.level}` as const;
      return <H key={key}>{renderInline(b.c, opts)}</H>;
    }
    case "p":
      return <p key={key}>{renderInline(b.c, opts)}</p>;
    case "code":
      return (
        <pre key={key} data-lang={b.lang || undefined}>
          <code>{b.v}</code>
        </pre>
      );
    case "quote":
      return <blockquote key={key}>{renderBlocks(b.c, { ...opts, maxBlocks: undefined })}</blockquote>;
    case "hr":
      return <hr key={key} />;
    case "list": {
      const items = b.items.map((it, j) => (
        <li key={j} className={it.checked !== null ? "md-task" : undefined}>
          {it.checked !== null && <input type="checkbox" checked={it.checked} readOnly disabled aria-label={it.checked ? "Done" : "Not done"} />}
          {tight(it.c, opts)}
        </li>
      ));
      return b.ordered ? (
        <ol key={key} start={b.start === 1 ? undefined : b.start}>
          {items}
        </ol>
      ) : (
        <ul key={key}>{items}</ul>
      );
    }
    case "table":
      return (
        <div key={key} className="md-table">
          <table>
            <thead>
              <tr>
                {b.head.map((c, j) => (
                  <th key={j} style={b.align[j] ? { textAlign: b.align[j]! } : undefined}>
                    {renderInline(c, opts)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {b.rows.map((r, j) => (
                <tr key={j}>
                  {r.map((c, k) => (
                    <td key={k} style={b.align[k] ? { textAlign: b.align[k]! } : undefined}>
                      {renderInline(c, opts)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
  }
}

/** List items: a lone paragraph renders without its `<p>`. */
function tight(blocks: Block[], opts: RenderOptions): ReactNode {
  if (blocks.length === 1 && blocks[0]!.t === "p") return renderInline(blocks[0]!.c, opts);
  return renderBlocks(blocks, { ...opts, maxBlocks: undefined });
}

export function renderInline(nodes: readonly Inline[], opts: RenderOptions): ReactNode {
  return nodes.map((n, i) => {
    switch (n.t) {
      case "text":
        return <Fragment key={i}>{n.v}</Fragment>;
      case "code":
        return <code key={i}>{n.v}</code>;
      case "em":
        return <em key={i}>{renderInline(n.c, opts)}</em>;
      case "strong":
        return <strong key={i}>{renderInline(n.c, opts)}</strong>;
      case "del":
        return <del key={i}>{renderInline(n.c, opts)}</del>;
      case "br":
        return <br key={i} />;
      case "image":
        // Never fetched: the alt text stands in.
        return (
          <span key={i} className="md-image" title={n.src}>
            {n.alt ? `[${n.alt}]` : "[image]"}
          </span>
        );
      case "link": {
        const follow = opts.onLink && isFollowableLink(n.href) ? opts.onLink : undefined;
        return (
          <span
            key={i}
            className={follow ? "md-link" : "md-link inert"}
            role={follow ? "link" : undefined}
            tabIndex={follow ? 0 : undefined}
            title={n.href}
            onClick={follow ? () => follow(n.href) : undefined}
            onKeyDown={follow ? (e) => e.key === "Enter" && follow(n.href) : undefined}
          >
            {renderInline(n.c, opts)}
          </span>
        );
      }
    }
  });
}
