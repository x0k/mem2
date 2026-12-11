import { getLocale } from "#lib/paraglide/runtime.js";

// One formatter per active locale; the locale only changes across a full
// document reload (setLocale), so the cache never needs invalidation.
const formatters = new Map<string, Intl.DateTimeFormat>();

function dateTime(): Intl.DateTimeFormat {
  const locale = getLocale();
  let formatter = formatters.get(locale);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat(locale, {
      dateStyle: "medium",
      timeStyle: "short",
    });
    formatters.set(locale, formatter);
  }
  return formatter;
}

/** Formats the RFC 3339 timestamps the API returns, falling back to the input. */
export function formatDateTime(value: string | null | undefined): string {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : dateTime().format(date);
}
