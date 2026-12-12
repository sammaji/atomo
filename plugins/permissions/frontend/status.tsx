// The status bar item shown while plugins wait for the user to review their
// permissions; it opens the review. Nothing is shown when none waits.

import { usePluginContext, useRegistry, type RegistrySnapshot, type ViewProps } from "@atomo/sdk";
import { Icon } from "@atomo/ui";

const waitingCount = (s: RegistrySnapshot) => s.plugins.filter((p) => p.needsConsent).length;

export function pendingLabel(count: number): string {
  return count === 1 ? "1 plugin needs approval" : `${count} plugins need approval`;
}

export function PendingStatus(_: ViewProps) {
  const ctx = usePluginContext();
  const count = useRegistry(waitingCount);
  if (count === 0) return null;
  const review = () => {
    ctx.commands.execute("atomo.permissions.review", undefined, { source: "pointer" }).catch(() => {
      // Reported to the user by the command service.
    });
  };
  return (
    <button
      type="button"
      className="flex items-center gap-1 rounded-sm px-1 font-medium text-warning outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50"
      title="Review the permissions these plugins ask for"
      onClick={review}
      data-pending-approvals={count}
    >
      <Icon name="shield" size={12} />
      {pendingLabel(count)}
    </button>
  );
}
