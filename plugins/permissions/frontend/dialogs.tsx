// The two host dialogs: an in-context permission request and the install or
// update consent. Neither focuses a grant button, and grant buttons ignore
// activation for a moment after the dialog appears or the window returns
// (guard.ts), so a stray Enter, Space or click can't grant anything.

import { useEffect, useRef, useState } from "react";
import type { OverlayProps } from "@atomo/sdk";
import { Badge, Banner, Button, Code, Text } from "@atomo/ui";
import { DialogFrame } from "./frame";
import { useActivationGuard } from "./guard";
import {
  consentTitle,
  displayResource,
  promptTitle,
  riskTone,
  tierLabel,
  type PermissionLine,
  type PermissionSummary,
  type PromptRequest,
  type Tone,
} from "./model";

/**
 * Run `onClosed` when the dialog goes away without an answer (Escape, a click
 * outside). Deferred, so StrictMode's simulated unmount and remount doesn't count.
 */
function useClosedWithoutAnswer(onClosed: () => void) {
  const latest = useRef(onClosed);
  latest.current = onClosed;
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    return () => {
      timer.current = setTimeout(() => latest.current(), 0);
    };
  }, []);
}

function TierLine({ name, tier, id }: { name: string; tier: { label: string; tone: Tone }; id: string }) {
  return (
    <div className="flex flex-wrap items-center gap-2 rounded-md border bg-muted/40 px-3 py-2">
      <Text weight="semibold">{name}</Text>
      <Badge tone={tier.tone}>{tier.label}</Badge>
      <Text mono size="s" tone="muted" className="ml-auto">
        {id}
      </Text>
    </div>
  );
}

function Lines({ lines }: { lines: readonly PermissionLine[] }) {
  return (
    <ul className="m-0 flex list-none flex-col gap-2 p-0">
      {lines.map((l, i) => (
        <li key={`${l.right}:${i}`} className="flex items-start gap-2.5">
          <Badge tone={riskTone(l.risk)} className="mt-0.5 shrink-0">
            {l.kind === "intent" ? "when you ask" : l.kind === "optional" ? "may ask" : "always"}
          </Badge>
          <span className="flex min-w-0 flex-col">
            <Text weight={l.risk === "high" ? "semibold" : undefined}>{l.text}</Text>
            {l.reason && (
              <Text size="s" tone="muted">
                Why: {l.reason}
              </Text>
            )}
          </span>
        </li>
      ))}
    </ul>
  );
}

export function PromptView({ close, prompt, homeUri, answer }: OverlayProps & { prompt: PromptRequest; homeUri: string; answer(d: "once" | "always" | "deny"): void }) {
  const tier = tierLabel(prompt.tier);
  const { armed, guarded } = useActivationGuard();
  const [answered, setAnswered] = useState(false);
  const done = useRef(false);
  const decide = (d: "once" | "always" | "deny") => {
    if (answered || done.current) return;
    done.current = true;
    setAnswered(true);
    answer(d);
    close();
  };
  useClosedWithoutAnswer(() => decide("deny"));
  return (
    <DialogFrame
      title={promptTitle(prompt)}
      actions={
        <>
          <Button variant="secondary" autoFocus onPress={() => decide("deny")}>
            Deny
          </Button>
          <Button variant="secondary" isDisabled={!armed} onPress={guarded(() => decide("always"))}>
            Always allow
          </Button>
          <Button variant={prompt.sensitive ? "danger" : "primary"} isDisabled={!armed} onPress={guarded(() => decide("once"))}>
            Allow once
          </Button>
        </>
      }
    >
      <TierLine name={prompt.displayName} tier={tier} id={prompt.plugin} />
        {prompt.sensitive && (
          <Banner tone="danger" title="This is a protected location">
            It holds credentials or starts programs automatically (keys, tokens, shell startup files…). Plugins are kept out of it unless you
            explicitly allow this one path.
          </Banner>
        )}
        <div className="flex flex-col gap-1">
          <Text size="s" weight="semibold" tone="muted">
            What
          </Text>
          <Text>{prompt.text}</Text>
        </div>
        <ul className="m-0 flex max-h-40 list-none flex-col gap-1 overflow-y-auto p-0">
          {prompt.resources.slice(0, 20).map((r) => (
            <li key={r}>
              <Code>{displayResource(r, homeUri)}</Code>
            </li>
          ))}
          {prompt.resources.length > 20 && <li>…and {prompt.resources.length - 20} more</li>}
        </ul>
        <div className="flex flex-col gap-1">
          <Text size="s" weight="semibold" tone="muted">
            Why
          </Text>
          <Text tone={prompt.reason ? "default" : "muted"}>{prompt.reason ?? "The plugin gave no reason."}</Text>
        </div>
        <Text size="s" tone="muted">
          “Allow once” lasts a few minutes. “Always allow” can be revoked on the plugin’s page in Plugins.
        </Text>
    </DialogFrame>
  );
}

export function ConsentView({ close, summary, decide }: OverlayProps & { summary: PermissionSummary; decide(d: "allow" | "deny" | "later"): Promise<void> }) {
  const tier = tierLabel(summary.tier);
  const { armed, guarded } = useActivationGuard();
  const [busy, setBusy] = useState(false);
  const update = summary.added.length > 0 || summary.addedDependencies.length > 0;
  const done = useRef(false);
  const act = async (d: "allow" | "deny" | "later") => {
    if (done.current) return;
    done.current = true;
    setBusy(true);
    try {
      await decide(d);
    } finally {
      close();
    }
  };
  useClosedWithoutAnswer(() => void act("later"));
  return (
    <DialogFrame
      title={consentTitle(summary)}
      actions={
        <>
          <Button variant="secondary" isDisabled={busy} autoFocus onPress={() => void act("later")}>
            Later
          </Button>
          <Button variant="secondary" isDisabled={busy} onPress={() => void act("deny")}>
            Don’t allow
          </Button>
          <Button variant="primary" isDisabled={busy || !armed} onPress={guarded(() => void act("allow"))}>
            {update ? "Allow update" : "Allow"}
          </Button>
        </>
      }
    >
      <TierLine name={summary.displayName} tier={tier} id={`${summary.plugin} · v${summary.version}`} />
        {summary.tier === "dev" && (
          <Banner tone="warning" title="Unverified plugin">
            It was loaded from a folder on this computer, not from a registry. Only allow plugins you trust.
          </Banner>
        )}
        {update && (
          <Banner tone="warning" title="This update asks for more than you approved">
            It stays off until you decide.
            {summary.added.length > 0 && <Lines lines={summary.added} />}
            {summary.addedDependencies.length > 0 && <Text as="p">New dependencies: {summary.addedDependencies.join(", ")}</Text>}
          </Banner>
        )}
        {summary.needsNoPermissions ? (
          <div className="flex items-center gap-2">
            <Badge tone="success">Needs no permissions</Badge>
            <Text tone="muted">It only sees what you hand it.</Text>
          </div>
        ) : (
          <>
            <Text size="s" weight="semibold" tone="muted">
              It will be able to
            </Text>
            <Lines lines={summary.lines} />
          </>
        )}
        {summary.dependencies.length > 0 && (
          <Text size="s" tone="muted">
            Uses {summary.dependencies.join(", ")}.
          </Text>
        )}
        <Text size="s" tone="muted">
          “Don’t allow” turns the plugin off. “Later” keeps it off and waiting under Extensions in the sidebar. You can review it any time in Plugins.
        </Text>
    </DialogFrame>
  );
}
