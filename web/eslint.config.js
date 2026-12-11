import js from "@eslint/js";
import svelte from "eslint-plugin-svelte";
import { defineConfig } from "eslint/config";
import globals from "globals";
import ts from "typescript-eslint";

export default defineConfig(
  {
    // src/lib/paraglide is Paraglide's generated output (git-ignored,
    // recompiled by the Vite plugin / compile:i18n); project.inlang holds
    // the i18n project state and its own generated cache. src/lib/api-client
    // is Hey API's generated output from server/openapi.json (committed, like
    // the spec; regenerate with `pnpm run generate:api`).
    ignores: [
      "dist/**",
      ".svelte-kit/**",
      "node_modules/**",
      "src/lib/paraglide/**",
      "src/lib/api-client/**",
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
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
    },
  },
);
