// The host receiver's gate: Remote DOM mutation records from a
// sandbox are untrusted input. Before they reach the `RemoteReceiver` they
// are checked against the allowlisted vocabulary (`@atomo/ui/remote-spec`):
//
// - unknown elements become inert `atomo-dropped` nodes (kept so that the
//   indices of later inserts and removes stay valid), with no properties;
// - properties are validated per element and dropped otherwise; attributes
//   are always dropped (the vocabulary is property-based);
// - event listeners must be allowlisted events carrying a function handle;
// - text is truncated; malformed records reject the whole batch.
//
// Values are still encoded here (functions are `{ __atomoFn: id }` handles);
// the caller decodes handles into stubs afterwards.

import { isFnHandle } from "@atomo/sdk/sandbox-protocol";
import { iconNames } from "@atomo/ui";
import { DROPPED_TAG, MAX_STRING, allowsEvent, checkValue, elementSpec, sanitizeProps } from "@atomo/ui/remote-spec";

export const INSERT = 0;
export const REMOVE = 1;
export const UPDATE_TEXT = 2;
export const UPDATE_PROPERTY = 3;
export const PROPERTY = 1;
export const ATTRIBUTE = 2;
export const EVENT_LISTENER = 3;

const ICONS: ReadonlySet<string> = new Set(iconNames);
const MAX_DEPTH = 64;
const MAX_NODES = 20_000;

export class MalformedRecords extends Error {
  constructor(message: string) {
    super(`malformed remote mutation: ${message}`);
  }
}

const isId = (v: unknown): v is string => typeof v === "string" && v.length > 0 && v.length <= 64;
const isIndex = (v: unknown): v is number => typeof v === "number" && Number.isInteger(v) && v >= 0 && v < 1_000_000;

function text(v: unknown): string {
  if (typeof v !== "string") throw new MalformedRecords("text is not a string");
  return v.slice(0, MAX_STRING);
}

interface Budget {
  nodes: number;
  /** Elements inserted earlier in this batch (not yet in the receiver). */
  tags: Map<string, string>;
}

function sanitizeNode(raw: unknown, depth: number, budget: Budget): Record<string, unknown> {
  if (depth > MAX_DEPTH) throw new MalformedRecords("tree too deep");
  if (++budget.nodes > MAX_NODES) throw new MalformedRecords("too many nodes in one batch");
  if (!raw || typeof raw !== "object") throw new MalformedRecords("node is not an object");
  const n = raw as Record<string, unknown>;
  if (!isId(n.id)) throw new MalformedRecords("node without id");
  if (n.type === 3 || n.type === 8) return { id: n.id, type: n.type, data: text(n.data) };
  if (n.type !== 1 || typeof n.element !== "string") throw new MalformedRecords("unknown node type");
  const children = Array.isArray(n.children) ? n.children.map((c) => sanitizeNode(c, depth + 1, budget)) : [];
  const spec = elementSpec(n.element);
  budget.tags.set(n.id, spec ? n.element : DROPPED_TAG);
  if (!spec) {
    return { id: n.id, type: 1, element: DROPPED_TAG, properties: {}, attributes: {}, eventListeners: {}, children };
  }
  const eventListeners: Record<string, unknown> = {};
  if (n.eventListeners && typeof n.eventListeners === "object") {
    for (const [event, handler] of Object.entries(n.eventListeners as Record<string, unknown>)) {
      if (allowsEvent(spec, event) && isFnHandle(handler)) eventListeners[event] = handler;
    }
  }
  return {
    id: n.id,
    type: 1,
    element: n.element,
    properties: sanitizeProps(spec, n.properties, isFnHandle, ICONS),
    attributes: {},
    eventListeners,
    children,
  };
}

/**
 * Validated copy of a batch. `tagOf` names the element a property update
 * targets (from the receiver's current tree); updates to unknown or dropped
 * elements are discarded. Throws `MalformedRecords` on structural errors.
 */
export function sanitizeRecords(raw: unknown, tagOf: (id: string) => string | undefined): unknown[] {
  if (!Array.isArray(raw)) throw new MalformedRecords("records are not an array");
  const budget: Budget = { nodes: 0, tags: new Map() };
  const out: unknown[] = [];
  for (const r of raw) {
    if (!Array.isArray(r)) throw new MalformedRecords("record is not an array");
    const [type, id] = r as [unknown, unknown];
    if (!isId(id)) throw new MalformedRecords("record without target id");
    switch (type) {
      case INSERT: {
        if (!isIndex(r[3])) throw new MalformedRecords("bad insert index");
        out.push([INSERT, id, sanitizeNode(r[2], 0, budget), r[3]]);
        break;
      }
      case REMOVE:
        if (!isIndex(r[2])) throw new MalformedRecords("bad remove index");
        out.push([REMOVE, id, r[2]]);
        break;
      case UPDATE_TEXT:
        out.push([UPDATE_TEXT, id, text(r[2])]);
        break;
      case UPDATE_PROPERTY: {
        const name = r[2];
        if (typeof name !== "string") throw new MalformedRecords("property without a name");
        const spec = elementSpec(budget.tags.get(id) ?? tagOf(id) ?? "");
        if (!spec) break;
        const kind = r[4] ?? PROPERTY;
        if (kind === EVENT_LISTENER) {
          const handler = r[3];
          if (allowsEvent(spec, name) && (handler === undefined || handler === null || isFnHandle(handler))) out.push([UPDATE_PROPERTY, id, name, handler ?? undefined, EVENT_LISTENER]);
        } else if (kind === PROPERTY && Object.prototype.hasOwnProperty.call(spec.props, name)) {
          // An invalid value clears the property rather than keeping a stale one.
          out.push([UPDATE_PROPERTY, id, name, checkValue(spec.props[name]!, r[3], isFnHandle, ICONS), PROPERTY]);
        }
        break;
      }
      default:
        throw new MalformedRecords(`unknown record type ${String(type)}`);
    }
  }
  return out;
}
