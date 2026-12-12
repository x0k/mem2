import { svelteConfig } from "../eslint.config.js";

// src/lib/api-client is Hey API's generated output from server/openapi.json
// (committed, like the spec; regenerate with `pnpm run generate:api`).
export default [...svelteConfig, { ignores: ["src/lib/api-client/**"] }];
