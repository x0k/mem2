export default {
  input: "../server/openapi.json",
  output: "./src/lib/api-types",
  // Types only: the GUI talks to the server through Tauri commands
  // (client_* in src-tauri), so no fetch client/SDK is generated.
  plugins: ["@hey-api/typescript"],
};
