// Shared capture-date formatting (ambient locale) for document cards and
// detail views. Hosts that need locale-explicit formatting (the web app's
// Paraglide-locale cache) pass their own formatter to DocumentCard instead.

/** Formats the RFC 3339 timestamps the API returns, falling back to the input. */
export function formatDateTime(value: string | null | undefined): string {
  if (!value) return "—";
  const date = new Date(value);
  return Number.isNaN(date.getTime())
    ? value
    : new Intl.DateTimeFormat(undefined, { dateStyle: "medium", timeStyle: "short" }).format(date);
}
