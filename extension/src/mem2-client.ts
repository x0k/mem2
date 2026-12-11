// The generated Hey API client (`./api-client`, from `server/openapi.json`;
// regenerate with `pnpm --filter mem2-extension run generate:api`), bound to
// the profile's settings. One client per distinct server URL + API key:
// settings are read fresh by callers, so a changed key or server builds a new
// client instead of mutating a shared one. HTTP failures are returned, not
// thrown (the generated client's default), so each caller keeps its own
// classification — capture retryability, settings-sync errors, degraded
// decisions — exactly as it did with raw `fetch`.

import { createClient, type Client } from "./api-client/client/index";
import {
  createDocument as createDocumentOp,
  decideRoute as decideRouteOp,
  getDocument as getDocumentOp,
  health as healthOp,
  listDocuments as listDocumentsOp,
  me as meOp,
} from "./api-client/sdk.gen";
import type {
  CreateDocumentData,
  DecideRouteData,
  ListDocumentsData,
} from "./api-client/types.gen";
import type { Settings } from "./types";

type ClientSettings = Pick<Settings, "serverUrl" | "apiKey">;

const clients = new Map<string, Client>();

function clientFor(settings: ClientSettings): Client {
  const cacheKey = `${settings.serverUrl}\n${settings.apiKey}`;
  let client = clients.get(cacheKey);
  if (!client) {
    const apiKey = settings.apiKey;
    client = createClient({
      baseUrl: settings.serverUrl,
      // Every endpoint answers JSON; don't let a proxy's content-type turn a
      // body into opaque text.
      parseAs: "json",
      fetch: async (input, init) => {
        const request = new Request(input, init);
        if (!apiKey || request.headers.has("authorization")) {
          return fetch(request);
        }
        const headers = new Headers(request.headers);
        headers.set("authorization", `Bearer ${apiKey}`);
        return fetch(new Request(request, { headers }));
      },
    });
    clients.set(cacheKey, client);
  }
  return client;
}

export function mem2Health(settings: ClientSettings) {
  return healthOp({ client: clientFor(settings) });
}

export function mem2Me(settings: ClientSettings) {
  return meOp({ client: clientFor(settings) });
}

export function mem2CreateDocument(
  settings: ClientSettings,
  body: CreateDocumentData["body"],
  idempotencyKey?: string,
) {
  return createDocumentOp({
    body,
    client: clientFor(settings),
    ...(idempotencyKey ? { headers: { "idempotency-key": idempotencyKey } } : {}),
  });
}

export function mem2ListDocuments(settings: ClientSettings, query: ListDocumentsData["query"]) {
  return listDocumentsOp({ query, client: clientFor(settings) });
}

export function mem2GetDocument(settings: ClientSettings, id: string) {
  return getDocumentOp({ path: { id }, client: clientFor(settings) });
}

export function mem2Decide(
  settings: ClientSettings,
  body: DecideRouteData["body"],
  signal?: AbortSignal,
) {
  return decideRouteOp({ body, client: clientFor(settings), signal });
}
