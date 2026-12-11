export default {
  input: "../server/openapi.json",
  output: "./src/api-client",
  plugins: ["@hey-api/client-fetch", "@hey-api/sdk"],
};
