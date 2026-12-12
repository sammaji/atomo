import { describe, expect, it } from "vitest";
import { defaultsFromSchema, validateAgainstSchema, type JsonSchema } from "./schema";

const schema: JsonSchema = {
  type: "object",
  required: ["name", "port"],
  properties: {
    name: { type: "string", default: "home", minLength: 1 },
    port: { type: "integer", minimum: 1, maximum: 65535 },
    secure: { type: "boolean", default: true },
    mode: { enum: ["fast", "safe"], default: "safe" },
    tags: { type: "array", items: { type: "string" } },
    code: { type: "string", pattern: "^[a-z]+$" },
    auth: {
      type: "object",
      required: ["user"],
      properties: { user: { type: "string" }, retries: { type: "number", default: 3 } },
    },
  },
};

describe("defaultsFromSchema", () => {
  it("collects defaults, including nested objects", () => {
    expect(defaultsFromSchema(schema)).toEqual({ name: "home", secure: true, mode: "safe", auth: { retries: 3 } });
  });

  it("is empty for a schema without properties", () => {
    expect(defaultsFromSchema({ type: "object" })).toEqual({});
  });
});

describe("validateAgainstSchema", () => {
  it("accepts a valid value", () => {
    expect(validateAgainstSchema(schema, { name: "x", port: 22, mode: "fast", tags: ["a"], code: "abc", auth: { user: "me" } })).toEqual({});
  });

  it("reports missing required fields", () => {
    const errors = validateAgainstSchema(schema, { name: "" });
    expect(errors.name).toBe("Required");
    expect(errors.port).toBe("Required");
    expect(errors.secure).toBeUndefined();
  });

  it("checks types, bounds, enums and patterns", () => {
    const errors = validateAgainstSchema(schema, { name: "x", port: 1.5, mode: "slow", code: "ABC" });
    expect(errors.port).toMatch(/integer/);
    expect(errors.mode).toMatch(/one of/);
    expect(errors.code).toBe("Invalid format");
    expect(validateAgainstSchema(schema, { name: "x", port: 70000 }).port).toMatch(/at most/);
    expect(validateAgainstSchema(schema, { name: "x", port: 0 }).port).toMatch(/at least/);
  });

  it("keys nested errors by path", () => {
    const errors = validateAgainstSchema(schema, { name: "x", port: 1, auth: { retries: "3" } });
    expect(errors["auth.user"]).toBe("Required");
    expect(errors["auth.retries"]).toMatch(/number/);
  });
});
