// JSON Schema helpers for forms: defaults and validation over the shallow
// subset plugins use (string, number, integer, boolean, enums, string arrays
// and one level of nested objects).

export type JsonSchema = {
  type?: string | string[];
  title?: string;
  description?: string;
  default?: unknown;
  enum?: unknown[];
  properties?: Record<string, JsonSchema>;
  required?: string[];
  items?: JsonSchema;
  minimum?: number;
  maximum?: number;
  minLength?: number;
  maxLength?: number;
  pattern?: string;
  format?: string;
  enumDescriptions?: string[];
  markdownDescription?: string;
  [k: string]: unknown;
};

export function primaryType(schema: JsonSchema): string | undefined {
  if (Array.isArray(schema.type)) return schema.type.find((t) => t !== "null");
  if (schema.type) return schema.type;
  if (schema.enum) return typeof schema.enum[0];
  if (schema.properties) return "object";
  return undefined;
}

/** Defaults of every property (nested objects included). */
export function defaultsFromSchema(schema: JsonSchema): Record<string, unknown> {
  const out: Record<string, unknown> = {};
  for (const [key, prop] of Object.entries(schema.properties ?? {})) {
    if (prop.default !== undefined) out[key] = prop.default;
    else if (primaryType(prop) === "object" && prop.properties) {
      const nested = defaultsFromSchema(prop);
      if (Object.keys(nested).length > 0) out[key] = nested;
    }
  }
  return out;
}

function isEmpty(v: unknown): boolean {
  return v === undefined || v === null || v === "" || (Array.isArray(v) && v.length === 0);
}

function typeMatches(type: string, v: unknown): boolean {
  switch (type) {
    case "string":
      return typeof v === "string";
    case "number":
      return typeof v === "number" && Number.isFinite(v);
    case "integer":
      return typeof v === "number" && Number.isInteger(v);
    case "boolean":
      return typeof v === "boolean";
    case "array":
      return Array.isArray(v);
    case "object":
      return typeof v === "object" && v !== null && !Array.isArray(v);
    case "null":
      return v === null;
    default:
      return true;
  }
}

function validateValue(schema: JsonSchema, v: unknown): string | null {
  const types = Array.isArray(schema.type) ? schema.type : schema.type ? [schema.type] : [];
  if (types.length > 0 && !types.some((t) => typeMatches(t, v))) {
    return `Must be ${types.filter((t) => t !== "null").join(" or ")}`;
  }
  if (schema.enum && !schema.enum.some((e) => e === v)) return `Must be one of ${schema.enum.map(String).join(", ")}`;
  if (typeof v === "number") {
    if (schema.minimum !== undefined && v < schema.minimum) return `Must be at least ${schema.minimum}`;
    if (schema.maximum !== undefined && v > schema.maximum) return `Must be at most ${schema.maximum}`;
  }
  if (typeof v === "string") {
    if (schema.minLength !== undefined && v.length < schema.minLength) return schema.minLength === 1 ? "Required" : `Must be at least ${schema.minLength} characters`;
    if (schema.maxLength !== undefined && v.length > schema.maxLength) return `Must be at most ${schema.maxLength} characters`;
    if (schema.pattern) {
      try {
        if (!new RegExp(schema.pattern, "u").test(v)) return "Invalid format";
      } catch {
        /* invalid pattern in the schema: not the user's fault */
      }
    }
  }
  return null;
}

/** Errors keyed by property path (`a`, `a.b`). Empty object = valid. */
export function validateAgainstSchema(schema: JsonSchema, value: Record<string, unknown>, prefix = ""): Record<string, string> {
  const errors: Record<string, string> = {};
  const required = new Set(schema.required ?? []);
  for (const [key, prop] of Object.entries(schema.properties ?? {})) {
    const path = prefix ? `${prefix}.${key}` : key;
    const v = value?.[key];
    if (isEmpty(v)) {
      if (required.has(key)) errors[path] = "Required";
      continue;
    }
    const err = validateValue(prop, v);
    if (err) {
      errors[path] = err;
      continue;
    }
    if (primaryType(prop) === "object" && prop.properties) {
      Object.assign(errors, validateAgainstSchema(prop, v as Record<string, unknown>, path));
    }
  }
  return errors;
}

/** A field label: the schema title, else the last path segment in words ("maxPanes" → "Max panes"). */
export function labelOf(name: string, schema: JsonSchema): string {
  if (schema.title) return schema.title;
  const last = name.split(".").pop() ?? name;
  const words = last.replace(/([a-z0-9])([A-Z])/g, "$1 $2").toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}
