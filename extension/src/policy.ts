// Site registries.
//
// mem2 ships no site list. A registry is a small JSON file the user uploads for
// the sites they do not want captured automatically: webmail, social timelines,
// regional portals, search pages. The extension only stores and applies what the
// user imported; there is no bundled "default policy" to silently override.
//
// Registry file:
//
//   {
//     "Webmail": [
//       { "hostname": "mail.google.com" },
//       "https://example.org/docs/*"
//     ],
//     "Search": [
//       { "hostname": "*.example.com", "pathname": "/search*" }
//     ]
//   }
//
// Top-level keys are categories. They only group entries inside the file; the
// extension flattens them and does not use the names for matching. The file
// name is the registry name, so `English sites.json` becomes "English sites"
// and uploading the same file name again replaces the earlier registry.
//
// A string is a full URLPattern string. An object is a URLPattern input. The
// apex and its subdomains are separate patterns, exactly as in URLPattern:
// `{ "hostname": "example.com" }` does not match `www.example.com`. Rules only
// ever remove a page from automatic capture; the popup, context menu and
// keyboard shortcut can still capture it manually.

import { compilePattern, parseUrl } from "./settings";
import type {
  CompiledRegistry,
  PolicyVerdict,
  Registry,
  UrlPatternInput,
} from "./types";

export const REGISTRIES_KEY = "mem2.registries";
export const MAX_REGISTRY_PATTERNS = 5000;
export const MAX_REGISTRY_BYTES = 512 * 1024;

/// Fields accepted by a `URLPatternInit` object. Keeping the list explicit
/// catches typos and prevents a registry from silently carrying unused keys.
const URLPATTERN_FIELDS = new Set([
  "protocol",
  "username",
  "password",
  "hostname",
  "port",
  "pathname",
  "search",
  "hash",
  "baseURL",
]);

/// A stable key for deduplicating strings and objects. Object key order in JSON
/// is not significant, so sort the fields first.
function patternKey(entry: UrlPatternInput): string {
  if (typeof entry === "string") return `s:${entry}`;
  return `o:${JSON.stringify(
    Object.keys(entry)
      .sort()
      .map((key) => [key, entry[key as keyof URLPatternInit]]),
  )}`;
}

/// Validates and normalises one entry. Returns `null` for a blank string or a
/// comment line; throws a message suitable for the options page otherwise.
function normalizePattern(entry: unknown): UrlPatternInput | null {
  if (typeof entry === "string") {
    const pattern = entry.trim();
    if (!pattern || pattern.startsWith("#")) return null;
    if (/\s/.test(pattern)) {
      throw new Error(`Patterns cannot contain spaces: ${pattern}`);
    }
    if (pattern.length > 2_048) {
      throw new Error("A pattern is longer than 2048 characters.");
    }
    if (!compilePattern(pattern)) {
      throw new Error(
        `Not a usable URLPattern: ${pattern}. Use a full pattern such as *://example.com/* or an object.`,
      );
    }
    return pattern;
  }

  if (!entry || typeof entry !== "object" || Array.isArray(entry)) {
    throw new Error(
      "Every pattern must be a string or a URLPattern object.",
    );
  }
  const object = entry as Record<string, unknown>;
  const keys = Object.keys(object);
  if (!keys.length) {
    throw new Error("A URLPattern object cannot be empty.");
  }
  for (const key of keys) {
    if (!URLPATTERN_FIELDS.has(key)) {
      throw new Error(`Unknown URLPattern field: ${key}`);
    }
    const value = object[key];
    if (typeof value !== "string") {
      throw new Error(`URLPattern field ${key} must be a string.`);
    }
    if (value.length > 2_048) {
      throw new Error(
        `URLPattern field ${key} is longer than 2048 characters.`,
      );
    }
  }
  if (!compilePattern(object)) {
    throw new Error(`Not a usable URLPattern: ${JSON.stringify(entry)}`);
  }
  return { ...object } as URLPatternInit;
}

/// Normalises a flat pattern list and enforces the shared limit.
function normalizePatterns(raw: unknown[]): UrlPatternInput[] {
  const seen = new Set<string>();
  const patterns: UrlPatternInput[] = [];
  for (const entry of raw) {
    const pattern = normalizePattern(entry);
    if (!pattern) continue;
    const key = patternKey(pattern);
    if (seen.has(key)) continue;
    seen.add(key);
    patterns.push(pattern);
  }
  if (!patterns.length) {
    throw new Error("The registry has no patterns.");
  }
  if (patterns.length > MAX_REGISTRY_PATTERNS) {
    throw new Error(
      `The registry has ${patterns.length} patterns; the limit is ${MAX_REGISTRY_PATTERNS}.`,
    );
  }
  return patterns;
}

/// Parses an uploaded registry file. `name` comes from the file name. The
/// top-level categories are flattened; they are only a grouping aid.
export function parseRegistry(
  value: unknown,
  name: string,
): { name: string; patterns: UrlPatternInput[] } {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("The registry must be a JSON object of categories.");
  }
  const registryName = String(name || "")
    .trim()
    .slice(0, 120);
  if (!registryName) {
    throw new Error("The registry needs a file name.");
  }
  const categories = Object.entries(value as Record<string, unknown>);
  if (!categories.length) {
    throw new Error("The registry has no categories.");
  }

  const raw: unknown[] = [];
  for (const [category, list] of categories) {
    const label = category.trim();
    if (!label) {
      throw new Error("A category name cannot be empty.");
    }
    if (label.length > 120) {
      throw new Error("A category name is longer than 120 characters.");
    }
    if (!Array.isArray(list)) {
      throw new Error(`Category "${label}" must be an array of patterns.`);
    }
    raw.push(...(list as unknown[]));
  }

  return { name: registryName, patterns: normalizePatterns(raw) };
}

/// Validates a registry object from `chrome.storage.local`. Stored registries
/// already have a name and a flat pattern list; they are not in file format.
export function parseStoredRegistry(value: unknown): {
  name: string;
  patterns: UrlPatternInput[];
} {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error("A stored registry must be an object.");
  }
  const stored = value as Record<string, unknown>;
  const name = String(stored.name || "")
    .trim()
    .slice(0, 120);
  if (!name) {
    throw new Error("A stored registry needs a name.");
  }
  if (!Array.isArray(stored.patterns)) {
    throw new Error("A stored registry needs a patterns array.");
  }
  return { name, patterns: normalizePatterns(stored.patterns as unknown[]) };
}

/// A registry parsed from the file plus the storage fields the options page and
/// the worker need.
export function registryFromFile(
  value: unknown,
  fileName: string,
): Registry {
  const name = String(fileName || "")
    .replace(/^.*[\\/]/, "")
    .replace(/\.json$/i, "")
    .trim()
    .slice(0, 120);
  return {
    ...parseRegistry(value, name),
    id: crypto.randomUUID(),
    addedAt: Date.now(),
  };
}

/// Stored registries, newest first. Corrupt entries are ignored rather than
/// breaking automatic capture on every page.
export async function readRegistries(): Promise<Registry[]> {
  try {
    const stored = await chrome.storage.local.get(REGISTRIES_KEY);
    const raw = stored[REGISTRIES_KEY];
    if (!Array.isArray(raw)) return [];
    return raw
      .map((entry: unknown) => {
        try {
          const parsed = parseStoredRegistry(entry);
          const stored = entry as Record<string, unknown>;
          return {
            ...parsed,
            id: String(stored.id || crypto.randomUUID()),
            addedAt: Number(stored.addedAt) || 0,
          };
        } catch (_) {
          return null;
        }
      })
      .filter((registry): registry is Registry => registry !== null);
  } catch (_) {
    return [];
  }
}

export async function saveRegistries(registries: Registry[]): Promise<void> {
  await chrome.storage.local.set({ [REGISTRIES_KEY]: registries });
  invalidateRegistries();
}

let compiledCache: CompiledRegistry[] | null = null;

/// Compiled patterns for the current worker. The cache is invalidated by
/// `chrome.storage.onChanged` in background.ts, so an upload applies without a
/// restart.
export async function getCompiledRegistries(): Promise<CompiledRegistry[]> {
  if (compiledCache) return compiledCache;
  const registries = await readRegistries();
  compiledCache = registries
    .map((registry) => ({
      ...registry,
      tests: registry.patterns
        .map(compilePattern)
        .filter((test): test is NonNullable<typeof test> => Boolean(test)),
    }))
    .filter((registry) => registry.tests.length);
  return compiledCache;
}

export function invalidateRegistries(): void {
  compiledCache = null;
}

/// The first registry rule that matches. `auto` means no registry has an
/// opinion; the quality gate and decision model still get a chance to skip.
export function policyFor(
  rawUrl: string,
  compiled: CompiledRegistry[] | null | undefined,
): PolicyVerdict {
  const url = parseUrl(rawUrl);
  if (!url) return { action: "auto", registry: "" };
  for (const registry of compiled || []) {
    if (registry.tests.some((test) => test(url.href))) {
      return { action: "manual", registry: registry.name };
    }
  }
  return { action: "auto", registry: "" };
}
