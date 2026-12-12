// Plain-language labels for backend connection-check results, shared by
// every view that renders `app.checkResults` (Settings, first-run
// wizard, Add Source wizard). Backend labels are raw config/source
// identifiers (`mem2 server <url>`, `feed <name>`, …).
export function plainCheckLabel(label: string): string {
  const lower = label.toLowerCase();
  if (lower.startsWith("mem2 server")) return "Your mem2 server";
  if (lower.includes("token env")) return "Sign-in key";
  if (lower.includes("stt api")) return "Speech-to-text service";
  if (lower.includes("config")) return "Settings file";
  if (lower.startsWith("feed ")) return `News feed ${label.slice(5)}`.trim();
  if (lower.startsWith("imap ")) return `Email inbox ${label.slice(5)}`.trim();
  if (lower.startsWith("youtube api ")) return `YouTube channel ${label.slice(12)}`.trim();
  return label;
}
