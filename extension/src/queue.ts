// Durable outbox for captures that could not reach the server.
//
// An always-on extension has to survive a sleeping laptop, a restart or a server
// that is briefly down. A capture that fails with a retryable error is stored
// here with its idempotency key, so the eventual retry is the same request the
// server may already have accepted. The worker drains the queue on an alarm and
// on startup; the popup can drain it on demand.
//
// Items live in browser.storage.local, not session storage: a queued page must
// survive a browser restart. The queue is capped so a broken server cannot grow
// storage forever.

import { readAuthBlock } from "./settings";
import type { CapturePayload, QueueInfo, QueueItem } from "./types";

export const QUEUE_KEY = "mem2.queue";
export const QUEUE_ALARM = "mem2-queue";

export const MAX_ITEMS = 100;
export const MAX_ATTEMPTS = 12;

const BASE_DELAY_MS = 30_000;
const MAX_DELAY_MS = 6 * 60 * 60 * 1000;
// A long outage should not turn browser.storage.local into a page archive. The
// newest items win; older ones are dropped.
const MAX_BYTES = 32 * 1024 * 1024;

interface EnqueueEntry {
  payload: CapturePayload;
  id?: string;
  key?: string;
  mode?: string;
  title?: string;
  url?: string;
  sourceUrl?: string;
  error?: string;
}

function payloadBytes(item: QueueItem): number {
  try {
    return new TextEncoder().encode(JSON.stringify(item.payload)).length;
  } catch (_) {
    return 0;
  }
}

function fit(items: QueueItem[]): QueueItem[] {
  const kept: QueueItem[] = [];
  let bytes = 0;
  for (const item of items.slice(0, MAX_ITEMS)) {
    const size = payloadBytes(item);
    if (kept.length && bytes + size > MAX_BYTES) break;
    kept.push(item);
    bytes += size;
  }
  return kept;
}

function isItem(value: unknown): value is QueueItem {
  if (!value || typeof value !== "object") return false;
  const item = value as Record<string, unknown>;
  return Boolean(
    item.payload && typeof item.payload === "object" && typeof item.key === "string" && item.key,
  );
}

/// The queue, newest first. Corrupt entries are ignored rather than breaking the
/// extension on every load.
export async function readQueue(): Promise<QueueItem[]> {
  try {
    const stored = await browser.storage.local.get(QUEUE_KEY);
    const items = stored[QUEUE_KEY];
    return Array.isArray(items) ? items.filter(isItem) : [];
  } catch (_) {
    return [];
  }
}

async function writeQueue(items: QueueItem[]): Promise<void> {
  await browser.storage.local.set({ [QUEUE_KEY]: fit(items) });
}

/// A page capture is identified by its canonical URL (sent as `external_id`), a
/// selection by its body. Capturing the same page again while offline replaces
/// the older queued copy instead of stacking duplicates.
function identity(item: QueueItem): string {
  const payload = item.payload || {};
  if (payload.external_id) return `key:${payload.external_id}`;
  if (payload.url) return `url:${payload.url}`;
  return `body:${payload.body || ""}`;
}

export function retryDelay(attempts: number): number {
  // `attempts` is the count after this failure: the first retry waits 30s.
  const exponent = Math.max(0, Math.min(10, (Number(attempts) || 0) - 1));
  return Math.min(MAX_DELAY_MS, BASE_DELAY_MS * 2 ** exponent);
}

/// Statuses worth retrying. Auth failures are deliberately absent: the key has
/// to change first, and `drainQueue` keeps those items queued without retrying.
export function isRetryableStatus(status: number): boolean {
  return status === 408 || status === 425 || status === 429 || status >= 500;
}

/// A rejected credential. The item is not dropped, but it stops retrying until
/// the configured API key changes.
export function isAuthStatus(status: number): boolean {
  return status === 401 || status === 403;
}

export async function enqueue(entry: EnqueueEntry): Promise<QueueItem> {
  const items = await readQueue();
  const payload = entry.payload;
  const item: QueueItem = {
    id: entry.id || crypto.randomUUID(),
    key: entry.key || crypto.randomUUID(),
    payload,
    mode: entry.mode || "page",
    title: entry.title || "",
    url: entry.url || "",
    sourceUrl: entry.sourceUrl || "",
    createdAt: Date.now(),
    attempts: 0,
    nextAt: Date.now(),
    lastError: String(entry.error || "").slice(0, 200),
  };

  const id = identity(item);
  const previous = items.find((existing) => identity(existing) === id);
  // Keep the old key when the request is byte-for-byte the same: the server may
  // have accepted it before the response was lost, and a replay must not create
  // a second document. A changed body gets a fresh key.
  if (previous && previous.payload && previous.payload.body === payload.body) {
    item.key = previous.key;
  }

  const rest = items.filter((existing) => identity(existing) !== id);
  rest.unshift(item);
  const pruned = rest.slice(0, MAX_ITEMS);
  await writeQueue(pruned);
  await scheduleAlarm(pruned);
  return item;
}

export async function removeQueued(id: string): Promise<void> {
  const items = await readQueue();
  const rest = items.filter((item) => item.id !== id);
  if (rest.length !== items.length) {
    await writeQueue(rest);
    await scheduleAlarm(rest);
  }
}

/// Adds one failure to an item and moves it into the future. Returns the updated
/// item, or null when it was already removed.
export async function markRetry(id: string, error: unknown): Promise<QueueItem | null> {
  const items = await readQueue();
  const item = items.find((entry) => entry.id === id);
  if (!item) return null;
  item.attempts = (Number(item.attempts) || 0) + 1;
  item.lastError = String(error || "").slice(0, 200);
  item.nextAt = Date.now() + retryDelay(item.attempts);
  await writeQueue(items);
  await scheduleAlarm(items);
  return item;
}

/// Items that are due now, oldest first. The worker stops at the first network
/// failure so an unreachable server does not get a burst of requests.
export async function dueQueue(now = Date.now()): Promise<QueueItem[]> {
  const items = await readQueue();
  return items
    .filter((item) => Number(item.nextAt || 0) <= now)
    .sort((a, b) => Number(a.nextAt || 0) - Number(b.nextAt || 0));
}

export async function queueInfo(): Promise<QueueInfo> {
  const items = await readQueue();
  const nextAt = items.length ? Math.min(...items.map((item) => Number(item.nextAt) || 0)) : null;
  const block = await readAuthBlock();
  return {
    count: items.length,
    nextAt,
    authBlocked: Boolean(block),
    authError: block ? String(block.message || "") : "",
  };
}

/// One alarm for the next due item, not a permanent once-a-minute wakeup. On a
/// low-end machine an idle extension should cost nothing.
export async function scheduleAlarm(items: QueueItem[]): Promise<void> {
  if (!browser.alarms) return;
  // A rejected key pauses the outbox. Clearing the alarm here is what stops the
  // next retry from waking the worker in a loop.
  if (await readAuthBlock()) {
    try {
      await browser.alarms.clear(QUEUE_ALARM);
    } catch (_) {
      // Best effort; the drain still refuses to run while the block is set.
    }
    return;
  }
  const nextAt = items.length
    ? Math.min(...items.map((item) => Number(item.nextAt) || 0))
    : Infinity;
  try {
    if (!Number.isFinite(nextAt)) {
      await browser.alarms.clear(QUEUE_ALARM);
      return;
    }
    await browser.alarms.create(QUEUE_ALARM, {
      when: Math.max(Date.now() + 1_000, nextAt),
    });
  } catch (_) {
    // Alarm scheduling is best effort; the startup drain still runs.
  }
}
