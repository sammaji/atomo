// Feedback: Progress, Spinner, Banner, EmptyState, Skeleton, Card, and
// toasts (sonner).

import type { ReactNode } from "react";
import { cn } from "../lib/utils";
import { Alert, AlertDescription, AlertTitle } from "../shadcn/alert";
import { Card as ShadCard, CardContent, CardDescription, CardHeader, CardTitle, CardAction } from "../shadcn/card";
import { Progress as ShadProgress } from "../shadcn/progress";
import { Skeleton } from "../shadcn/skeleton";
import { Icon, type IconName, type IconRef } from "./icons";

export { Skeleton };
export { Toaster } from "../shadcn/sonner";
export { toast } from "sonner";

export interface ProgressProps {
  /** 0..1; undefined = indeterminate. */
  value?: number;
  label?: ReactNode;
  showValue?: boolean;
  className?: string;
}

export function Progress({ value, label, showValue, className }: ProgressProps) {
  const indeterminate = value === undefined;
  const percent = indeterminate ? 0 : Math.round(Math.max(0, Math.min(1, value)) * 100);
  return (
    <div className={cn("flex w-full flex-col gap-1", className)}>
      {(label || showValue) && (
        <div className="flex items-baseline justify-between gap-2 text-xs">
          {label && <span className="font-medium">{label}</span>}
          {showValue && !indeterminate && <span className="text-muted-foreground tabular-nums">{percent}%</span>}
        </div>
      )}
      {indeterminate ? (
        <div role="progressbar" aria-label={typeof label === "string" ? label : "Progress"} aria-busy="true" className="relative h-1 w-full overflow-hidden rounded-full bg-primary/15">
          <div className="absolute inset-y-0 w-1/3 animate-indeterminate rounded-full bg-primary" />
        </div>
      ) : (
        <ShadProgress value={percent} aria-label={typeof label === "string" ? label : "Progress"} className="h-1 bg-primary/15" />
      )}
    </div>
  );
}

const SPINNER = { s: "size-3", m: "size-4", l: "size-7" } as const;

export function Spinner({ size = "m", label = "Loading", className }: { size?: keyof typeof SPINNER; label?: string; className?: string }) {
  return (
    <span role="status" aria-label={label} className={cn("inline-flex shrink-0 text-muted-foreground", className)}>
      <svg className={cn("animate-spin", SPINNER[size])} viewBox="0 0 24 24" fill="none" aria-hidden>
        <circle cx="12" cy="12" r="9" stroke="currentColor" strokeOpacity="0.25" strokeWidth="3" />
        <path d="M21 12a9 9 0 0 0-9-9" stroke="currentColor" strokeWidth="3" strokeLinecap="round" />
      </svg>
    </span>
  );
}

const BANNER = {
  info: { icon: "info", className: "border-info/25 bg-info/8 [&>svg]:text-info" },
  success: { icon: "success", className: "border-success/25 bg-success/8 [&>svg]:text-success" },
  warning: { icon: "warning", className: "border-warning/30 bg-warning/10 [&>svg]:text-warning" },
  danger: { icon: "error", className: "border-destructive/25 bg-destructive/8 [&>svg]:text-destructive" },
} as const satisfies Record<string, { icon: IconName; className: string }>;

export interface BannerProps {
  tone?: keyof typeof BANNER;
  title?: ReactNode;
  children?: ReactNode;
  actions?: ReactNode;
  onDismiss?(): void;
  className?: string;
}

export function Banner({ tone = "info", title, children, actions, onDismiss, className }: BannerProps) {
  const t = BANNER[tone];
  return (
    <Alert role={tone === "danger" ? "alert" : "status"} className={cn("px-3 py-2.5 text-foreground", t.className, className)}>
      <Icon name={t.icon} size={16} />
      {title && <AlertTitle className="line-clamp-none">{title}</AlertTitle>}
      {children && <AlertDescription className="text-foreground/80 [overflow-wrap:anywhere]">{children}</AlertDescription>}
      {(actions || onDismiss) && (
        <div className="col-start-2 mt-1.5 flex items-center gap-1.5">
          {actions}
          {onDismiss && (
            <button type="button" aria-label="Dismiss" className="ml-auto rounded-sm p-0.5 text-muted-foreground hover:bg-accent hover:text-foreground" onClick={onDismiss}>
              <Icon name="close" size={14} />
            </button>
          )}
        </div>
      )}
    </Alert>
  );
}

export interface EmptyStateProps {
  icon?: IconRef;
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  className?: string;
}

export function EmptyState({ icon, title, description, actions, className }: EmptyStateProps) {
  return (
    <div className={cn("flex h-full flex-col items-center justify-center gap-1.5 p-6 text-center", className)}>
      {icon && (
        <div className="mb-2 flex size-12 items-center justify-center rounded-full bg-muted text-muted-foreground">
          <Icon name={icon} size={22} />
        </div>
      )}
      <div className="text-[15px] font-semibold text-foreground">{title}</div>
      {description && <div className="max-w-sm text-sm text-muted-foreground">{description}</div>}
      {actions && <div className="mt-3 flex gap-2">{actions}</div>}
    </div>
  );
}

export interface CardProps {
  title?: ReactNode;
  description?: ReactNode;
  /** Rendered at the top right of the header. */
  action?: ReactNode;
  children?: ReactNode;
  className?: string;
}

export function Card({ title, description, action, children, className }: CardProps) {
  return (
    <ShadCard className={cn("gap-3 rounded-lg py-3 shadow-none", className)}>
      {(title || description || action) && (
        <CardHeader className="gap-1 px-4">
          {title && <CardTitle className="text-sm">{title}</CardTitle>}
          {description && <CardDescription className="text-xs">{description}</CardDescription>}
          {action && <CardAction>{action}</CardAction>}
        </CardHeader>
      )}
      {children && <CardContent className="px-4">{children}</CardContent>}
    </ShadCard>
  );
}
