import { describe, expect, it } from "vitest";

import { flattenSchema, isSchemaNode } from "./schemaReference";

describe("isSchemaNode", () => {
  it("accepts plain objects only", () => {
    expect(isSchemaNode({})).toBe(true);
    expect(isSchemaNode(null)).toBe(false);
    expect(isSchemaNode([])).toBe(false);
    expect(isSchemaNode("x")).toBe(false);
  });
});

describe("flattenSchema", () => {
  it("flattens root fields with type, description and required flags", () => {
    const entries = flattenSchema({
      type: "object",
      required: ["server"],
      properties: {
        server: { type: "object", description: "Where captures go", properties: {} },
        interval_secs: { type: ["integer", "null"] },
      },
    });
    expect(entries.map((e) => [e.path, e.typeLabel, e.required, e.depth])).toEqual([
      ["server", "object", true, 0],
      ["interval_secs", "integer | null", false, 0],
    ]);
    expect(entries[0].description).toBe("Where captures go");
    expect(entries[1].description).toBeUndefined();
  });

  it("resolves $defs pointers, with sibling keys overriding the target", () => {
    const entries = flattenSchema({
      $defs: { Token: { type: "string", description: "shared docs" } },
      properties: {
        token: { $ref: "#/$defs/Token" },
        other: { $ref: "#/$defs/Token", description: "local override" },
      },
    });
    expect(entries.map((e) => [e.name, e.typeLabel, e.description])).toEqual([
      ["token", "string", "shared docs"],
      ["other", "string", "local override"],
    ]);
  });

  it("descends into nested objects and arrays of objects, capped at depth 3", () => {
    const entries = flattenSchema({
      properties: {
        sources: {
          type: "array",
          items: {
            type: "object",
            properties: {
              rules: {
                type: "array",
                items: {
                  type: "object",
                  properties: {
                    path_glob: { type: "string" },
                    deep: {
                      type: "object",
                      properties: {
                        leaf: { type: "object", properties: { x: { type: "string" } } },
                      },
                    },
                  },
                },
              },
            },
          },
        },
      },
    });
    const paths = entries.map((e) => `${e.depth}:${e.path}`);
    expect(paths).toContain("1:sources[].rules");
    expect(paths).toContain("2:sources[].rules[].path_glob");
    expect(paths).toContain("2:sources[].rules[].deep");
    // Depth 3 entries are listed but not descended into.
    expect(paths).toContain("3:sources[].rules[].deep.leaf");
    expect(paths).not.toContain("4:sources[].rules[].deep.leaf.x");
  });

  it("labels additionalProperties maps by their value type", () => {
    const entries = flattenSchema({
      properties: {
        commands: { type: "object", additionalProperties: { type: "string" } },
        labels: { type: "object", additionalProperties: true },
      },
    });
    expect(entries.map((e) => e.typeLabel)).toEqual(["map of string", "map"]);
  });
});
