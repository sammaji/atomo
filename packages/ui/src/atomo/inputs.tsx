// Inputs: Button, IconButton, TextField, SearchField, Select, Checkbox,
// Switch, Slider, SegmentedControl.

import { useId, type FocusEvent, type KeyboardEvent, type ReactNode, type Ref } from "react";
import { cn } from "../lib/utils";
import { Button as ShadButton } from "../shadcn/button";
import { Checkbox as ShadCheckbox } from "../shadcn/checkbox";
import { Input } from "../shadcn/input";
import { Label } from "../shadcn/label";
import { Select as ShadSelect, SelectContent, SelectItem as ShadSelectItem, SelectTrigger, SelectValue } from "../shadcn/select";
import { Slider as ShadSlider } from "../shadcn/slider";
import { Switch as ShadSwitch } from "../shadcn/switch";
import { ToggleGroup, ToggleGroupItem } from "../shadcn/toggle-group";
import { Icon, type IconRef } from "./icons";
import { Tooltip } from "./overlays";

const BUTTON_VARIANT = { primary: "default", secondary: "outline", ghost: "ghost", danger: "destructive", link: "link" } as const;

export interface ButtonProps {
  variant?: keyof typeof BUTTON_VARIANT;
  size?: "s" | "m";
  icon?: IconRef;
  onPress?: () => void;
  isDisabled?: boolean;
  autoFocus?: boolean;
  type?: "button" | "submit";
  title?: string;
  "aria-label"?: string;
  children?: ReactNode;
  className?: string;
}

export function Button({ variant = "secondary", size = "m", icon, onPress, isDisabled, autoFocus, type = "button", title, children, className, ...rest }: ButtonProps) {
  return (
    <ShadButton
      variant={BUTTON_VARIANT[variant]}
      size={size === "s" ? "sm" : "default"}
      type={type}
      disabled={isDisabled}
      autoFocus={autoFocus}
      title={title}
      aria-label={rest["aria-label"]}
      className={className}
      onClick={onPress}
    >
      {icon && <Icon name={icon} size={size === "s" ? 14 : 15} />}
      {children}
    </ShadButton>
  );
}

export interface IconButtonProps {
  icon: IconRef;
  label: string;
  onPress?: () => void;
  isDisabled?: boolean;
  /** A toggle's state (`aria-pressed`). */
  isSelected?: boolean;
  size?: "s" | "m";
  variant?: "ghost" | "secondary";
  tooltip?: boolean;
  className?: string;
}

export function IconButton({ icon, label, onPress, isDisabled, isSelected, size = "m", variant = "ghost", tooltip = true, className }: IconButtonProps) {
  const button = (
    <ShadButton
      variant={variant === "secondary" ? "outline" : "ghost"}
      size={size === "s" ? "icon-sm" : "icon"}
      disabled={isDisabled}
      aria-label={label}
      aria-pressed={isSelected}
      className={cn("text-muted-foreground hover:text-foreground aria-pressed:bg-accent aria-pressed:text-foreground", className)}
      onClick={onPress}
    >
      <Icon name={icon} size={size === "s" ? 14 : 16} />
    </ShadButton>
  );
  return tooltip ? <Tooltip content={label}>{button}</Tooltip> : button;
}

function FieldText({ id, description, error }: { id: string; description?: ReactNode; error?: ReactNode }) {
  return (
    <>
      {description && (
        <p id={`${id}-description`} className="m-0 text-xs text-muted-foreground">
          {description}
        </p>
      )}
      {error && (
        <p id={`${id}-error`} className="m-0 text-xs text-destructive" role="alert">
          {error}
        </p>
      )}
    </>
  );
}

export interface TextFieldProps {
  label?: ReactNode;
  value?: string;
  defaultValue?: string;
  onChange?(value: string): void;
  placeholder?: string;
  description?: ReactNode;
  errorMessage?: ReactNode;
  isInvalid?: boolean;
  isDisabled?: boolean;
  isReadOnly?: boolean;
  isRequired?: boolean;
  autoFocus?: boolean;
  type?: string;
  onKeyDown?(e: KeyboardEvent<HTMLInputElement>): void;
  onBlur?(e: FocusEvent<HTMLInputElement>): void;
  onFocus?(e: FocusEvent<HTMLInputElement>): void;
  inputRef?: Ref<HTMLInputElement>;
  "aria-label"?: string;
  className?: string;
  mono?: boolean;
  name?: string;
}

export function TextField(props: TextFieldProps) {
  const id = useId();
  const invalid = props.isInvalid ?? (props.errorMessage !== undefined && props.errorMessage !== null && props.errorMessage !== "");
  const described = [props.description && `${id}-description`, invalid && props.errorMessage && `${id}-error`].filter(Boolean).join(" ") || undefined;
  return (
    <div className={cn("flex min-w-0 flex-col gap-1.5", props.className)}>
      {props.label && (
        <Label htmlFor={id} className="text-xs">
          {props.label}
          {props.isRequired && <span className="text-destructive" aria-hidden>*</span>}
        </Label>
      )}
      <Input
        id={id}
        ref={props.inputRef}
        name={props.name}
        type={props.type ?? "text"}
        value={props.value}
        defaultValue={props.defaultValue}
        placeholder={props.placeholder}
        disabled={props.isDisabled}
        readOnly={props.isReadOnly}
        required={props.isRequired}
        autoFocus={props.autoFocus}
        spellCheck={false}
        autoComplete="off"
        aria-label={props["aria-label"]}
        aria-invalid={invalid || undefined}
        aria-describedby={described}
        className={cn(props.mono && "font-mono text-xs", props.type === "number" && "tabular-nums")}
        onChange={(e) => props.onChange?.(e.currentTarget.value)}
        onKeyDown={props.onKeyDown}
        onBlur={props.onBlur}
        onFocus={props.onFocus}
      />
      <FieldText id={id} description={props.description} error={invalid ? props.errorMessage : undefined} />
    </div>
  );
}

export interface SearchFieldProps {
  value?: string;
  onChange?(value: string): void;
  placeholder?: string;
  onSubmit?(value: string): void;
  onClear?(): void;
  autoFocus?: boolean;
  inputRef?: Ref<HTMLInputElement>;
  onKeyDown?(e: KeyboardEvent<HTMLInputElement>): void;
  "aria-label"?: string;
  className?: string;
}

export function SearchField(props: SearchFieldProps) {
  const value = props.value ?? "";
  const clear = () => {
    props.onChange?.("");
    props.onClear?.();
  };
  return (
    <div className={cn("relative flex min-w-0 items-center", props.className)}>
      <Icon name="search" size={14} className="pointer-events-none absolute left-2 text-muted-foreground" />
      <Input
        ref={props.inputRef}
        type="search"
        value={value}
        placeholder={props.placeholder}
        autoFocus={props.autoFocus}
        spellCheck={false}
        autoComplete="off"
        aria-label={props["aria-label"] ?? props.placeholder ?? "Search"}
        className="pr-7 pl-7 [&::-webkit-search-cancel-button]:hidden"
        onChange={(e) => props.onChange?.(e.currentTarget.value)}
        onKeyDown={(e) => {
          props.onKeyDown?.(e);
          if (e.defaultPrevented) return;
          if (e.key === "Enter") props.onSubmit?.(value);
          else if (e.key === "Escape" && value) {
            e.preventDefault();
            clear();
          }
        }}
      />
      {value && (
        <button
          type="button"
          aria-label="Clear"
          className="absolute right-1.5 flex size-4 items-center justify-center rounded-full bg-muted-foreground/30 text-background hover:bg-muted-foreground/50"
          onMouseDown={(e) => e.preventDefault()}
          onClick={clear}
        >
          <Icon name="close" size={10} strokeWidth={3} />
        </button>
      )}
    </div>
  );
}

export interface SelectItem {
  id: string;
  label: string;
  description?: string;
}

export interface SelectProps {
  label?: ReactNode;
  items: ReadonlyArray<SelectItem>;
  selectedKey: string | null;
  onSelectionChange(id: string): void;
  placeholder?: string;
  description?: ReactNode;
  errorMessage?: ReactNode;
  "aria-label"?: string;
  isDisabled?: boolean;
  size?: "s" | "m";
  className?: string;
}

// Radix reserves the empty string for "no value".
const EMPTY_KEY = "\u0000empty";
const toRadix = (id: string) => (id === "" ? EMPTY_KEY : id);
const fromRadix = (v: string) => (v === EMPTY_KEY ? "" : v);

export function Select({ label, items, selectedKey, onSelectionChange, placeholder, description, errorMessage, isDisabled, size = "m", className, ...rest }: SelectProps) {
  const id = useId();
  const selected = selectedKey === null ? undefined : toRadix(selectedKey);
  return (
    <div className={cn("flex min-w-0 flex-col gap-1.5", className)}>
      {label && (
        <Label htmlFor={id} className="text-xs">
          {label}
        </Label>
      )}
      <ShadSelect value={selected ?? ""} onValueChange={(v) => onSelectionChange(fromRadix(v))} disabled={isDisabled}>
        <SelectTrigger id={id} size={size === "s" ? "sm" : "default"} aria-label={rest["aria-label"]} aria-invalid={errorMessage ? true : undefined} className="min-w-32 bg-background">
          <SelectValue placeholder={placeholder ?? "Choose…"} />
        </SelectTrigger>
        <SelectContent position="popper" className="max-h-80">
          {items.map((item) => (
            <ShadSelectItem key={item.id} value={toRadix(item.id)} textValue={item.label}>
              <span className="flex min-w-0 flex-col">
                <span className="truncate">{item.label}</span>
                {item.description && <span className="truncate text-xs text-muted-foreground">{item.description}</span>}
              </span>
            </ShadSelectItem>
          ))}
        </SelectContent>
      </ShadSelect>
      <FieldText id={id} description={description} error={errorMessage} />
    </div>
  );
}

export interface CheckboxProps {
  isSelected?: boolean;
  onChange?(selected: boolean): void;
  isIndeterminate?: boolean;
  isDisabled?: boolean;
  children?: ReactNode;
  "aria-label"?: string;
  className?: string;
}

export function Checkbox({ isSelected, onChange, isIndeterminate, isDisabled, children, className, ...rest }: CheckboxProps) {
  const id = useId();
  return (
    <div className={cn("inline-flex items-center gap-2", className)}>
      <ShadCheckbox
        id={id}
        checked={isIndeterminate ? "indeterminate" : (isSelected ?? false)}
        onCheckedChange={(v) => onChange?.(v === true)}
        disabled={isDisabled}
        aria-label={rest["aria-label"]}
      />
      {children && (
        <Label htmlFor={id} className="font-normal">
          {children}
        </Label>
      )}
    </div>
  );
}

export interface SwitchProps {
  isSelected?: boolean;
  onChange?(selected: boolean): void;
  isDisabled?: boolean;
  children?: ReactNode;
  "aria-label"?: string;
  className?: string;
}

export function Switch({ isSelected, onChange, isDisabled, children, className, ...rest }: SwitchProps) {
  const id = useId();
  return (
    <div className={cn("inline-flex items-center gap-2", className)}>
      <ShadSwitch id={id} checked={isSelected ?? false} onCheckedChange={onChange} disabled={isDisabled} aria-label={rest["aria-label"]} />
      {children && (
        <Label htmlFor={id} className="font-normal">
          {children}
        </Label>
      )}
    </div>
  );
}

export interface SliderProps {
  label?: ReactNode;
  value?: number;
  onChange?(value: number): void;
  minValue?: number;
  maxValue?: number;
  step?: number;
  "aria-label"?: string;
  showValue?: boolean;
  /** Formats the shown value. */
  format?(value: number): string;
  className?: string;
}

export function Slider({ label, value, onChange, minValue = 0, maxValue = 100, step = 1, showValue, format, className, ...rest }: SliderProps) {
  const id = useId();
  const current = value ?? minValue;
  return (
    <div className={cn("flex min-w-32 flex-col gap-2", className)}>
      {(label || showValue) && (
        <div className="flex items-baseline justify-between gap-2">
          {label && (
            <Label htmlFor={id} className="text-xs">
              {label}
            </Label>
          )}
          {showValue && <span className="text-xs text-muted-foreground tabular-nums">{format ? format(current) : current}</span>}
        </div>
      )}
      <ShadSlider
        id={id}
        value={[current]}
        min={minValue}
        max={maxValue}
        step={step}
        aria-label={rest["aria-label"] ?? (typeof label === "string" ? label : undefined)}
        onValueChange={(v) => v[0] !== undefined && onChange?.(v[0])}
      />
    </div>
  );
}

export interface SegmentedControlProps {
  items: ReadonlyArray<{ id: string; label: string; icon?: IconRef }>;
  selectedKey: string | null;
  onSelectionChange(id: string): void;
  /** Show only icons (labels become tooltips). */
  iconOnly?: boolean;
  "aria-label": string;
  className?: string;
}

/** A row of mutually exclusive toggles (view modes, sort direction). */
export function SegmentedControl({ items, selectedKey, onSelectionChange, iconOnly, className, ...rest }: SegmentedControlProps) {
  return (
    <ToggleGroup
      type="single"
      size="sm"
      value={selectedKey ?? ""}
      onValueChange={(v) => v && onSelectionChange(v)}
      aria-label={rest["aria-label"]}
      className={cn("gap-0.5 rounded-md bg-muted p-0.5", className)}
    >
      {items.map((item) => {
        const toggle = (
          <ToggleGroupItem
            key={item.id}
            value={item.id}
            aria-label={item.label}
            className="h-6 rounded-[5px] px-2 text-muted-foreground data-[state=on]:bg-background data-[state=on]:text-foreground data-[state=on]:shadow-xs"
          >
            {item.icon && <Icon name={item.icon} size={14} />}
            {!iconOnly && item.label}
          </ToggleGroupItem>
        );
        return iconOnly ? (
          <Tooltip key={item.id} content={item.label}>
            {toggle}
          </Tooltip>
        ) : (
          toggle
        );
      })}
    </ToggleGroup>
  );
}
