import { svelteConfig } from "../eslint.config.js";

// src/api-client is Hey API's generated output from server/openapi.json
// (committed; regenerate with `pnpm run generate:api`).
export default [
  ...svelteConfig,
  { ignores: ["src/api-client/**"] },
  {
    // The build and CRX scripts are plain Node programs that report progress.
    files: ["scripts/**/*.mjs"],
    rules: {
      "no-console": "off",
    },
  },
];
