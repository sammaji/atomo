// Data-driven menus: Menu (opened from a trigger), MenuButton, and
// ContextMenu (opened at a point). Entries are plain data the host computes
// when the menu opens.

import { DropdownMenu as MenuPrimitive } from "radix-ui";
import type { ReactElement, ReactNode } from "react";
import { cn } from "../lib/utils";
import { Button as ShadButton } from "../shadcn/button";
import {
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuShortcut,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
} from "../shadcn/dropdown-menu";
import { Icon, type IconRef } from "./icons";

export interface MenuItemData {
  type?: "item";
  id: string;
  label: string;
  icon?: IconRef;
  shortcut?: string;
  disabled?: boolean;
  checked?: boolean;
  danger?: boolean;
  /** Contributing plugin; shown on hover ("From …"). */
  attribution?: string;
  /** Submenu entries. */
  children?: MenuEntry[];
}

export type MenuEntry = MenuItemData | { type: "separator"; id: string } | { type: "section"; id: string; title?: string; items: MenuEntry[] };

function MenuEntries({ entries, onAction }: { entries: readonly MenuEntry[]; onAction(id: string): void }) {
  return (
    <>
      {entries.map((e) => {
        if (e.type === "separator") return <DropdownMenuSeparator key={e.id} />;
        if (e.type === "section") {
          return (
            <MenuPrimitive.Group key={e.id}>
              {e.title && <DropdownMenuLabel>{e.title}</DropdownMenuLabel>}
              <MenuEntries entries={e.items} onAction={onAction} />
            </MenuPrimitive.Group>
          );
        }
        const title = e.attribution ? `From ${e.attribution}` : undefined;
        const icon = e.icon ? <Icon name={e.icon} size={15} /> : <span className="size-[15px] shrink-0" aria-hidden />;
        if (e.children) {
          return (
            <DropdownMenuSub key={e.id}>
              <DropdownMenuSubTrigger disabled={e.disabled} title={title}>
                {icon}
                <span className="truncate">{e.label}</span>
              </DropdownMenuSubTrigger>
              <DropdownMenuSubContent className="min-w-48">
                <MenuEntries entries={e.children} onAction={onAction} />
              </DropdownMenuSubContent>
            </DropdownMenuSub>
          );
        }
        if (e.checked !== undefined) {
          return (
            <DropdownMenuCheckboxItem key={e.id} checked={e.checked} disabled={e.disabled} title={title} onSelect={() => onAction(e.id)}>
              <span className="flex-1 truncate">{e.label}</span>
              {e.shortcut && <DropdownMenuShortcut>{e.shortcut}</DropdownMenuShortcut>}
            </DropdownMenuCheckboxItem>
          );
        }
        return (
          <DropdownMenuItem key={e.id} disabled={e.disabled} variant={e.danger ? "destructive" : "default"} title={title} onSelect={() => onAction(e.id)}>
            {icon}
            <span className="flex-1 truncate pr-4">{e.label}</span>
            {e.shortcut && <DropdownMenuShortcut>{e.shortcut}</DropdownMenuShortcut>}
          </DropdownMenuItem>
        );
      })}
    </>
  );
}

export interface MenuProps {
  items: readonly MenuEntry[];
  onAction(id: string): void;
  /** The element that opens the menu (a button). */
  trigger: ReactElement;
  align?: "start" | "center" | "end";
  side?: "top" | "bottom" | "left" | "right";
  "aria-label"?: string;
  className?: string;
}

export function Menu({ items, onAction, trigger, align = "start", side = "bottom", className, ...rest }: MenuProps) {
  return (
    <MenuPrimitive.Root>
      <MenuPrimitive.Trigger asChild>{trigger}</MenuPrimitive.Trigger>
      <DropdownMenuContent align={align} side={side} aria-label={rest["aria-label"]} className={cn("min-w-52", className)}>
        <MenuEntries entries={items} onAction={onAction} />
      </DropdownMenuContent>
    </MenuPrimitive.Root>
  );
}

export interface MenuButtonProps {
  items: readonly MenuEntry[];
  onAction(id: string): void;
  label: string;
  icon?: IconRef;
  /** Trigger content; defaults to an icon button. */
  children?: ReactNode;
  placement?: "bottom start" | "bottom end" | "top start" | "top end";
  className?: string;
}

export function MenuButton({ items, onAction, label, icon = "more", children, placement = "bottom start", className }: MenuButtonProps) {
  const [side, align] = placement.split(" ") as ["top" | "bottom", "start" | "end"];
  const trigger = (
    <ShadButton variant="ghost" size={children ? "sm" : "icon"} aria-label={label} title={children ? undefined : label} className={cn("text-muted-foreground hover:text-foreground", className)}>
      {children ?? <Icon name={icon} size={16} />}
    </ShadButton>
  );
  return <Menu items={items} onAction={onAction} trigger={trigger} side={side} align={align} aria-label={label} />;
}

export interface ContextMenuProps {
  items: readonly MenuEntry[];
  onAction(id: string): void;
  position: { x: number; y: number } | null;
  onClose(): void;
  "aria-label"?: string;
}

/** A menu opened at a point (right click). Closes on action, Escape or a click elsewhere. */
export function ContextMenu({ items, onAction, position, onClose, ...rest }: ContextMenuProps) {
  if (!position) return null;
  return (
    <MenuPrimitive.Root
      key={`${position.x},${position.y}`}
      open
      modal={false}
      onOpenChange={(open) => !open && onClose()}
    >
      <MenuPrimitive.Trigger asChild>
        <span aria-hidden className="pointer-events-none fixed size-0" style={{ left: position.x, top: position.y }} />
      </MenuPrimitive.Trigger>
      <DropdownMenuContent
        side="bottom"
        align="start"
        sideOffset={2}
        collisionPadding={8}
        aria-label={rest["aria-label"] ?? "Context menu"}
        className="min-w-56"
        onCloseAutoFocus={(e) => e.preventDefault()}
      >
        <MenuEntries
          entries={items}
          onAction={(id) => {
            // Close (restoring focus) before acting: an action may move focus itself, e.g. into an inline rename.
            onClose();
            onAction(id);
          }}
        />
      </DropdownMenuContent>
    </MenuPrimitive.Root>
  );
}
