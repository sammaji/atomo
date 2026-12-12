// Operation error codes (atomo.ops, atomo.vfs) → what the user reads. Never
// parse `message`: it is shown as detail only when a code has no better text.

import type { HookVeto } from "@atomo/sdk";

export interface OpErrorText {
  message: string;
  detail?: string;
  /** Worth a toast at all (cancellations are not). */
  show: boolean;
}

export interface OpErrorContext {
  /** The item's (new) name, for name-related errors. */
  name?: string;
  /** The hook that vetoed (from the job snapshot). */
  veto?: HookVeto;
  /** Display name of a plugin ID, to say which plugin vetoed. */
  pluginName?(id: string): string;
}

export function opErrorText(code: string, message: string, c: OpErrorContext = {}): OpErrorText {
  const named = c.name ? `“${c.name}”` : "this item";
  switch (code) {
    case "alreadyExists":
      return { show: true, message: c.name ? `The name “${c.name}” is already taken.` : "An item with that name already exists.", detail: "Choose a different name." };
    case "invalidName":
      return { show: true, message: c.name ? `“${c.name}” can’t be used as a name.` : "That name can’t be used.", detail: "Names can’t be empty, “.” or “..”, or contain “/” or control characters." };
    case "permissionDenied":
      return { show: true, message: "You don’t have permission to do that.", detail: c.name ? `Check the permissions of ${named} and its folder.` : undefined };
    case "vetoed": {
      const v = c.veto;
      if (!v) return { show: true, message: "A plugin blocked this operation.", detail: message };
      const who = c.pluginName?.(v.plugin) ?? v.plugin;
      return { show: true, message: `Blocked by ${who}`, detail: `${v.reason} (hook ${v.hook})` };
    }
    case "not_found":
      return { show: true, message: c.name ? `${named} no longer exists.` : "The item no longer exists.", detail: "It may have been moved or deleted elsewhere." };
    case "notADirectory":
    case "invalidTarget":
      return { show: true, message: "Items can’t be put there.", detail: message };
    case "notEmpty":
      return { show: true, message: "The folder isn’t empty.", detail: message };
    case "unsupported":
      return { show: true, message: "This location doesn’t support that.", detail: message };
    case "busy":
    case "unavailable":
      return { show: true, message: "The location is busy or unavailable.", detail: "Try again in a moment." };
    case "rate_limited":
      return { show: true, message: "Too many changes at once.", detail: message };
    case "tooLarge":
      return { show: true, message: "This operation is too large to run at once.", detail: message };
    case "backupTooLarge":
      return { show: true, message: "The replaced item is too large to keep a backup.", detail: "It was not replaced." };
    case "changed":
      return { show: true, message: `${c.name ? named : "An item"} changed since the operation.`, detail: message };
    case "emptyClipboard":
      return { show: true, message: "Nothing to paste.", detail: "Copy or cut items first." };
    case "nothingToUndo":
      return { show: true, message: "Nothing to undo." };
    case "nothingToRedo":
      return { show: true, message: "Nothing to redo." };
    case "confirmationRequired":
      return { show: true, message: "This needs your confirmation.", detail: message };
    case "forbidden":
      return { show: true, message: "Not allowed.", detail: message };
    case "disabled":
      return { show: true, message: "Not available here.", detail: message };
    case "io":
      return { show: true, message: "A disk error occurred.", detail: message };
    case "cancelled":
      return { show: false, message: "Cancelled" };
    default:
      return { show: true, message: "The operation failed.", detail: message };
  }
}

/** Local check before asking the kernel (it validates again, centrally). */
export function invalidNameReason(name: string, platform: string): string | null {
  if (name.trim() === "") return "empty";
  if (name === "." || name === "..") return "reserved";
  if (name.includes("/") || name.includes("\0")) return "separator";
  // eslint-disable-next-line no-control-regex
  if (/[\x00-\x1f]/.test(name)) return "control";
  if (platform === "windows" && (/[\\:*?"<>|]/.test(name) || /[. ]$/.test(name))) return "windows";
  return null;
}
