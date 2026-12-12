// Built-in host dialogs behind `ctx.ui` (confirm, prompt, quick pick, schema
// form). Rendered by the overlay layer; plugins never draw these themselves.

import { useEffect, useMemo, useRef, useState } from "react";
import {
  Button,
  Command,
  CommandEmpty,
  CommandInput,
  CommandItem,
  CommandList,
  Dialog,
  Form,
  Icon,
  Spinner,
  Text,
  TextField,
  defaultsFromSchema,
  isIconName,
  validateAgainstSchema,
  type JsonSchema,
} from "@atomo/ui";
import { fuzzyScore, type ConfirmOptions, type OverlayProps, type PromptOptions, type QuickPickItem } from "@atomo/sdk";

export function ConfirmDialog({ close, options, resolve }: OverlayProps & { options: ConfirmOptions; resolve(v: boolean): void }) {
  const done = (v: boolean) => {
    resolve(v);
    close();
  };
  return (
    <Dialog
      title={options.title}
      description={options.message}
      role="alertdialog"
      size="small"
      onClose={() => done(false)}
      actions={
        <>
          <Button variant="secondary" onPress={() => done(false)}>
            {options.cancelLabel ?? "Cancel"}
          </Button>
          <Button variant={options.destructive ? "danger" : "primary"} autoFocus onPress={() => done(true)}>
            {options.confirmLabel ?? "OK"}
          </Button>
        </>
      }
    />
  );
}

export function PromptDialog({ close, options, resolve }: OverlayProps & { options: PromptOptions; resolve(v: string | undefined): void }) {
  const [value, setValue] = useState(options.value ?? "");
  const [touched, setTouched] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const error = touched ? (options.validate?.(value) ?? null) : null;
  useEffect(() => {
    const el = input.current;
    if (!el) return;
    el.focus();
    const sel = options.selection ?? [0, el.value.length];
    el.setSelectionRange(sel[0], sel[1]);
    // Only on mount: later the user owns the selection.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const submit = () => {
    setTouched(true);
    if (options.validate?.(value)) return;
    resolve(value);
    close();
  };
  const cancel = () => {
    resolve(undefined);
    close();
  };
  return (
    <Dialog
      title={options.title}
      description={options.message}
      size="small"
      onClose={cancel}
      actions={
        <>
          <Button variant="secondary" onPress={cancel}>
            Cancel
          </Button>
          <Button variant="primary" onPress={submit}>
            OK
          </Button>
        </>
      }
    >
      <TextField
        aria-label={options.title}
        value={value}
        placeholder={options.placeholder}
        inputRef={input}
        isInvalid={!!error}
        errorMessage={error ?? undefined}
        onChange={(v) => {
          setValue(v);
          setTouched(true);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            submit();
          }
        }}
      />
    </Dialog>
  );
}

const QUICK_PICK_SHOWN = 200;

export function QuickPickDialog({
  close,
  items: source,
  placeholder,
  title,
  resolve,
}: OverlayProps & { items: readonly QuickPickItem[] | Promise<readonly QuickPickItem[]>; placeholder?: string; title?: string; resolve(v: QuickPickItem | undefined): void }) {
  const [items, setItems] = useState<readonly QuickPickItem[] | null>(Array.isArray(source) ? source : null);
  const [query, setQuery] = useState("");
  useEffect(() => {
    if (!Array.isArray(source)) void Promise.resolve(source).then(setItems, () => setItems([]));
  }, [source]);
  const filtered = useMemo(() => {
    if (!items) return [];
    if (!query) return items.slice(0, QUICK_PICK_SHOWN);
    return items
      .flatMap((it) => {
        const s = fuzzyScore(query, it.label);
        return s ? [{ it, score: s.score }] : [];
      })
      .sort((a, b) => b.score - a.score)
      .slice(0, QUICK_PICK_SHOWN)
      .map((x) => x.it);
  }, [items, query]);
  const pick = (it: QuickPickItem | undefined) => {
    resolve(it);
    close();
  };
  return (
    <Dialog aria-label={title ?? placeholder ?? "Pick an item"} size="medium" placement="top" onClose={() => pick(undefined)} bodyClassName="p-0 pt-0">
      {/* Filtering is ours (fuzzy, ranked); cmdk only handles keyboard and focus. */}
      <Command shouldFilter={false} className="rounded-none bg-transparent">
        {title && <div className="px-3 pt-3 text-xs font-medium text-muted-foreground">{title}</div>}
        <CommandInput autoFocus placeholder={placeholder ?? "Type to filter"} value={query} onValueChange={setQuery} />
        <CommandList className="max-h-[50vh]">
          {items === null ? (
            <div className="flex items-center justify-center gap-2 py-6 text-sm text-muted-foreground">
              <Spinner size="s" /> Loading…
            </div>
          ) : (
            <CommandEmpty>No matches</CommandEmpty>
          )}
          {filtered.map((it) => (
            <CommandItem key={it.id} value={it.id} onSelect={() => pick(it)} className="gap-2.5">
              {it.icon && isIconName(it.icon) && <Icon name={it.icon} size={16} />}
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="truncate">{it.label}</span>
                {it.detail && <span className="truncate text-xs text-muted-foreground">{it.detail}</span>}
              </span>
              {it.description && <span className="shrink-0 text-xs text-muted-foreground">{it.description}</span>}
            </CommandItem>
          ))}
        </CommandList>
      </Command>
    </Dialog>
  );
}

export function FormDialog({
  close,
  schema,
  title,
  description,
  initial,
  submitLabel,
  resolve,
}: OverlayProps & { schema: JsonSchema; title: string; description?: string; initial?: Record<string, unknown>; submitLabel?: string; resolve(v: Record<string, unknown> | undefined): void }) {
  const [value, setValue] = useState<Record<string, unknown>>(() => ({ ...defaultsFromSchema(schema), ...(initial ?? {}) }));
  const [errors, setErrors] = useState<Record<string, string>>({});
  const cancel = () => {
    resolve(undefined);
    close();
  };
  return (
    <Dialog title={title} description={description} size="medium" onClose={cancel}>
      {schema.description && <Text tone="muted">{schema.description}</Text>}
      <Form
        schema={schema}
        value={value}
        onChange={setValue}
        errors={errors}
        autoFocus
        submitLabel={submitLabel ?? "OK"}
        onCancel={cancel}
        onSubmit={(v) => {
          const errs = validateAgainstSchema(schema, v);
          setErrors(errs);
          if (Object.keys(errs).length) return;
          resolve(v);
          close();
        }}
      />
    </Dialog>
  );
}
