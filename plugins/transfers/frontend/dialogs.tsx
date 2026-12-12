// Host-rendered dialogs for jobs that wait on the user: name conflicts, the mass-change circuit breaker / confirm-trash,
// and a failed item. Closing a dialog leaves the job waiting; the panel
// offers it again.

import { useEffect, useRef, useState } from "react";
import { formatSize, parentUri, type OpConflict, type OpErrorDecision, type OpItemInfo, type OpJob, type OpResolutions, type OverlayProps } from "@atomo/sdk";
import { Button, Checkbox, PropertyList, Stack, Text } from "@atomo/ui";
import { DialogFrame } from "./frame";
import { choicesFor, current, decide, done, POLICY_LABELS, remaining, startSession, toResolutions, type ConflictSession } from "./conflicts";
import { opErrorText } from "./errors";
import { itemName, type ConfirmationPrompt } from "./model";

/** Every dialog reports its unmount, however it closed (button, Escape, job moved on). */
interface Dismissable {
  onDismissed(): void;
}

function useDismissed(onDismissed: () => void) {
  // Deferred, so StrictMode's simulated unmount/remount doesn't count.
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    return () => {
      timer.current = setTimeout(onDismissed, 0);
    };
  }, [onDismissed]);
}

const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" });

function info(i: OpItemInfo | undefined): string {
  if (!i) return "—";
  const parts = [i.kind === "directory" ? "Folder" : formatSize(i.size)];
  if (i.modified) parts.push(`modified ${dateFormat.format(i.modified)}`);
  return parts.join(", ");
}

function conflictText(c: OpConflict): string {
  const name = itemName(c.target);
  const folder = itemName(parentUri(c.target) ?? c.target);
  switch (c.kind) {
    case "exists":
      return `An item named “${name}” already exists in “${folder}”.`;
    case "sameItem":
      return `“${name}” would be copied onto itself.`;
    case "changed":
      return `“${name}” changed since the operation.`;
    case "missing":
      return `“${name}” no longer exists.`;
  }
}

export function ConflictDialog({
  close,
  job,
  onResolve,
  onCancelJob,
  onDismissed,
}: OverlayProps & Dismissable & { job: OpJob; onResolve(resolutions: OpResolutions): void; onCancelJob(): void }) {
  useDismissed(onDismissed);
  const [session, setSession] = useState<ConflictSession>(() => startSession(job.conflicts ?? []));
  const [applyAll, setApplyAll] = useState(false);
  const c = current(session);
  const left = remaining(session);
  const choose = (policy: Parameters<typeof decide>[1]) => {
    const next = decide(session, policy, applyAll);
    if (done(next)) {
      onResolve(toResolutions(next));
      close();
    } else setSession(next);
  };
  if (!c) return null;
  return (
    <DialogFrame
      title={left > 1 ? `${left} conflicts` : "Conflict"}
      actions={
        <>
          <Button
            variant="ghost"
            onPress={() => {
              onCancelJob();
              close();
            }}
          >
            Stop Operation
          </Button>
          {choicesFor(c).map((p, i, all) => (
            <Button key={p} variant={i === all.length - 1 && p === "replace" ? "danger" : p === "keepBoth" ? "primary" : "secondary"} autoFocus={p === "keepBoth" || (i === 0 && !all.includes("keepBoth"))} onPress={() => choose(p)}>
              {POLICY_LABELS[p]}
            </Button>
          ))}
        </>
      }
    >
      <Stack gap="s">
        <Text>{conflictText(c)}</Text>
        <Text tone="muted" size="s">
          {job.description}
        </Text>
        {(c.sourceInfo || c.targetInfo) && (
          <PropertyList
            className="rounded-md border bg-muted/40 p-3"
            items={[
              ...(c.sourceInfo ? [{ id: "src", label: "New", value: info(c.sourceInfo) }] : []),
              ...(c.targetInfo ? [{ id: "dst", label: "Existing", value: info(c.targetInfo) }] : []),
            ]}
          />
        )}
        {left > 1 && (
          <Checkbox isSelected={applyAll} onChange={setApplyAll}>
            Apply to all {left} conflicts
          </Checkbox>
        )}
      </Stack>
    </DialogFrame>
  );
}

export function ConfirmationDialog({
  close,
  prompt,
  onConfirm,
  onCancelJob,
  onDismissed,
}: OverlayProps & Dismissable & { prompt: ConfirmationPrompt; onConfirm(): void; onCancelJob(): void }) {
  useDismissed(onDismissed);
  return (
    <DialogFrame
      title={prompt.title}
      actions={
        <>
          <Button
            variant="secondary"
            autoFocus
            onPress={() => {
              onCancelJob();
              close();
            }}
          >
            Cancel Operation
          </Button>
          {prompt.canConfirm && (
            <Button
              variant={prompt.destructive ? "danger" : "primary"}
              onPress={() => {
                onConfirm();
                close();
              }}
            >
              {prompt.confirmLabel}
            </Button>
          )}
        </>
      }
    >
      <Text tone="muted">{prompt.message}</Text>
    </DialogFrame>
  );
}

export function DecisionDialog({
  close,
  job,
  onDecide,
  onDismissed,
}: OverlayProps & Dismissable & { job: OpJob; onDecide(decision: OpErrorDecision, applyToAll: boolean): void }) {
  useDismissed(onDismissed);
  const [applyAll, setApplyAll] = useState(false);
  const err = job.pendingError;
  if (!err) return null;
  const text = opErrorText(err.code, err.message, { name: itemName(err.uri) });
  const pick = (d: OpErrorDecision) => {
    onDecide(d, applyAll && d !== "retry");
    close();
  };
  return (
    <DialogFrame
      title={`A problem with “${itemName(err.uri)}”`}
      actions={
        <>
          <Button variant="ghost" onPress={() => pick("abort")}>
            Stop
          </Button>
          <Button variant="secondary" onPress={() => pick("retry")}>
            Try Again
          </Button>
          <Button variant="primary" autoFocus onPress={() => pick("skip")}>
            Skip
          </Button>
        </>
      }
    >
      <Stack gap="s">
        <Text>{text.message}</Text>
        {text.detail && (
          <Text tone="muted" size="s">
            {text.detail}
          </Text>
        )}
        <Text tone="muted" size="s">
          {job.description}
        </Text>
        <Checkbox isSelected={applyAll} onChange={setApplyAll}>
          Do the same for later problems
        </Checkbox>
      </Stack>
    </DialogFrame>
  );
}
