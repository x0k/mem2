// Plain-language labels for backend connection-check results, shared by
// every view that renders `app.checkResults` (Settings, first-run
// wizard, Add Source wizard). Backend labels are raw config/source
// identifiers (`mem2 server <url>`, `feed <name>`, …).
import { m } from "#lib/paraglide/messages.js";

export function plainCheckLabel(label: string): string {
  const lower = label.toLowerCase();
  if (lower.startsWith("mem2 server")) return m.sources_check_mem2_server();
  if (lower.includes("token env")) return m.sources_check_sign_in_key();
  if (lower.includes("stt api")) return m.sources_check_speech_to_text();
  if (lower.includes("config")) return m.sources_check_settings_file();
  if (lower.startsWith("feed ")) return m.sources_check_news_feed({ name: label.slice(5) }).trim();
  if (lower.startsWith("imap "))
    return m.sources_check_email_inbox({ name: label.slice(5) }).trim();
  if (lower.startsWith("youtube api "))
    return m.sources_check_youtube_channel({ name: label.slice(12) }).trim();
  return label;
}
