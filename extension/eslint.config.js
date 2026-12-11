import js from "@eslint/js";
import svelte from "eslint-plugin-svelte";
import { defineConfig } from "eslint/config";
import globals from "globals";
import ts from "typescript-eslint";

export default defineConfig(
  {
    // src/paraglide is Paraglide's generated output (git-ignored,
    // recompiled by the Vite plugin / compile:i18n); project.inlang holds
    // the i18n project state and its own generated cache. src/api-client is
    // Hey API's generated output from server/openapi.json (committed;
    // regenerate with `pnpm run generate:api`).
    ignores: [
      "dist/**",
      "dist-firefox/**",
      "node_modules/**",
      "src/paraglide/**",
      "src/api-client/**",
      "project.inlang/**",
    ],
  },
  js.configs.recommended,
  ...ts.configs.recommended,
  ...svelte.configs.recommended,
  {
    languageOptions: {
      globals: {
        ...globals.browser,
        ...globals.node,
        ...globals.webextensions,
      },
    },
  },
  {
    files: ["**/*.svelte", "**/*.svelte.ts", "**/*.svelte.js"],
    languageOptions: {
      parserOptions: {
        projectService: true,
        extraFileExtensions: [".svelte"],
        parser: ts.parser,
      },
    },
  },
  {
    rules: {
      "no-console": ["error", { allow: ["warn", "error"] }],
      "@typescript-eslint/consistent-type-imports": ["error", { prefer: "type-imports" }],
      "@typescript-eslint/no-unused-vars": [
        "error",
        {
          argsIgnorePattern: "^_",
          varsIgnorePattern: "^_",
          caughtErrorsIgnorePattern: "^_",
        },
      ],
      // The adapters walk third-party payloads (YouTube's player response,
      // generic page data) whose shape is not knowable ahead of time. Typing
      // those as `unknown` would only add casts at every property access.
      "@typescript-eslint/no-explicit-any": "off",
    },
  },
  {
    // The build and CRX scripts are plain Node programs that report progress.
    files: ["scripts/**/*.mjs"],
    rules: {
      "no-console": "off",
    },
  },
);
