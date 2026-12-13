// Flattening of the collector config JSON Schema into the reference
// list shown in the Raw config view. Pure functions over the parsed
// schema document (an unknown JSON value, walked defensively with
// small type guards); extracted from CollectorSettingsRaw.svelte so
// the logic is testable without the editor component.

export type SchemaNode = Record<string, unknown>;

export function isSchemaNode(value: unknown): value is SchemaNode {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

// Follow "#/$defs/Name" (or "#/definitions/Name") pointers into the
// root schema, merging sibling keys from the $ref node (e.g. a local
// description overrides the target's).
function resolveSchema(node: SchemaNode, root: SchemaNode | null): SchemaNode {
  const ref = node["$ref"];
  if (typeof ref !== "string" || !root) return node;
  const match = ref.match(/^#\/(?:\$defs|definitions)\/(.+)$/);
  if (!match) return node;
  const defs = root["$defs"] ?? root["definitions"];
  const target = isSchemaNode(defs) ? defs[match[1]] : undefined;
  if (!isSchemaNode(target)) return node;
  const resolved: SchemaNode = { ...target };
  for (const [key, value] of Object.entries(node)) {
    if (key !== "$ref") resolved[key] = value;
  }
  return resolved;
}

function requiredList(node: SchemaNode): string[] {
  const required = node["required"];
  return Array.isArray(required) ? required.filter((entry) => typeof entry === "string") : [];
}

function schemaTypeLabel(node: SchemaNode): string {
  const type = node["type"];
  if (typeof type === "string") return type;
  if (Array.isArray(type)) return type.filter((entry) => typeof entry === "string").join(" | ");
  if (isSchemaNode(node["properties"])) return "object";
  if ("items" in node) return "array";
  return "";
}

// Flattened reference list: depth-first walk producing one entry per
// field (object-valued fields get their own row, then their children).
export interface SchemaEntry {
  path: string;
  name: string;
  typeLabel: string;
  description: string | undefined;
  required: boolean;
  depth: number;
}

// depth is the nesting level (root fields 0, their children 1, …),
// capped at 3 like the previous recursive rendering.
function flattenSchemaProps(
  props: Record<string, unknown>,
  required: string[],
  prefix: string,
  depth: number,
  root: SchemaNode,
  out: SchemaEntry[],
): void {
  for (const [name, rawSchema] of Object.entries(props)) {
    const node = isSchemaNode(rawSchema) ? resolveSchema(rawSchema, root) : {};
    const path = prefix ? `${prefix}.${name}` : name;
    let typeLabel = schemaTypeLabel(node);
    if ("additionalProperties" in node) {
      const additional = isSchemaNode(node["additionalProperties"])
        ? resolveSchema(node["additionalProperties"], root)
        : null;
      const valueType = additional ? schemaTypeLabel(additional) : "";
      typeLabel = valueType ? `map of ${valueType}` : "map";
    }
    out.push({
      path,
      name,
      typeLabel,
      description: typeof node["description"] === "string" ? node["description"] : undefined,
      required: required.includes(name),
      depth,
    });
    if (depth >= 3) continue;
    const nestedProps = isSchemaNode(node["properties"]) ? node["properties"] : null;
    if (nestedProps) {
      flattenSchemaProps(nestedProps, requiredList(node), path, depth + 1, root, out);
    } else if (isSchemaNode(node["items"])) {
      const itemsNode = resolveSchema(node["items"], root);
      const itemsProps = isSchemaNode(itemsNode["properties"]) ? itemsNode["properties"] : null;
      if (itemsProps) {
        flattenSchemaProps(itemsProps, requiredList(itemsNode), `${path}[]`, depth + 1, root, out);
      }
    }
  }
}

/** Flatten a root config schema into reference entries (root fields at depth 0). */
export function flattenSchema(root: SchemaNode): SchemaEntry[] {
  const rootNode = resolveSchema(root, root);
  const props = isSchemaNode(rootNode["properties"]) ? rootNode["properties"] : {};
  const entries: SchemaEntry[] = [];
  flattenSchemaProps(props, requiredList(rootNode), "", 0, root, entries);
  return entries;
}
