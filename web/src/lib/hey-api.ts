import { mem2Fetch } from "./api";
import type { CreateClientConfig } from "./api-client/client.gen";

/**
 * Runtime configuration for the generated client (`./api-client`): same-origin
 * by default, every request through `mem2Fetch` (CSRF injection, one
 * rotated-token retry, `ApiError` on HTTP failure), and failures thrown
 * rather than returned so callers keep catching `ApiError`.
 */
export const createClientConfig: CreateClientConfig = (config) => ({
  ...config,
  baseUrl: "",
  fetch: mem2Fetch,
  throwOnError: true,
});
