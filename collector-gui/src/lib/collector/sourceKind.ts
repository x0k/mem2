import { m } from "#lib/paraglide/messages.js";
import type { SourceConfig, SourceKind } from "#lib/tauri";

// Which source kinds carry a local path, and whether that path is a
// directory (picked with a folder dialog) or a file (RSS feed file).
// Single source of truth for the Sources tab path field/browse button
// and the store's browse action — the kind lists used to be repeated
// per call site (positively in one, negatively in another) and could
// drift when a kind was added.
const DIRECTORY_KINDS: SourceKind[] = ["folder", "maildir", "youtube_takeout"];
const LOCAL_PATH_KINDS: SourceKind[] = [...DIRECTORY_KINDS, "rss"];

/** Whether this source kind has a local path (folder, maildir, RSS feed file, YouTube Takeout). */
export function sourceHasLocalPath(src: Pick<SourceConfig, "type">): boolean {
  return LOCAL_PATH_KINDS.includes(src.type);
}

/** Whether this source's local path is a directory (RSS feed files are not). */
export function sourcePathIsDirectory(src: Pick<SourceConfig, "type">): boolean {
  return DIRECTORY_KINDS.includes(src.type);
}

/** Short display label for a source's kind, falling back to the raw kind. */
export function sourceKindLabel(src: Pick<SourceConfig, "type">): string {
  switch (src.type) {
    case "folder":
      return m.sources_kind_folder();
    case "maildir":
      return m.sources_kind_maildir();
    case "rss":
      return m.sources_kind_rss();
    case "imap":
      return m.sources_kind_imap();
    case "youtube_takeout":
      return m.sources_kind_youtube_takeout();
    case "youtube_api":
      return m.sources_kind_youtube_api();
    default:
      return src.type;
  }
}

/** Label for the source's local-path field in the editor. */
export function sourcePathLabel(src: Pick<SourceConfig, "type">): string {
  switch (src.type) {
    case "rss":
      return m.sources_path_feed_file();
    case "maildir":
      return m.sources_path_mail_folder();
    case "youtube_takeout":
      return m.sources_path_youtube_takeout();
    default:
      return m.sources_path_folder_to_watch();
  }
}

/**
 * The locating string that identifies a source at a glance: its URL,
 * else its local path, else the IMAP host / YouTube channel id. The
 * `typeof` guards are deliberate — config arrives as parsed JSON, so
 * fields can be present but wrongly typed.
 */
export function sourceSubtitle(src: SourceConfig): string {
  if (typeof src?.url === "string" && src.url) return src.url;
  if (typeof src?.path === "string" && src.path) return src.path;
  if (src.type === "imap" && typeof src.host === "string" && src.host) return src.host;
  if (src.type === "youtube_api" && typeof src.channel_id === "string" && src.channel_id)
    return src.channel_id;
  return "";
}

/**
 * The name the collector keys per-source state (previews, outcomes) by:
 * the configured name, falling back to `<type>-<n>` (1-based position)
 * for unnamed sources — the same fallback the collector itself uses.
 */
export function sourcePreviewName(src: Pick<SourceConfig, "name" | "type">, si: number): string {
  return src.name || `${src.type ?? "folder"}-${si + 1}`;
}
