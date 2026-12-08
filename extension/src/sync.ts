// Server-side settings backup.
//
// The extension keeps its settings in chrome.storage.local, which is per
// browser profile. /documents is a client-agnostic document store, so a
// profile can back its configuration up there and restore it elsewhere. The
// document is stored verbatim: it is JSON, not prose, and must not be
// normalised or indexed. The API key is deliberately never part of the body.

import { parseStoredRegistry, readRegistries } from "./policy";
import { getSettings } from "./settings";
import type { Registry, Settings } from "./types";

/** Stable identity of the extension's settings document on the mem2 server. */
export const SETTINGS_EXTERNAL_ID = "mem2-extension/settings";

/** The backup format version, independent of the build version. */
export const SETTINGS_BACKUP_VERSION = 3;

/** Local marker for the server revision this profile last wrote or applied. */
const SYNC_STATE_KEY = "mem2.sync";

interface SyncState {
  at: string;
}

export interface SettingsBackup {
  version: number;
  exportedAt: string;
  settings: Omit<Settings, "apiKey" | "autoSync">;
  registries: Registry[];
}

/** A parsed backup; `registries` is null when the source did not include any. */
export interface ParsedSettingsBackup extends Omit<SettingsBackup, "registries"> {
  registries: Registry[] | null;
}

/** A payload ready to POST as the verbatim settings document. */
export function settingsBackup(settings: Settings, registries: Registry[]): SettingsBackup {
  return {
    version: SETTINGS_BACKUP_VERSION,
    exportedAt: new Date().toISOString(),
    // The key and the sync switch are profile-specific. Excluding the key also
    // keeps the stored document readable without exposing a credential to
    // anyone who can list documents.
    settings: {
      serverUrl: settings.serverUrl,
      autoCapture: settings.autoCapture,
      delaySeconds: settings.delaySeconds,
      recaptureMinutes: settings.recaptureMinutes,
      pipeline: settings.pipeline,
    },
    registries,
  };
}

async function authHeaders(settings: Settings): Promise<Record<string, string>> {
  return settings.apiKey ? { authorization: `Bearer ${settings.apiKey}` } : {};
}

/** The `exportedAt` of the last backup this profile wrote or applied. */
export async function readSyncedAt(): Promise<string> {
  const stored = await chrome.storage.local.get(SYNC_STATE_KEY);
  const state = stored[SYNC_STATE_KEY] as Partial<SyncState> | undefined;
  return state && typeof state.at === "string" ? state.at : "";
}

/** Remember that local settings now match this server revision. */
export async function markSynced(at: string): Promise<void> {
  if (!at) return;
  await chrome.storage.local.set({ [SYNC_STATE_KEY]: { at } });
}

async function errorMessage(response: Response): Promise<string> {
  let detail = "";
  try {
    const body = await response.text();
    if (body) {
      try {
        const parsed = JSON.parse(body);
        detail = String(parsed.message || parsed.error || body);
      } catch (_) {
        detail = body;
      }
    }
  } catch (_) {
    // The status still explains the failure when the body cannot be read.
  }
  return detail
    ? `the server answered HTTP ${response.status}: ${detail}`
    : `the server answered HTTP ${response.status}`;
}

/**
 * Write the current settings to the server as one verbatim document.
 *
 * The client key makes this an in-place update: a second backup replaces the
 * first instead of appending another document. `url` is provenance only; the
 * server never fetches it.
 */
export async function pushSettingsBackup(): Promise<string> {
  const settings = await getSettings();
  const registries = await readRegistries();
  const backup = settingsBackup(settings, registries);
  const body = JSON.stringify(backup);
  const response = await fetch(`${settings.serverUrl}/documents`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      ...(await authHeaders(settings)),
    },
    body: JSON.stringify({
      body,
      external_id: SETTINGS_EXTERNAL_ID,
      processing: "verbatim",
      title: "mem2 extension settings",
      url: chrome.runtime.getURL("options.html"),
      source_type: "other",
    }),
  });
  if (!response.ok) throw new Error(await errorMessage(response));

  const result: any = await response.json().catch(() => ({}));
  await markSynced(backup.exportedAt);
  return String(result.status || "stored");
}

/**
 * Upload the current settings when automatic sync is on and a key is set.
 * Returns whether a backup was actually sent.
 */
export async function autoPushSettings(): Promise<boolean> {
  const settings = await getSettings();
  if (!settings.autoSync || !settings.apiKey) return false;
  await pushSettingsBackup();
  return true;
}

/**
 * Read the settings document back from the server, or null when the server has
 * no backup yet.
 *
 * The list endpoint is filtered by `external_id`, so this never depends on the
 * document being the newest item or on a URL match. The body is returned as
 * parsed JSON; callers validate it before replacing local settings.
 */
export async function pullSettingsBackupIfPresent(): Promise<unknown | null> {
  const settings = await getSettings();
  const headers = await authHeaders(settings);
  const query = new URLSearchParams({
    external_id: SETTINGS_EXTERNAL_ID,
    limit: "1",
  });
  const listing = await fetch(`${settings.serverUrl}/documents?${query}`, {
    headers,
  });
  if (!listing.ok) throw new Error(await errorMessage(listing));
  const page: any = await listing.json();
  const first = page && Array.isArray(page.documents) ? page.documents[0] : null;
  if (!first || !first.id) return null;

  const response = await fetch(`${settings.serverUrl}/documents/${first.id}`, {
    headers,
  });
  if (!response.ok) throw new Error(await errorMessage(response));
  const document: any = await response.json();
  try {
    return JSON.parse(String(document.body || ""));
  } catch (error) {
    throw new Error("The settings backup on the server is not valid JSON.", {
      cause: error,
    });
  }
}

/**
 * Read the settings document back from the server.
 *
 * Throws when there is no backup so a manual Restore can say so.
 */
export async function pullSettingsBackup(): Promise<unknown> {
  const data = await pullSettingsBackupIfPresent();
  if (data === null) throw new Error("No settings backup was found on this server.");
  return data;
}

/** Parse a backup from either the server or an exported file. */
export function settingsBackupFrom(value: unknown): ParsedSettingsBackup {
  const data = value as any;
  if (!data || typeof data !== "object" || Array.isArray(data)) {
    throw new Error("That is not a settings backup.");
  }
  const settings = data.settings ?? data;
  if (!settings || typeof settings !== "object" || Array.isArray(settings)) {
    throw new Error("That backup does not contain settings.");
  }
  if (settings.pipeline === undefined) {
    throw new Error("The settings backup has no pipeline.");
  }
  const registries = data.registries;
  if (registries !== undefined && !Array.isArray(registries)) {
    throw new Error("The registries field must be an array.");
  }
  return {
    version: Number(data.version) || SETTINGS_BACKUP_VERSION,
    exportedAt: String(data.exportedAt || ""),
    settings: settings as SettingsBackup["settings"],
    registries: registries === undefined ? null : (registries as Registry[]),
  };
}

/** Validate and repair registries from a backup. */
export function registriesFromBackup(entries: unknown): Registry[] {
  if (!Array.isArray(entries)) {
    throw new Error("The registries field must be an array.");
  }
  return entries.map((entry: any) => {
    const parsed = parseStoredRegistry(entry);
    return {
      ...parsed,
      id: String(entry.id || crypto.randomUUID()),
      addedAt: Number(entry.addedAt) || Date.now(),
    };
  });
}
