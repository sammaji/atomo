// Text primitives: Text, Heading, Code, Link, Badge, Kbd, Divider.

import { createElement, type CSSProperties, type JSX, type ReactNode } from "react";
import { cn } from "../lib/utils";
import { Badge as ShadBadge } from "../shadcn/badge";
import { Kbd as ShadKbd } from "../shadcn/kbd";
import { Separator } from "../shadcn/separator";

const SIZE = { xs: "text-2xs", s: "text-xs", m: "text-sm", l: "text-[15px]" } as const;
const TONE = {
  default: "",
  muted: "text-muted-foreground",
  subtle: "text-muted-foreground/70",
  danger: "text-destructive",
  success: "text-success",
  warning: "text-warning",
  accent: "text-primary",
} as const;
const WEIGHT = { regular: "", medium: "font-medium", semibold: "font-semibold" } as const;

export interface TextProps {
  size?: keyof typeof SIZE;
  tone?: keyof typeof TONE;
  weight?: keyof typeof WEIGHT;
  truncate?: boolean;
  mono?: boolean;
  as?: keyof JSX.IntrinsicElements;
  title?: string;
  className?: string;
  style?: CSSProperties;
  children?: ReactNode;
}

export function Text({ size, tone = "default", weight = "regular", truncate, mono, as = "span", title, className, style, children }: TextProps) {
  return createElement(
    as,
    {
      title,
      style,
      className: cn("min-w-0", size && SIZE[size], TONE[tone], WEIGHT[weight], truncate && "truncate", mono && "font-mono text-[0.95em]", className),
    },
    children,
  );
}

const HEADING = {
  1: "text-2xl font-semibold tracking-tight",
  2: "text-xl font-semibold tracking-tight",
  3: "text-[15px] font-semibold",
  4: "text-sm font-semibold",
  5: "text-2xs font-semibold uppercase tracking-wide text-muted-foreground",
  6: "text-2xs font-semibold uppercase tracking-wide text-muted-foreground",
} as const;

export interface HeadingProps {
  level?: 1 | 2 | 3 | 4 | 5 | 6;
  className?: string;
  style?: CSSProperties;
  children?: ReactNode;
}

export function Heading({ level = 3, className, style, children }: HeadingProps) {
  return createElement(`h${level}`, { className: cn("m-0 leading-tight text-foreground", HEADING[level], className), style }, children);
}

export function Code({ block, className, style, children }: { block?: boolean; className?: string; style?: CSSProperties; children?: ReactNode }) {
  if (block) {
    return (
      <pre className={cn("m-0 overflow-auto rounded-md border bg-muted px-3 py-2 font-mono text-xs whitespace-pre select-text", className)} style={style}>
        <code>{children}</code>
      </pre>
    );
  }
  return (
    <code className={cn("rounded-sm border bg-muted px-1 font-mono text-[0.92em] select-text", className)} style={style}>
      {children}
    </code>
  );
}

export function Link({ onPress, href, className, style, children }: { onPress?: () => void; href?: string; className?: string; style?: CSSProperties; children?: ReactNode }) {
  return (
    <a
      href={href}
      className={cn("cursor-pointer rounded-sm text-primary underline-offset-2 outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring/50", className)}
      style={style}
      onClick={(e) => {
        if (!onPress) return;
        e.preventDefault();
        onPress();
      }}
      role={href ? undefined : "button"}
      tabIndex={0}
      onKeyDown={(e) => {
        if (onPress && (e.key === "Enter" || e.key === " ")) {
          e.preventDefault();
          onPress();
        }
      }}
    >
      {children}
    </a>
  );
}

const BADGE = {
  neutral: "border-transparent bg-secondary text-muted-foreground",
  accent: "border-transparent bg-primary/12 text-primary",
  info: "border-transparent bg-info/12 text-info",
  success: "border-transparent bg-success/12 text-success",
  warning: "border-transparent bg-warning/14 text-warning",
  danger: "border-transparent bg-destructive/12 text-destructive",
} as const;

export interface BadgeProps {
  tone?: keyof typeof BADGE;
  className?: string;
  style?: CSSProperties;
  children?: ReactNode;
}

export function Badge({ tone = "neutral", className, style, children }: BadgeProps) {
  return (
    <ShadBadge variant="outline" className={cn("h-[18px] rounded-full px-1.5 py-0 text-2xs font-medium", BADGE[tone], className)} style={style}>
      {children}
    </ShadBadge>
  );
}

/** A pre-formatted shortcut ("⌘⇧P", "Ctrl+K") in a key cap. */
export function Kbd({ className, style, children }: { className?: string; style?: CSSProperties; children?: ReactNode }) {
  return (
    <ShadKbd className={cn("h-[18px] min-w-[18px] border bg-muted/60 px-1 text-2xs tracking-wider", className)} style={style}>
      {children}
    </ShadKbd>
  );
}

export function Divider({ orientation = "horizontal", className }: { orientation?: "horizontal" | "vertical"; className?: string }) {
  return <Separator orientation={orientation} className={cn(orientation === "horizontal" ? "my-2" : "mx-1 h-4", className)} />;
}
