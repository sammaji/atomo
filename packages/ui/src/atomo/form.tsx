// JSON Schema forms: command arguments, settings pages, mount dialogs.

import { useState, type FormEvent, type ReactNode } from "react";
import { cn } from "../lib/utils";
import { Button, Select, Slider, Switch, TextField } from "./inputs";
import { labelOf, primaryType, validateAgainstSchema, type JsonSchema } from "./schema";

export interface FormFieldProps {
  name: string;
  schema: JsonSchema;
  value: unknown;
  onChange(value: unknown): void;
  error?: string;
  required?: boolean;
  /** Label override (defaults to `schema.title` or the name). */
  label?: string;
  autoFocus?: boolean;
  /** All form errors by path; nested fields read theirs (`name.child`). */
  errors?: Record<string, string>;
  /** Shown next to the label, e.g. a "modified" marker or a reset button. */
  accessory?: ReactNode;
  /** `row`: label and description on the left, the control on the right (settings pages). */
  layout?: "stacked" | "row";
}

function Described({ title, description, error, accessory, layout, children }: { title: ReactNode; description?: string; error?: string; accessory?: ReactNode; layout: "stacked" | "row"; children: ReactNode }) {
  if (layout === "row") {
    return (
      <div className="flex items-start justify-between gap-6 py-2.5">
        <div className="flex min-w-0 flex-col gap-0.5">
          <div className="flex items-center gap-2 text-sm font-medium">
            {title}
            {accessory}
          </div>
          {description && <p className="m-0 text-xs text-muted-foreground">{description}</p>}
          {error && (
            <p className="m-0 text-xs text-destructive" role="alert">
              {error}
            </p>
          )}
        </div>
        <div className="flex shrink-0 items-center">{children}</div>
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1">
      {children}
      {description && <p className="m-0 text-xs text-muted-foreground">{description}</p>}
      {error && (
        <p className="m-0 text-xs text-destructive" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

/** One field for one schema property. */
export function FormField({ name, schema, value, onChange, error, required, label, autoFocus, errors, accessory, layout = "stacked" }: FormFieldProps) {
  const title = label ?? labelOf(name, schema);
  const description = schema.description ?? schema.markdownDescription;
  const type = primaryType(schema);
  const [draft, setDraft] = useState<string | null>(null);
  const row = layout === "row";

  if (schema.enum) {
    const options = schema.enum;
    const items = options.map((e, i) => ({ id: String(i), label: String(e), description: schema.enumDescriptions?.[i] }));
    const idx = options.findIndex((e) => e === value);
    const select = (
      <Select
        label={row ? undefined : title}
        aria-label={title}
        items={items}
        selectedKey={idx >= 0 ? String(idx) : null}
        onSelectionChange={(id) => onChange(options[Number(id)])}
        className={row ? "w-56" : undefined}
      />
    );
    return (
      <Described title={title} description={description} error={error} accessory={accessory} layout={layout}>
        {select}
      </Described>
    );
  }
  if (type === "boolean") {
    const toggle = (
      <Switch isSelected={value === true} onChange={onChange} aria-label={row ? title : undefined}>
        {row ? undefined : title}
      </Switch>
    );
    return (
      <Described title={title} description={description} error={error} accessory={accessory} layout={layout}>
        {toggle}
      </Described>
    );
  }
  if (type === "number" || type === "integer") {
    const { minimum: min, maximum: max } = schema;
    if (min !== undefined && max !== undefined && max > min && max - min <= 1000) {
      return (
        <Described title={title} description={description} error={error} accessory={accessory} layout={layout}>
          <Slider
            label={row ? undefined : title}
            aria-label={title}
            showValue
            minValue={min}
            maxValue={max}
            step={type === "integer" ? 1 : (max - min) / 100}
            value={typeof value === "number" ? value : min}
            onChange={onChange}
            className={row ? "w-56" : undefined}
          />
        </Described>
      );
    }
    const text = draft ?? (typeof value === "number" ? String(value) : "");
    return (
      <Described title={title} description={row ? description : undefined} error={row ? error : undefined} accessory={accessory} layout={layout}>
        <TextField
          label={row ? undefined : title}
          aria-label={title}
          type="number"
          isRequired={required}
          value={text}
          autoFocus={autoFocus}
          description={row ? undefined : description}
          errorMessage={row ? undefined : error}
          isInvalid={!!error}
          className={row ? "w-40" : undefined}
          onChange={(t) => {
            setDraft(t);
            if (t.trim() === "") onChange(undefined);
            else {
              const n = Number(t);
              onChange(Number.isNaN(n) ? t : n);
            }
          }}
          onBlur={() => setDraft(null)}
        />
      </Described>
    );
  }
  if (type === "array") {
    const list = Array.isArray(value) ? value.map(String) : [];
    const text = draft ?? list.join(", ");
    return (
      <Described title={title} description={row ? (description ?? "Comma-separated") : undefined} error={row ? error : undefined} accessory={accessory} layout={layout}>
        <TextField
          label={row ? undefined : title}
          aria-label={title}
          isRequired={required}
          value={text}
          autoFocus={autoFocus}
          description={row ? undefined : (description ?? "Comma-separated")}
          errorMessage={row ? undefined : error}
          isInvalid={!!error}
          className={row ? "w-64" : undefined}
          onChange={(t) => {
            setDraft(t);
            onChange(
              t
                .split(",")
                .map((s) => s.trim())
                .filter(Boolean),
            );
          }}
          onBlur={() => setDraft(null)}
        />
      </Described>
    );
  }
  if (type === "object" && schema.properties) {
    const obj = value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {};
    const req = new Set(schema.required ?? []);
    return (
      <fieldset className="m-0 flex flex-col gap-3 rounded-lg border px-3 pt-1 pb-3">
        <legend className="flex items-center gap-2 px-1 text-sm font-medium">
          {title}
          {accessory}
        </legend>
        {description && <p className="m-0 text-xs text-muted-foreground">{description}</p>}
        {Object.entries(schema.properties).map(([k, prop]) => (
          <FormField
            key={k}
            name={`${name}.${k}`}
            schema={prop}
            value={obj[k]}
            required={req.has(k)}
            error={errors?.[`${name}.${k}`]}
            errors={errors}
            onChange={(v) => onChange({ ...obj, [k]: v })}
          />
        ))}
        {error && (
          <p className="m-0 text-xs text-destructive" role="alert">
            {error}
          </p>
        )}
      </fieldset>
    );
  }
  if (type === undefined || type === "string") {
    return (
      <Described title={title} description={row ? description : undefined} error={row ? error : undefined} accessory={accessory} layout={layout}>
        <TextField
          label={row ? undefined : title}
          aria-label={title}
          isRequired={required}
          value={typeof value === "string" ? value : value === undefined || value === null ? "" : String(value)}
          autoFocus={autoFocus}
          mono={schema.format === "uri" || schema.format === "path"}
          description={row ? undefined : description}
          errorMessage={row ? undefined : error}
          isInvalid={!!error}
          className={row ? "w-64" : undefined}
          onChange={(t) => onChange(t)}
        />
      </Described>
    );
  }
  return (
    <Described title={title} description={`Edit "${name}" in settings.json: this form cannot edit ${String(type)} values.`} accessory={accessory} layout={layout}>
      {null}
    </Described>
  );
}

export interface FormProps {
  schema: JsonSchema;
  value: Record<string, unknown>;
  onChange(value: Record<string, unknown>): void;
  onSubmit?(value: Record<string, unknown>): void;
  submitLabel?: string;
  onCancel?(): void;
  cancelLabel?: string;
  /** External errors (e.g. from the kernel), merged with validation errors. */
  errors?: Record<string, string>;
  autoFocus?: boolean;
  compact?: boolean;
  className?: string;
}

export function Form({ schema, value, onChange, onSubmit, submitLabel = "OK", onCancel, cancelLabel = "Cancel", errors, autoFocus, compact, className }: FormProps) {
  const [shown, setShown] = useState<Record<string, string>>({});
  const all = { ...shown, ...errors };
  const required = new Set(schema.required ?? []);
  const submit = (e: FormEvent) => {
    e.preventDefault();
    const errs = validateAgainstSchema(schema, value);
    setShown(errs);
    if (Object.keys(errs).length === 0) onSubmit?.(value);
  };
  return (
    <form className={cn("flex flex-col", compact ? "gap-2" : "gap-3.5", className)} onSubmit={submit} noValidate>
      {Object.entries(schema.properties ?? {}).map(([key, prop], i) => (
        <FormField
          key={key}
          name={key}
          schema={prop}
          value={value[key]}
          required={required.has(key)}
          error={all[key]}
          errors={all}
          autoFocus={autoFocus && i === 0}
          onChange={(v) => {
            const next = { ...value };
            if (v === undefined) delete next[key];
            else next[key] = v;
            if (shown[key]) setShown(({ [key]: _removed, ...rest }) => rest);
            onChange(next);
          }}
        />
      ))}
      {(onSubmit || onCancel) && (
        <div className="mt-1 flex justify-end gap-2">
          {onCancel && <Button onPress={onCancel}>{cancelLabel}</Button>}
          {onSubmit && (
            <Button variant="primary" type="submit">
              {submitLabel}
            </Button>
          )}
        </div>
      )}
    </form>
  );
}
