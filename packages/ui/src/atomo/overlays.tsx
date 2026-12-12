// Overlays: Dialog (modal), Popover (anchored to an element), Tooltip.

import { Dialog as DialogPrimitive, Popover as PopoverPrimitive } from "radix-ui";
import type { ReactElement, ReactNode, RefObject } from "react";
import { cn } from "../lib/utils";
import { DialogContent, DialogDescription, DialogTitle } from "../shadcn/dialog";
import { PopoverContent } from "../shadcn/popover";
import { Tooltip as ShadTooltip, TooltipContent, TooltipProvider, TooltipTrigger } from "../shadcn/tooltip";

type Side = "top" | "bottom" | "left" | "right";
type Align = "start" | "center" | "end";

export type Placement = Side | `${Side} ${"start" | "end"}` | "left top" | "right top";

function placement(p: Placement): { side: Side; align: Align } {
  const [side, rest] = p.split(" ") as [Side, string | undefined];
  const align: Align = rest === "start" || rest === "top" ? "start" : rest === "end" ? "end" : "center";
  return { side, align };
}

/** Root provider for tooltips; the shell mounts it once around the app. */
export function UiProvider({ children }: { children: ReactNode }) {
  return (
    <TooltipProvider delayDuration={500} skipDelayDuration={300}>
      {children}
    </TooltipProvider>
  );
}

const DIALOG_SIZE = {
  small: "sm:max-w-[400px]",
  medium: "sm:max-w-[560px]",
  large: "sm:max-w-[860px] h-[min(680px,calc(100%-3rem))]",
  full: "sm:max-w-[calc(100%-3rem)] h-[calc(100%-3rem)]",
} as const;

export interface DialogProps {
  title?: ReactNode;
  description?: ReactNode;
  isOpen?: boolean;
  onClose(): void;
  children?: ReactNode;
  /** Footer buttons, right aligned. */
  actions?: ReactNode;
  size?: keyof typeof DIALOG_SIZE;
  /** Close on a click outside (Escape always closes). */
  isDismissable?: boolean;
  role?: "dialog" | "alertdialog";
  /** `top` anchors the dialog near the top of the window, like a command palette. */
  placement?: "center" | "top";
  "aria-label"?: string;
  className?: string;
  bodyClassName?: string;
}

export function Dialog({
  title,
  description,
  isOpen = true,
  onClose,
  children,
  actions,
  size = "medium",
  isDismissable = true,
  role = "dialog",
  placement: where = "center",
  className,
  bodyClassName,
  ...rest
}: DialogProps) {
  return (
    <DialogPrimitive.Root open={isOpen} onOpenChange={(open) => !open && onClose()}>
      <DialogContent
        role={role}
        showCloseButton={false}
        aria-label={title ? undefined : rest["aria-label"]}
        {...(description ? {} : { "aria-describedby": undefined })}
        onInteractOutside={(e) => !isDismissable && e.preventDefault()}
        className={cn(
          "flex max-h-[calc(100%-3rem)] flex-col gap-0 overflow-hidden rounded-xl p-0 shadow-2xl",
          DIALOG_SIZE[size],
          where === "top" && "top-[12vh] translate-y-0 data-[state=open]:slide-in-from-top-2",
          className,
        )}
      >
        {title ? (
          <div className="flex flex-col gap-1 px-5 pt-4 pb-2">
            <DialogTitle className="text-[15px] leading-snug">{title}</DialogTitle>
            {description && <DialogDescription>{description}</DialogDescription>}
          </div>
        ) : (
          <DialogTitle className="sr-only">{rest["aria-label"] ?? "Dialog"}</DialogTitle>
        )}
        <div className={cn("flex min-h-0 flex-1 flex-col gap-3 overflow-auto px-5 pt-2 pb-4", !title && "pt-4", bodyClassName)}>{children}</div>
        {actions && <div className="flex shrink-0 justify-end gap-2 border-t bg-muted/40 px-5 py-3">{actions}</div>}
      </DialogContent>
    </DialogPrimitive.Root>
  );
}

export interface PopoverProps {
  triggerRef: RefObject<Element | null>;
  isOpen: boolean;
  onOpenChange(open: boolean): void;
  placement?: Placement;
  children?: ReactNode;
  className?: string;
}

/** Content anchored to an existing element (no trigger of its own). */
export function Popover({ triggerRef, isOpen, onOpenChange, placement: p = "bottom start", children, className }: PopoverProps) {
  const { side, align } = placement(p);
  return (
    <PopoverPrimitive.Root open={isOpen} onOpenChange={onOpenChange}>
      <PopoverPrimitive.Anchor virtualRef={triggerRef as RefObject<Element>} />
      <PopoverContent side={side} align={align} className={cn("w-auto min-w-40 p-2", className)}>
        {children}
      </PopoverContent>
    </PopoverPrimitive.Root>
  );
}

export interface TooltipProps {
  content: ReactNode;
  /** One element that accepts a ref and pointer/focus handlers (a button). */
  children: ReactElement;
  placement?: Side;
  delay?: number;
}

export function Tooltip({ content, children, placement: side = "bottom", delay }: TooltipProps) {
  return (
    <ShadTooltip delayDuration={delay}>
      <TooltipTrigger asChild>{children}</TooltipTrigger>
      <TooltipContent side={side} sideOffset={6} className="px-2 py-1">
        {content}
      </TooltipContent>
    </ShadTooltip>
  );
}
