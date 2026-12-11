export default {
  input: "../server/openapi.json",
  output: "./src/lib/api-client",
  plugins: [
    {
      name: "@hey-api/client-fetch",
      runtimeConfigPath: "./src/lib/hey-api.ts",
    },
    "@hey-api/sdk",
  ],
};
